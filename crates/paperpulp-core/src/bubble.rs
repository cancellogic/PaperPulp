//! Comic-book speech and thought bubbles: any piece on the desk can be prodded to *say* or *think*
//! something, optionally asking a question whose answer comes back to the app.
//!
//! Function roadmap
//! ----------------
//! *Requests.* `Voice` is a cloneable, thread-safe queue (`Arc<Mutex<..>>`); `Desk::say` / `Desk::think`
//! and any thread holding a `Voice` push `Bubble` handles into it, waking a sleeping desk. Each `Bubble` is
//! itself a shared handle, so builder calls (`.for_secs`, `.choices`) made after creation, and answers written
//! by the desk, are seen by both sides. *Idempotent:* saying the same text, same kind, from the same speaker
//! while that bubble is still live returns the existing handle, so `say` is safe to call every frame.
//!
//! *Code lines.* A paragraph wrapped in backticks is drawn in the mono face, keeps its spaces, and lines up with
//! the other code lines on one left edge (the block is centred, its lines are not), so a bubble can show a line
//! of real code. Long code lines break after a space, comma, bracket or dot when one is near the end, else by character.
//!
//! *Length rule.* At most `MAX_LINES` (4) lines. Anything longer ends in a yellow "..." badge; clicking the badge
//! reveals the whole message, the bubble growing smoothly (up to ~45 % x 70 % of the window) to fit, and an
//! expanded bubble stops its countdown because someone is reading it. Size changes always animate, so a bubble
//! never pops between sizes.
//!
//! *Life.* A bubble lives `for_secs` seconds of real (monotonic) time from the moment it is first shown, or
//! until clicked. Questions have no timeout unless one is given, and then report `TimedOut`, never a
//! guessed answer. Nothing is ever answered by default.
//!
//! *Chains.* A speaker's live bubbles form one chain of linked balloons (newest farthest from the speaker,
//! at most `MAX_CHAIN`). Statements beyond the cap retire oldest-first; questions are never retired that way.
//!
//! *Placement.* Text is word-wrapped to a width tied to the window; the chain's total box is tried above,
//! right of, below and left of the speaker, each slid to several alignments. A spot is *legal* only if it lies
//! inside the window and overlaps none of: the speaker, any *urgent* piece (one asking for more layout weight,
//! i.e. an alarming gauge), the popup banner, or chains already placed this frame. Among legal spots the
//! calmest wins. *Busyness* comes from last frame's geometry: for every `BUSY_CELL` grid cell, count the triangles
//! whose bounds touch it. Bare card margin is ~2-4 layers (desk + sheet); a dial face is a fan of dozens; text,
//! ticks and traces add dozens more. So "layers of drawing here" is a cheap stand-in for "how much would this
//! hide", and it rates a plain dial face (which *is* the view) as busier than plain card margin. Covering another
//! *talker* adds a penalty (it makes "who said that?" ambiguous), so does hiding a compact control (a button
//! someone may be about to press, maybe because the bubble told them to), and so does a tail crossing an earlier chain's
//! tail or a balloon lying across one (letterers avoid crossed tails for the same reason); direction order only
//! breaks ties.
//! If no spot is legal the chain waits, unshown and unexpired, until a resize makes room.
//!
//! *Floating.* Chains never jump. Each keeps a position and a target and glides toward it (exponential approach).
//! The target only changes when its spot becomes illegal (glide fast, ~0.1 s) or a clearly calmer legal spot
//! appears (score below 60 % of the current one: glide slowly, ~0.4 s). If the straight path would cross the
//! speaker or forbidden ground, the chain fades out, moves, and fades back in instead, so it never covers what it
//! must not even in passing. The tail is recomputed every frame, so it always points at the speaker.
//!
//! *Hands on.* Everything acts on *release*, like a button: press then release without moving more than
//! `DRAG_MIN` and a statement goes away, a question opens its star menu, a badge expands. Move farther and it is
//! a drag: the chain follows the pointer (its clock paused while held, restarted on drop, because whoever moved it
//! means to read it) and is then *pinned* where it was dropped. A pinned chain skips the calm-space search; the
//! user's spot beats our guess. Alarms beat the user: if the pinned spot overlaps forbidden ground or leaves the
//! window, the chain is nudged to the nearest clear spot (rings of growing radius around the pin) and glides back
//! once the pin is clear again. Pinned chains are laid out first so automatic chains route around them.
//!
//! *Straw.* A chain away from its speaker (dragged or pinned more than a tail's length off) gets a long tail:
//! a short opaque taper off the balloon, then a hairline at 25 % opacity to the speaker, so whatever it crosses
//! stays readable. Thought chains get a trail of faint dots instead.
//!
//! *Drawing.* Speech: rounded body plus a triangular tail aimed at the speaker. Thought: a bumpy cloud
//! (rounded body ringed with circles) plus two shrinking puffs. Outlines come from drawing every shape once
//! slightly enlarged in ink, then again in paper, so overlapping parts merge into one clean silhouette.
//! Linked balloons are joined by a short paper bar drawn the same way.

use std::sync::{Arc, Mutex};
use web_time::Instant;

use crate::canvas::Canvas;
use crate::desk::Speaker;
use crate::geom::{Rect, Vec2};
use crate::radial::{RadialNode, RadialRequest, RadialVar};
use crate::text::{Align, FontRole, TextEngine};
use crate::wake::Waker;
use crate::text_size::TEXT_SMALL;

const MAX_CHAIN: usize = 3;
/// Lines shown before the "..." badge.
const MAX_LINES: usize = 4;
/// The yellow "..." badge: radius, and the width reserved for it at the end of the last line.
const BADGE_R: f32 = 9.0;
const BADGE_W: f32 = 24.0;
const BADGE_YELLOW: [f32; 4] = [0.98, 0.80, 0.10, 1.0];
/// Rate (1/s) at which balloon sizes animate.
const RESIZE_RATE: f32 = 12.0;
/// Grid cell (px) for measuring visual busyness.
const BUSY_CELL: f32 = 16.0;
/// Glide rates (1/s) toward a calmer spot, and away from a spot that became illegal.
const GLIDE_SLOW: f32 = 2.5;
const GLIDE_FAST: f32 = 10.0;
/// Fade rate (1/s) when a chain must hop instead of glide.
const FADE_RATE: f32 = 9.0;
/// Penalty weight for covering another talker, in busyness units.
const TALKER_PENALTY: f32 = 40.0;
/// Penalty for a tail that would cross another chain's tail, or a balloon lying across someone else's tail:
/// crossed tails are what make a comic page unreadable ("who said that?").
const CROSS_PENALTY: f32 = 400.0;
/// Cost of hiding a compact control (a button someone may be about to press), per control, scaled by how much of
/// it is hidden (square root: even a corner matters).
const CONTROL_PENALTY: f32 = 80.0;
const PAD: f32 = 9.0;
const LINK_GAP: f32 = 10.0;
const TAIL_LEN: f32 = 20.0;
/// How far the tail tip reaches into the speaker's card, so the connection is unmistakable.
const TAIL_BITE: f32 = 6.0;
const FONT_SIZE: f32 = crate::text_size::TEXT_NORMAL;
/// Pointer travel (px) that turns a press into a drag; same as the radial menu's.
const DRAG_MIN: f32 = 8.0;
/// Opacity of a long tail's hairline.
const STRAW_ALPHA: f32 = 0.25;
/// Length of the opaque taper at the balloon end of a long tail.
const STRAW_TAPER: f32 = 16.0;
const PAPER: [f32; 4] = [0.97, 0.96, 0.91, 1.0];
const INK: [f32; 4] = [0.10, 0.10, 0.12, 1.0];
const OUTLINE: f32 = 1.6;

/// Speech (statement) or thought (musing, suspicion, hint).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum BubbleKind {
    Speech,
    Thought,
}

/// Maximum number of dialogue entries retained in the `WHAT?` history log.
const MAX_DIALOGUE_LOG: usize = 200;

/// One logged dialogue event recorded whenever a piece speaks, thinks, or asks.
/// Retained even after the bubble fades out (default 6 s) so the user can review it via `WHAT?`.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogueEntry {
    pub seq: u64,
    pub speaker: Speaker,
    pub speaker_name: String,
    pub kind: BubbleKind,
    pub text: String,
    pub at_secs: f64,
    pub is_question: bool,
    /// A question's answers, as shown ("Yes, please", "No thanks"), so it can be read aloud and answered by number.
    pub choices: Vec<String>,
}

/// Thread-safe, cloneable handle to the desk's chronological dialogue history.
#[derive(Clone, Default)]
pub struct DialogueLog {
    inner: Arc<Mutex<Vec<DialogueEntry>>>,
}

impl std::fmt::Debug for DialogueLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.len();
        write!(f, "DialogueLog({n} entries)")
    }
}

impl DialogueLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Snapshot of all logged dialogue events in chronological order (oldest first).
    pub fn entries(&self) -> Vec<DialogueEntry> {
        self.inner.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map(|v| v.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        if let Ok(mut v) = self.inner.lock() {
            v.clear();
        }
        crate::var::note_change();
    }

    /// Up to `limit` most recent dialogue entries spoken by `speaker` within `max_age_secs` of `now_secs`,
    /// returned in chronological order (oldest first of the recent slice).
    /// When `speaker` is `Speaker::Piece(id)`, spots on that same piece (`Speaker::Spot(id, _)`) match too.
    pub fn recent_for_speaker(
        &self,
        speaker: Speaker,
        now_secs: f64,
        max_age_secs: f64,
        limit: usize,
    ) -> Vec<DialogueEntry> {
        if limit == 0 {
            return Vec::new();
        }
        let matches_speaker = |other: Speaker| -> bool {
            if other == speaker {
                return true;
            }
            match (speaker, other) {
                (Speaker::Piece(a), Speaker::Spot(b, _)) | (Speaker::Spot(a, _), Speaker::Piece(b)) => a == b,
                (Speaker::Spot(a, _), Speaker::Spot(b, _)) => a == b,
                _ => false,
            }
        };
        let Ok(v) = self.inner.lock() else {
            return Vec::new();
        };
        let mut out: Vec<DialogueEntry> = v
            .iter()
            .filter(|e| {
                if !matches_speaker(e.speaker) {
                    return false;
                }
                let age = if e.at_secs < 0.0 {
                    0.0
                } else {
                    (now_secs - e.at_secs).max(0.0)
                };
                age <= max_age_secs
            })
            .cloned()
            .collect();
        if out.len() > limit {
            let drop_n = out.len() - limit;
            out.drain(0..drop_n);
        }
        out
    }

    /// Plain-text transcript suitable for copying to the clipboard.
    pub fn format_transcript(&self) -> String {
        let entries = self.entries();
        if entries.is_empty() {
            return String::from("(No dialogue recorded)");
        }
        let mut out = String::new();
        for e in entries {
            let secs = e.at_secs.max(0.0).round() as u64;
            let mm = secs / 60;
            let ss = secs % 60;
            let who = if e.speaker_name.is_empty() { "Desk" } else { e.speaker_name.as_str() };
            let tag = match (e.kind, e.is_question) {
                (BubbleKind::Thought, _) => " (thought)",
                (BubbleKind::Speech, true) => " (asked)",
                (BubbleKind::Speech, false) => "",
            };
            out.push_str(&format!("[{:02}:{:02}] {}{}: {}
", mm, ss, who, tag, e.text));
        }
        out
    }

    /// Snapshot the chronological dialogue log into a standalone readable/saveable [`Book`](crate::widgets::Book).
    pub fn to_book(&self, title: impl Into<String>) -> crate::widgets::Book {
        crate::widgets::Book::new(title, self.format_transcript())
    }

    pub(crate) fn record(&self, entry: DialogueEntry) {
        if let Ok(mut v) = self.inner.lock() {
            if let Some(existing) = v.iter_mut().find(|e| e.seq == entry.seq && entry.seq != 0) {
                existing.text = entry.text;
                existing.is_question |= entry.is_question;
                if existing.speaker_name.is_empty() && !entry.speaker_name.is_empty() {
                    existing.speaker_name = entry.speaker_name;
                }
            } else {
                v.push(entry);
                if v.len() > MAX_DIALOGUE_LOG {
                    let drop_n = v.len() - MAX_DIALOGUE_LOG;
                    v.drain(0..drop_n);
                }
            }
        }
        crate::var::note_change();
    }

    pub(crate) fn update_text(&self, seq: u64, text: &str) {
        if seq == 0 {
            return;
        }
        if let Ok(mut v) = self.inner.lock() {
            if let Some(e) = v.iter_mut().find(|e| e.seq == seq) {
                e.text = text.to_string();
            }
        }
        crate::var::note_change();
    }

    pub(crate) fn mark_question(&self, seq: u64, choices: Vec<String>) {
        if seq == 0 {
            return;
        }
        if let Ok(mut v) = self.inner.lock() {
            if let Some(e) = v.iter_mut().find(|e| e.seq == seq) {
                e.is_question = true;
                e.choices = choices;
            }
        }
        crate::var::note_change();
    }

    pub(crate) fn fill_metadata(&self, seq: u64, speaker_name: &str, at_secs: f64) {
        if seq == 0 {
            return;
        }
        if let Ok(mut v) = self.inner.lock() {
            if let Some(e) = v.iter_mut().find(|e| e.seq == seq) {
                if e.speaker_name.is_empty() && !speaker_name.is_empty() {
                    e.speaker_name = speaker_name.to_string();
                }
                if e.at_secs < 0.0 && at_secs > 0.0 {
                    e.at_secs = at_secs;
                }
            }
        }
    }

    pub(crate) fn resolve_missing_names(&self, mut resolver: impl FnMut(Speaker) -> String, now_secs: f64) {
        if let Ok(mut v) = self.inner.lock() {
            for e in v.iter_mut() {
                if e.speaker_name.is_empty() {
                    let name = resolver(e.speaker);
                    if !name.is_empty() {
                        e.speaker_name = name;
                    }
                }
                if e.at_secs < 0.0 {
                    e.at_secs = now_secs;
                }
            }
        }
    }
}

/// Compact relative-age label for recent dialogue slips (e.g. `"now"`, `"14s"`, `"4m"`, `"2h"`).
pub fn format_age(age_secs: f64) -> String {
    let s = age_secs.max(0.0).round() as u64;
    if s < 2 {
        String::from("now")
    } else if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else {
        format!("{}h", s / 3600)
    }
}

/// How a bubble ended, as reported back to the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// A statement was clicked away.
    Clicked,
    /// A question was answered with the choice carrying this id.
    Choice(String),
    /// Closed by the app (`Bubble::dismiss`) or retired from an over-long chain.
    Dismissed,
    /// Its `for_secs` ran out first. For a question: *no answer*, not a guess.
    TimedOut,
}

#[derive(Clone, Debug)]
enum Life {
    /// Statements: `DEFAULT_SECS`. Questions: until answered.
    Default,
    Secs(f32),
    UntilClicked,
}

#[derive(Debug)]
struct BubbleState {
    speaker: Speaker,
    kind: BubbleKind,
    text: String,
    life: Life,
    /// `(label, id)` pairs; non-empty makes this a question.
    choices: Vec<(String, String)>,
    answer: Option<Answer>,
    shown_at: Option<f64>,
    seq: u64,
    visible: bool,
    truncated: bool,
    expanded: bool,
}

/// Handle to one bubble. Cloneable and `Send`: keep it to read the answer later.
#[derive(Clone)]
pub struct Bubble {
    inner: Arc<Mutex<BubbleState>>,
    waker: Waker,
    log: DialogueLog,
}

impl std::fmt::Debug for Bubble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let st = self.inner.lock().ok().map(|b| format!("{:?} {:?}: {:?}", b.speaker, b.kind, b.text));
        write!(f, "Bubble({})", st.unwrap_or_default())
    }
}

impl Bubble {
    /// The same bubble (handles are shared)?
    pub(crate) fn same(&self, other: &Bubble) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    fn with<R>(&self, f: impl FnOnce(&mut BubbleState) -> R) -> Option<R> {
        self.inner.lock().ok().map(|mut g| f(&mut g))
    }

    /// Show for `secs` seconds after it first appears (statements default to 6 s).
    pub fn for_secs(self, secs: f32) -> Self {
        self.with(|b| b.life = Life::Secs(secs.max(0.1)));
        self
    }

    /// Stay until clicked (or answered, for a question).
    pub fn until_clicked(self) -> Self {
        self.with(|b| b.life = Life::UntilClicked);
        self
    }

    /// Make this a question: a star appears, and clicking the bubble opens a radial menu of these choices.
    /// Pairs are `(label, id)`; the id comes back in `Answer::Choice`. Questions wait for an answer unless
    /// `for_secs` is also given, in which case running out reports `TimedOut`.
    pub fn choices(self, choices: &[(&str, &str)]) -> Self {
        let seq = self.with(|b| {
            b.choices = choices.iter().map(|(l, id)| (l.to_string(), id.to_string())).collect();
            b.seq
        }).unwrap_or(0);
        if !choices.is_empty() {
            self.log.mark_question(seq, choices.iter().map(|(label, _)| label.to_string()).collect());
        }
        self
    }

    pub(crate) fn seq(&self) -> u64 {
        self.with(|b| b.seq).unwrap_or(0)
    }

    /// How it ended, once it has.
    pub fn answer(&self) -> Option<Answer> {
        self.with(|b| b.answer.clone()).flatten()
    }

    pub fn is_done(&self) -> bool {
        self.answer().is_some()
    }

    /// Withdraw the bubble (reports `Dismissed` unless it already ended).
    pub fn dismiss(&self) {
        self.with(|b| {
            if b.answer.is_none() {
                b.answer = Some(Answer::Dismissed);
            }
        });
        self.waker.wake();
    }

    /// Change the text of a live bubble in place (status lines: "Heating... 45 %" -> "Heating... 60 %").
    pub fn set_text(&self, text: impl Into<String>) {
        let text = text.into();
        let seq = self.with(|b| {
            b.text = text.clone();
            b.seq
        }).unwrap_or(0);
        self.log.update_text(seq, &text);
        self.waker.wake();
    }

    pub fn text(&self) -> String {
        self.with(|b| b.text.clone()).unwrap_or_default()
    }

    /// Has it ever been on screen? (A bubble with no legal room waits unseen.)
    pub fn was_seen(&self) -> bool {
        self.with(|b| b.shown_at.is_some()).unwrap_or(false)
    }

    /// Is it on screen right now?
    pub fn is_visible(&self) -> bool {
        self.with(|b| b.visible).unwrap_or(false)
    }

    /// Is part of the text hidden behind the "..." badge right now?
    pub fn is_truncated(&self) -> bool {
        self.with(|b| b.truncated).unwrap_or(false)
    }

    /// Show the whole message (what clicking the "..." badge does). Also stops the countdown.
    pub fn expand(&self) {
        self.with(|b| b.expanded = true);
        self.waker.wake();
    }

    pub fn is_expanded(&self) -> bool {
        self.with(|b| b.expanded).unwrap_or(false)
    }

    fn finish(&self, a: Answer) {
        self.with(|b| {
            if b.answer.is_none() {
                b.answer = Some(a);
            }
        });
    }

    fn is_question(&self) -> bool {
        self.with(|b| !b.choices.is_empty()).unwrap_or(false)
    }

    /// A consistent copy of the bubble's state, with `Life::Default` resolved.
    fn snapshot(&self) -> Option<Snap> {
        self.with(|b| {
            let question = !b.choices.is_empty();
            let life = match b.life {
                Life::Default if question => Life::UntilClicked,
                Life::Default => lingered(Life::Secs(DEFAULT_SECS)),
                ref l => lingered(l.clone()),
            };
            Snap {
                speaker: b.speaker,
                kind: b.kind,
                text: b.text.clone(),
                life,
                question,
                shown_at: b.shown_at,
                seq: b.seq,
                expanded: b.expanded,
            }
        })
    }
}

const DEFAULT_SECS: f32 = 6.0;

/// How long statements and thoughts stay up, as the reader prefers (a user preference, process-wide). It overrides
/// the app's own timing too: the reader's pace wins. Questions always wait for an answer.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Linger {
    /// About 60 % as long.
    Short,
    #[default]
    Normal,
    /// Twice as long.
    Long,
    /// Until clicked (or Enter on its focus).
    UntilClicked,
}

thread_local! {
    static LINGER: std::cell::Cell<Linger> = const { std::cell::Cell::new(Linger::Normal) };
}

/// Set the reader's linger (for the UI thread, where bubbles are timed).
pub fn set_linger(l: Linger) {
    LINGER.with(|c| c.set(l));
}

pub fn linger() -> Linger {
    LINGER.with(std::cell::Cell::get)
}

/// A timed life, stretched or shrunk by the reader's `Linger`.
fn lingered(life: Life) -> Life {
    match (life, linger()) {
        (Life::Secs(s), Linger::Short) => Life::Secs(s * 0.6),
        (Life::Secs(s), Linger::Long) => Life::Secs(s * 2.0),
        (Life::Secs(_), Linger::UntilClicked) => Life::UntilClicked,
        (l, _) => l,
    }
}

/// Copy of one bubble's state, read under its lock in one go.
#[derive(Clone, Debug)]
struct Snap {
    speaker: Speaker,
    kind: BubbleKind,
    text: String,
    life: Life,
    question: bool,
    shown_at: Option<f64>,
    seq: u64,
    expanded: bool,
}

/// Thread-safe way to make pieces talk: clone it into any thread. Speaking wakes a sleeping desk.
#[derive(Clone)]
pub struct Voice {
    shared: Arc<Mutex<Shared>>,
    waker: Waker,
    log: DialogueLog,
}

#[derive(Default)]
struct Shared {
    /// Requested but not yet picked up by the desk.
    pending: Vec<Bubble>,
    /// What the desk currently has live (for deduplication).
    live: Vec<Bubble>,
    seq: u64,
}

impl Voice {
    fn new(waker: Waker) -> Self {
        Self { shared: Arc::new(Mutex::new(Shared::default())), waker, log: DialogueLog::new() }
    }

    /// Chronological log of every dialogue event spoken through this voice (survives bubble fade-out).
    pub fn log(&self) -> DialogueLog {
        self.log.clone()
    }

    fn speak(&self, speaker: Speaker, kind: BubbleKind, text: impl Into<String>) -> Bubble {
        let text = text.into();
        let Ok(mut sh) = self.shared.lock() else {
            return self.orphan(speaker, kind, text);
        };
        // Idempotent: the same live message from the same speaker is the same bubble.
        let same = |b: &&Bubble| {
            b.with(|st| st.answer.is_none() && st.speaker == speaker && st.kind == kind && st.text == text).unwrap_or(false)
        };
        if let Some(existing) = sh.pending.iter().chain(sh.live.iter()).find(same) {
            return existing.clone();
        }
        sh.seq += 1;
        let seq = sh.seq;
        let b = Bubble {
            inner: Arc::new(Mutex::new(BubbleState {
                speaker,
                kind,
                text: text.clone(),
                life: Life::Default,
                choices: Vec::new(),
                answer: None,
                shown_at: None,
                seq,
                visible: false,
                truncated: false,
                expanded: false,
            })),
            waker: self.waker.clone(),
            log: self.log.clone(),
        };
        sh.pending.push(b.clone());
        drop(sh);
        self.log.record(DialogueEntry {
            seq,
            speaker,
            speaker_name: String::new(),
            kind,
            text,
            at_secs: -1.0,
            choices: Vec::new(),
            is_question: false,
        });
        self.waker.wake();
        b
    }

    /// A handle that never reaches the desk (only if the queue lock was poisoned by a panicking thread).
    fn orphan(&self, speaker: Speaker, kind: BubbleKind, text: String) -> Bubble {
        Bubble {
            inner: Arc::new(Mutex::new(BubbleState {
                speaker,
                kind,
                text,
                life: Life::Default,
                choices: Vec::new(),
                answer: Some(Answer::Dismissed),
                shown_at: None,
                seq: 0,
                visible: false,
                truncated: false,
                expanded: false,
            })),
            waker: self.waker.clone(),
            log: self.log.clone(),
        }
    }

    /// `speaker` (a piece index, a `PocketId`, or a `Speaker`) says `text`.
    pub fn say(&self, speaker: impl Into<Speaker>, text: impl Into<String>) -> Bubble {
        self.speak(speaker.into(), BubbleKind::Speech, text)
    }

    /// `speaker` thinks `text`.
    pub fn think(&self, speaker: impl Into<Speaker>, text: impl Into<String>) -> Bubble {
        self.speak(speaker.into(), BubbleKind::Thought, text)
    }

    /// `speaker` asks `text` with `choices` as `(label, id)` pairs. Same as `say(..).choices(..)`: a star on the
    /// bubble, the choices on a radial menu, the picked id on the handle, and never a default answer.
    pub fn ask(&self, speaker: impl Into<Speaker>, text: impl Into<String>, choices: &[(&str, &str)]) -> Bubble {
        self.say(speaker, text).choices(choices)
    }

    fn drain(&self) -> Vec<Bubble> {
        self.shared.lock().map(|mut q| std::mem::take(&mut q.pending)).unwrap_or_default()
    }

    fn publish_live(&self, live: &[Bubble]) {
        if let Ok(mut q) = self.shared.lock() {
            q.live = live.to_vec();
        }
    }
}

/// Vertex density per grid cell from last frame: a cheap measure of how visually busy each area is.
#[derive(Default)]
pub(crate) struct BusyGrid {
    cols: usize,
    rows: usize,
    counts: Vec<u32>,
}

impl BusyGrid {
    /// Count, per cell, the triangles whose bounding box touches it: "layers of drawing here".
    pub fn from_mesh(viewport: Vec2, verts: &[crate::canvas::Vertex], indices: &[u32]) -> Self {
        let cols = ((viewport.x / BUSY_CELL).ceil() as usize).max(1);
        let rows = ((viewport.y / BUSY_CELL).ceil() as usize).max(1);
        let mut counts = vec![0u32; cols * rows];
        let cell = |v: f32, n: usize| ((v / BUSY_CELL).floor().max(0.0) as usize).min(n - 1);
        for tri in indices.chunks_exact(3) {
            let p = |i: u32| verts.get(i as usize).map(|v| v.pos);
            let (Some(a), Some(b), Some(c)) = (p(tri[0]), p(tri[1]), p(tri[2])) else { continue };
            let (x0, x1) = (a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]));
            let (y0, y1) = (a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]));
            if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) || x1 < 0.0 || y1 < 0.0 {
                continue;
            }
            let (cx0, cx1, cy0, cy1) = (cell(x0, cols), cell(x1, cols), cell(y0, rows), cell(y1, rows));
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    counts[cy * cols + cx] += 1;
                }
            }
        }
        Self { cols, rows, counts }
    }

    /// How much `r` would hide: mean layers per cell, plus a share of the busiest cell, so one small but
    /// important thing (a lone switch in a mostly empty card) can't hide inside a calm average.
    fn density(&self, r: &Rect) -> f32 {
        if self.counts.is_empty() {
            return 0.0;
        }
        let x0 = (r.x / BUSY_CELL).floor().max(0.0) as usize;
        let y0 = (r.y / BUSY_CELL).floor().max(0.0) as usize;
        let x1 = ((r.right() / BUSY_CELL).ceil() as usize).min(self.cols);
        let y1 = ((r.bottom() / BUSY_CELL).ceil() as usize).min(self.rows);
        if x1 <= x0 || y1 <= y0 {
            return 0.0;
        }
        let mut sum = 0u64;
        let mut peak = 0u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let n = self.counts[y * self.cols + x];
                sum += n as u64;
                peak = peak.max(n);
            }
        }
        sum as f32 / ((x1 - x0) * (y1 - y0)) as f32 + 0.5 * peak as f32
    }
}

/// Where a speaker's chain is, and where it's gliding to.
#[derive(Clone, Debug)]
struct Float {
    speaker: Speaker,
    pos: Vec2,
    target: Vec2,
    upward: bool,
    fast: bool,
    /// 1 = fully shown. Drops to 0 and back when the chain must hop rather than glide.
    alpha: f32,
    hopping: bool,
    /// Where the user dropped it. `Some` = pinned: no calm-space search, only alarm/window nudges.
    pin: Option<Vec2>,
    /// Being carried right now: position follows the pointer.
    carried: bool,
}

/// A press on a balloon that hasn't been released yet.
#[derive(Clone)]
struct Press {
    start: Vec2,
    bubble: Bubble,
    speaker: Speaker,
    /// Pointer minus chain position at the moment the drag began.
    grab: Vec2,
    on_badge: bool,
    question: bool,
    title: String,
    dragging: bool,
}

/// One laid-out balloon of a chain.
#[derive(Clone)]
struct Balloon {
    bubble: Bubble,
    kind: BubbleKind,
    question: bool,
    lines: Vec<String>,
    /// Per line: drawn as code (mono, left-aligned as a block)?
    code: Vec<bool>,
    /// Drawn rect (animates toward `full`).
    rect: Rect,
    /// Where the balloon is heading, at its full size; text is laid out here and clipped to `rect`.
    full: Rect,
    /// Centre of the yellow "..." badge, if text is hidden.
    badge: Option<Vec2>,
    /// Rect of the speaker for the tail (only the balloon nearest the speaker has a tail).
    tail_to: Option<Rect>,
    /// Radial-menu answer channel while its choices are open.
    menu: Option<RadialVar>,
    /// Fade (1 = opaque) while the chain hops.
    alpha: f32,
    /// Draw the tail as a long hairline (chain is carried or pinned away from its speaker).
    straw: bool,
}

/// The desk's bubble layer: active bubbles, layout, drawing, and input.
pub(crate) struct BubbleLayer {
    pub voice: Voice,
    active: Vec<Bubble>,
    placed: Vec<Balloon>,
    menus: Vec<(Bubble, RadialVar)>,
    floats: Vec<Float>,
    /// Animated balloon sizes, keyed by bubble identity.
    sizes: Vec<(usize, Vec2)>,
    animating: bool,
    /// Last frame's busyness map (pieces, pockets, popup: everything under the bubbles).
    pub busy: BusyGrid,
    /// The map was built last frame. The desk skips building it while nobody talks, so a newly arrived bubble waits
    /// one frame for a fresh map instead of being placed by a stale one.
    pub busy_fresh: bool,
    start: Instant,
    manual_clock: Option<f64>,
    pending_radial: Option<RadialRequest>,
    pending_radial_speaker: Option<Speaker>,
    press: Option<Press>,
}

impl BubbleLayer {
    pub fn new(waker: Waker) -> Self {
        Self {
            voice: Voice::new(waker),
            active: Vec::new(),
            placed: Vec::new(),
            menus: Vec::new(),
            floats: Vec::new(),
            sizes: Vec::new(),
            animating: false,
            busy: BusyGrid::default(),
            busy_fresh: false,
            start: Instant::now(),
            manual_clock: None,
            pending_radial: None,
            pending_radial_speaker: None,
            press: None,
        }
    }
}

impl BubbleLayer {
    pub fn now(&self) -> f64 {
        self.manual_clock.unwrap_or_else(|| self.start.elapsed().as_secs_f64())
    }

    #[cfg(test)]
    pub fn set_clock(&mut self, t: f64) {
        self.manual_clock = Some(t);
    }

    /// Bubbles still alive.
    #[cfg(test)]
    pub fn live_count(&self) -> usize {
        self.active.len()
    }

    /// Anything live or waiting to be shown?
    pub fn has_bubbles(&self) -> bool {
        !self.active.is_empty()
    }

    /// Pull new requests, expire old ones, collect radial answers, enforce chain caps.
    pub fn step(&mut self) {
        self.active.extend(self.voice.drain());
        let now = self.now();
        for (b, var) in &self.menus {
            if let Some(id) = var.take() {
                b.finish(Answer::Choice(id));
            }
        }
        let held = self.press.as_ref().filter(|p| p.dragging).map(|p| p.bubble.clone());
        for b in &self.active {
            if held.as_ref().is_some_and(|h| Arc::ptr_eq(&h.inner, &b.inner)) {
                continue; // in someone's hand
            }
            if let Some(Snap { life: Life::Secs(s), shown_at: Some(t0), expanded: false, .. }) = b.snapshot() {
                if now - t0 >= s as f64 {
                    // A question running out reports TimedOut: no answer, never a guessed one.
                    b.finish(Answer::TimedOut);
                }
            }
        }
        // Cap each speaker's chain: retire the oldest statements first.
        for sp in self.speakers() {
            let mut mine: Vec<&Bubble> =
                self.active.iter().filter(|b| b.snapshot().is_some_and(|s| s.speaker == sp) && !b.is_done()).collect();
            mine.sort_by_key(|b| b.snapshot().map(|s| s.seq).unwrap_or(0));
            let mut excess = mine.len().saturating_sub(MAX_CHAIN);
            for b in mine {
                if excess == 0 {
                    break;
                }
                if !b.is_question() {
                    b.finish(Answer::Dismissed);
                    excess -= 1;
                }
            }
        }
        self.active.retain(|b| !b.is_done());
        self.menus.retain(|(b, _)| !b.is_done());
        self.voice.publish_live(&self.active);
    }

    /// Distinct speakers with live bubbles, in first-spoke order.
    pub fn speakers(&self) -> Vec<Speaker> {
        let mut out: Vec<Speaker> = Vec::new();
        for b in &self.active {
            if let Some(s) = b.snapshot().map(|s| s.speaker) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        out
    }

    /// Lay out every speaker's chain. `speakers` maps each live speaker to where it is on screen; `obstacles` is
    /// everything a bubble might cover (tagged, so covering another talker costs more); `forbidden` holds
    /// urgent pieces and the popup banner.
    #[allow(clippy::too_many_arguments)]
    pub fn layout(
        &mut self,
        text: &mut TextEngine,
        scale: f32,
        viewport: Vec2,
        dt: f32,
        speakers: &[(Speaker, Rect)],
        obstacles: &[(Speaker, Rect)],
        controls: &[Rect],
        forbidden: &[Rect],
    ) {
        self.placed.clear();
        for b in &self.active {
            b.with(|st| st.visible = false);
        }
        let now = self.now();
        let max_w = (viewport.x * 0.30).clamp(120.0, 320.0);
        let size = FONT_SIZE * scale; // layout in screen pixels: the canvas will multiply by the same scale

        // Group live bubbles by speaker, oldest first.
        let mut chains: Vec<(Speaker, Vec<Bubble>)> = Vec::new();
        let mut sorted: Vec<Bubble> = self.active.clone();
        sorted.sort_by_key(|b| b.snapshot().map(|s| s.seq).unwrap_or(0));
        for b in sorted {
            let Some(sp) = b.snapshot().map(|s| s.speaker) else { continue };
            match chains.iter_mut().find(|(s, _)| *s == sp) {
                Some((_, v)) => v.push(b),
                None => chains.push((sp, vec![b])),
            }
        }

        // Pinned (user-placed) chains claim their ground first; automatic ones route around them.
        chains.sort_by_key(|(sp, _)| !self.floats.iter().any(|f| f.speaker == *sp && (f.pin.is_some() || f.carried)));
        let mut taken: Vec<Rect> = forbidden.to_vec();
        let talkers: Vec<Speaker> = chains.iter().map(|(s, _)| *s).collect();
        let mut new_sizes: Vec<(usize, Vec2)> = Vec::new();
        self.animating = false;
        // Tails of chains placed so far this frame: (balloon centre, speaker centre).
        let mut tails: Vec<(Vec2, Vec2)> = Vec::new();
        self.floats.retain(|f| talkers.contains(&f.speaker));
        let view = Rect::new(4.0, 4.0, viewport.x - 8.0, viewport.y - 8.0);
        for (sp, chain) in chains {
            let Some(sp_rect) = speakers.iter().find(|(s, _)| *s == sp).map(|(_, r)| *r) else { continue };
            let legal = |r: &Rect| {
                r.x >= view.x
                    && r.y >= view.y
                    && r.right() <= view.right()
                    && r.bottom() <= view.bottom()
                    && !overlaps(r, &sp_rect)
                    && taken.iter().all(|t| !overlaps(r, t))
            };
            let busy = &self.busy;
            let score = |r: &Rect| -> f32 {
                let talker_cover: f32 = obstacles
                    .iter()
                    .filter(|(who, or)| *who != sp && talkers.contains(who) && !overlaps(or, &sp_rect))
                    .map(|(_, or)| overlap_area(r, or))
                    .sum::<f32>()
                    / (r.w * r.h).max(1.0);
                let my_tail = (r.center(), sp_rect.center());
                let crossings = tails
                    .iter()
                    .filter(|(a, b)| segments_cross(my_tail.0, my_tail.1, *a, *b) || segment_hits_rect(*a, *b, r))
                    .count() as f32;
                // Share of each control hidden (half a button hidden is as bad as all of it).
                let control_cover: f32 = controls
                    .iter()
                    .filter(|c| !overlaps(c, &sp_rect))
                    .map(|c| (overlap_area(r, c) / (c.w * c.h).max(1.0)).min(1.0).sqrt())
                    .sum();
                busy.density(r)
                    + talker_cover * TALKER_PENALTY
                    + control_cover * CONTROL_PENALTY
                    + crossings * CROSS_PENALTY
            };

            // Expanded bubbles try their full width first, then narrower (taller) widths, then the normal size, so
            // revealing more never makes a bubble vanish for lack of room.
            let lh0 = text.measure(FontRole::Ui, "Mg", size).y.max(size);
            let exp_full = (viewport.x * 0.45).clamp(160.0, 520.0).max(max_w);
            let any_expanded = chain.iter().any(|b| b.is_expanded());
            let attempts: Vec<Option<f32>> = if any_expanded {
                let mut v: Vec<Option<f32>> =
                    [1.0_f32, 0.85, 0.7, 0.55].iter().map(|k| Some((exp_full * k).max(max_w))).collect();
                v.push(None);
                v
            } else {
                vec![None]
            };
            let n_attempts = attempts.len();
            let mut chosen = None;
            for (attempt, exp_w) in attempts.into_iter().enumerate() {
                // Measure every balloon in the chain at this width.
                let mut sizes: Vec<(Vec<String>, Vec<bool>, Vec2)> = Vec::new();
                let mut last_widths: Vec<(f32, bool)> = Vec::new();
                for b in &chain {
                    let Some(Snap { text: txt, question, expanded, .. }) = b.snapshot() else { continue };
                    let (w_cap, line_cap) = match (expanded, exp_w) {
                        (true, Some(w)) => (w, (((viewport.y * 0.7 - PAD * 2.0) / lh0).floor() as usize).max(MAX_LINES)),
                        _ => (max_w, MAX_LINES),
                    };
                    let Wrapped { lines, code, widest: w, line_h: lh, truncated } =
                        wrap_lines(text, size, &txt, w_cap, line_cap);
                    let last_w = lines
                        .last()
                        .map(|l| text.measure(role(code.last().copied().unwrap_or(false)), l, size).x)
                        .unwrap_or(0.0);
                    last_widths.push((last_w, truncated));
                    let star = if question { 16.0 } else { 0.0 };
                    let w = if truncated { w.max(last_w + BADGE_W) } else { w };
                    let h = lines.len() as f32 * lh + PAD * 2.0;
                    sizes.push((lines, code, Vec2::new(w + PAD * 2.0 + star, h)));
                }
                if sizes.is_empty() {
                    break;
                }
                let chain_w = sizes.iter().map(|s| s.2.x).fold(0.0_f32, f32::max);
                let chain_h = sizes.iter().map(|s| s.2.y).sum::<f32>() + LINK_GAP * (sizes.len() - 1) as f32;

                // Candidate chain boxes around the speaker: above, right, below, left; several alignments each.
                let gap = TAIL_LEN - TAIL_BITE;
                let mut candidates: Vec<(Rect, bool)> = Vec::new(); // (box, stacks upward)
                let aligns = [0.5_f32, 0.0, 1.0, 0.25, 0.75];
                for &ax in &aligns {
                    let x = sp_rect.x + (sp_rect.w - chain_w) * ax;
                    candidates.push((Rect::new(x, sp_rect.y - gap - chain_h, chain_w, chain_h), true));
                }
                for &ay in &aligns {
                    let y = sp_rect.y + (sp_rect.h - chain_h) * ay;
                    candidates.push((Rect::new(sp_rect.right() + gap, y, chain_w, chain_h), false));
                }
                for &ax in &aligns {
                    let x = sp_rect.x + (sp_rect.w - chain_w) * ax;
                    candidates.push((Rect::new(x, sp_rect.bottom() + gap, chain_w, chain_h), false));
                }
                for &ay in &aligns {
                    let y = sp_rect.y + (sp_rect.h - chain_h) * ay;
                    candidates.push((Rect::new(sp_rect.x - gap - chain_w, y, chain_w, chain_h), false));
                }
                let best = candidates
                    .iter()
                    .enumerate()
                    .filter(|(_, (r, _))| legal(r))
                    .min_by(|(ia, (ra, _)), (ib, (rb, _))| {
                        (score(ra) + *ia as f32 * 0.01).total_cmp(&(score(rb) + *ib as f32 * 0.01))
                    })
                    .map(|(_, c)| *c);
                if best.is_some() || attempt + 1 == n_attempts {
                    chosen = Some((sizes, last_widths, chain_w, chain_h, best));
                    break;
                }
            }
            let Some((sizes, last_widths, chain_w, chain_h, best)) = chosen else { continue };
            for (b, (_, truncated)) in chain.iter().zip(&last_widths) {
                b.with(|st| st.truncated = *truncated);
            }

            // Float: keep heading where we were going unless that became illegal or somewhere is clearly calmer.
            let prev = self.floats.iter().position(|f| f.speaker == sp);
            if prev.is_none() && !self.busy_fresh {
                continue; // first placement waits one frame for a fresh busyness map
            }
            let (boxr, upward) = match (prev, best) {
                (None, None) => continue, // nowhere legal: wait (unshown, unexpired)
                (None, Some((r, up))) => {
                    self.floats.push(Float {
                        speaker: sp,
                        pos: Vec2::new(r.x, r.y),
                        target: Vec2::new(r.x, r.y),
                        upward: up,
                        fast: false,
                        alpha: 1.0,
                        hopping: false,
                        pin: None,
                        carried: false,
                    });
                    (r, up)
                }
                (Some(i), _) if self.floats[i].carried => {
                    // In the user's hand: follow the pointer, only kept inside the window.
                    let f = &mut self.floats[i];
                    f.alpha = 1.0;
                    f.hopping = false;
                    let x = f.pos.x.clamp(view.x, (view.right() - chain_w).max(view.x));
                    let y = f.pos.y.clamp(view.y, (view.bottom() - chain_h).max(view.y));
                    (Rect::new(x, y, chain_w, chain_h), f.upward)
                }
                (Some(i), best) => {
                    let f = &mut self.floats[i];
                    let target_rect = Rect::new(f.target.x, f.target.y, chain_w, chain_h);
                    if let Some(pin) = f.pin {
                        // The user's spot, unless an alarm or the window edge says otherwise.
                        let clear = |r: &Rect| {
                            r.x >= view.x
                                && r.y >= view.y
                                && r.right() <= view.right()
                                && r.bottom() <= view.bottom()
                                && forbidden.iter().all(|z| !overlaps(r, z))
                        };
                        let reach = viewport.x.hypot(viewport.y);
                        match nearest_clear(pin, Vec2::new(chain_w, chain_h), view, reach, clear) {
                            Some(spot) if spot != f.target => {
                                f.target = spot;
                                f.fast = true;
                            }
                            Some(_) => {}
                            None => {
                                self.floats.remove(i);
                                continue;
                            }
                        }
                    } else {
                        match best {
                            _ if legal(&target_rect) => {
                                if let Some((r, up)) = best {
                                    let calmer = score(&r) < score(&target_rect) * 0.6 - 0.5;
                                    if calmer {
                                        f.target = Vec2::new(r.x, r.y);
                                        f.upward = up;
                                        f.fast = false;
                                    }
                                }
                            }
                            Some((r, up)) => {
                                f.target = Vec2::new(r.x, r.y);
                                f.upward = up;
                                f.fast = true;
                            }
                            None => {
                                self.floats.remove(i);
                                continue;
                            }
                        }
                    }
                    // Would sliding there cross the speaker or forbidden ground? Then hop (fade out, move, fade in).
                    if f.pos != f.target && !f.hopping {
                        let crosses = (1..=12).any(|k| {
                            let t = k as f32 / 12.0;
                            let r = Rect::new(
                                f.pos.x + (f.target.x - f.pos.x) * t,
                                f.pos.y + (f.target.y - f.pos.y) * t,
                                chain_w,
                                chain_h,
                            );
                            overlaps(&r, &sp_rect) || forbidden.iter().any(|z| overlaps(&r, z))
                        });
                        f.hopping = crosses;
                    }
                    if f.hopping {
                        f.alpha = (f.alpha - FADE_RATE * dt.max(0.0)).max(0.0);
                        if f.alpha <= 0.0 {
                            f.pos = f.target;
                            f.hopping = false;
                        }
                    } else {
                        f.alpha = (f.alpha + FADE_RATE * dt.max(0.0)).min(1.0);
                        let k = if f.fast { GLIDE_FAST } else { GLIDE_SLOW };
                        let a = 1.0 - (-k * dt.max(0.0)).exp();
                        f.pos = Vec2::new(f.pos.x + (f.target.x - f.pos.x) * a, f.pos.y + (f.target.y - f.pos.y) * a);
                        if (f.target.x - f.pos.x).abs() < 0.5 && (f.target.y - f.pos.y).abs() < 0.5 {
                            f.pos = f.target;
                            f.fast = false;
                        }
                    }
                    // Keep the floating box on screen even mid-glide.
                    let x = f.pos.x.clamp(view.x, (view.right() - chain_w).max(view.x));
                    let y = f.pos.y.clamp(view.y, (view.bottom() - chain_h).max(view.y));
                    (Rect::new(x, y, chain_w, chain_h), f.upward)
                }
            };
            if let Some(f) = self.floats.iter().find(|f| f.speaker == sp) {
                let target = Rect::new(f.target.x, f.target.y, chain_w, chain_h);
                taken.push(target.inset(-3.0, -3.0));
                tails.push((target.center(), sp_rect.center()));
            }
            taken.push(boxr.inset(-3.0, -3.0));

            let chain_alpha = self.floats.iter().find(|f| f.speaker == sp).map(|f| f.alpha).unwrap_or(1.0);
            let handled = self.floats.iter().any(|f| f.speaker == sp && (f.pin.is_some() || f.carried));
            // Stack balloons: the oldest sits nearest the speaker.
            let mut cursor = if upward { boxr.bottom() } else { boxr.y };
            for (i, ((b, (lines, code, sz)), (last_w, truncated))) in chain.iter().zip(sizes).zip(last_widths).enumerate() {
                let x = boxr.x + (boxr.w - sz.x) * 0.5;
                let rect = if upward {
                    cursor -= sz.y;
                    let r = Rect::new(x, cursor, sz.x, sz.y);
                    cursor -= LINK_GAP;
                    r
                } else {
                    let r = Rect::new(x, cursor, sz.x, sz.y);
                    cursor += sz.y + LINK_GAP;
                    r
                };
                let (kind, question, shown_at) =
                    b.snapshot().map(|s| (s.kind, s.question, s.shown_at)).unwrap_or((BubbleKind::Speech, false, None));
                b.with(|st| {
                    st.visible = true;
                    if shown_at.is_none() {
                        st.shown_at = Some(now);
                    }
                });
                // Animate size toward the target, anchored on the side facing the speaker.
                let key = Arc::as_ptr(&b.inner) as usize;
                let prev = self.sizes.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or(Vec2::new(rect.w, rect.h));
                let a = 1.0 - (-RESIZE_RATE * dt.max(0.0)).exp();
                let mut cur = Vec2::new(prev.x + (rect.w - prev.x) * a, prev.y + (rect.h - prev.y) * a);
                if (cur.x - rect.w).abs() < 0.5 && (cur.y - rect.h).abs() < 0.5 {
                    cur = Vec2::new(rect.w, rect.h);
                } else {
                    self.animating = true;
                }
                new_sizes.push((key, cur));
                let drawn = Rect::new(
                    rect.center().x - cur.x * 0.5,
                    if upward { rect.bottom() - cur.y } else { rect.y },
                    cur.x,
                    cur.y,
                );
                let text_w = rect.w - if question { 16.0 } else { 0.0 };
                let line_h = (rect.h - PAD * 2.0) / lines.len().max(1) as f32;
                let badge = truncated.then(|| {
                    let group = last_w + BADGE_W;
                    Vec2::new(
                        rect.x + text_w * 0.5 + group * 0.5 - BADGE_R,
                        rect.y + PAD + line_h * (lines.len() as f32 - 0.5),
                    )
                });
                self.placed.push(Balloon {
                    bubble: b.clone(),
                    kind,
                    question,
                    lines,
                    code,
                    rect: drawn,
                    full: rect,
                    badge,
                    tail_to: (i == 0).then_some(sp_rect),
                    menu: self.menus.iter().find(|(m, _)| Arc::ptr_eq(&m.inner, &b.inner)).map(|(_, v)| v.clone()),
                    alpha: chain_alpha,
                    straw: handled && rect_gap(&drawn, &sp_rect) > TAIL_LEN,
                });
            }
        }
        self.sizes = new_sizes;
    }

    /// Pointer input. Presses on a balloon are claimed; the matching moves and release are then ours too (a
    /// gesture the pieces never saw the start of shouldn't reach them). Returns true if consumed.
    pub fn pointer(&mut self, ev: &crate::piece::Event) -> bool {
        use crate::piece::Event;
        match *ev {
            Event::PointerDown(p) => self.press_at(p),
            Event::PointerMove(p) => {
                let Some(press) = self.press.as_mut() else { return false };
                if !press.dragging && (p.x - press.start.x).hypot(p.y - press.start.y) > DRAG_MIN {
                    press.dragging = true;
                }
                if press.dragging {
                    let (sp, grab) = (press.speaker, press.grab);
                    if let Some(f) = self.floats.iter_mut().find(|f| f.speaker == sp) {
                        let at = Vec2::new(p.x - grab.x, p.y - grab.y);
                        f.carried = true;
                        f.pos = at;
                        f.target = at;
                        f.pin = Some(at);
                    }
                }
                true
            }
            Event::PointerUp(p) => {
                let Some(press) = self.press.take() else { return false };
                if press.dragging {
                    let now = self.now();
                    if let Some(f) = self.floats.iter_mut().find(|f| f.speaker == press.speaker) {
                        f.carried = false;
                        f.pin = Some(f.pos);
                    }
                    // Whoever moved it means to read it: the countdown starts over.
                    press.bubble.with(|st| st.shown_at = Some(now));
                } else if press.on_badge {
                    press.bubble.expand();
                } else if press.question {
                    self.ask_menu(&press.bubble, p, press.title);
                } else {
                    press.bubble.finish(Answer::Clicked);
                }
                true
            }
            _ => false,
        }
    }

    /// A question's choices as a star menu at `at`.
    fn ask_menu(&mut self, bubble: &Bubble, at: Vec2, title: String) {
        let choices = bubble.with(|b| b.choices.clone()).unwrap_or_default();
        let var = RadialVar::new();
        let nodes: Vec<RadialNode> = choices.iter().map(|(label, id)| RadialNode::leaf(label.clone(), id.clone())).collect();
        self.menus.retain(|(b, _)| !Arc::ptr_eq(&b.inner, &bubble.inner));
        self.menus.push((bubble.clone(), var.clone()));
        self.pending_radial_speaker = bubble.with(|b| b.speaker);
        self.pending_radial = Some(RadialRequest { anchor: at, title, nodes, target: var });
    }

    /// Keyboard: do what a click does. A question opens its star menu at its centre; a statement goes away; a
    /// "..." badge (a cut-short balloon) expands first. Returns whether `bubble` was on screen.
    pub(crate) fn activate(&mut self, bubble: &Bubble) -> bool {
        let Some(b) = self.placed.iter().find(|b| b.bubble.same(bubble)) else { return false };
        let (at, question, badge, title) = (b.rect.center(), b.question, b.badge.is_some(), b.lines.first().cloned().unwrap_or_default());
        if badge && !bubble.is_expanded() {
            bubble.expand();
        } else if question {
            self.ask_menu(bubble, at, title);
        } else {
            bubble.finish(Answer::Clicked);
        }
        true
    }

    /// Balloons on screen that the keyboard can focus: the first balloon of each chain, with its rect.
    pub(crate) fn focusables(&self) -> Vec<(Bubble, Rect)> {
        self.placed.iter().filter(|b| b.alpha > 0.5).map(|b| (b.bubble.clone(), b.rect)).collect()
    }

    /// Start a press if `p` is on a shown balloon (badge first, it sits on top).
    fn press_at(&mut self, p: Vec2) -> bool {
        let on_badge = |b: &Balloon| b.badge.is_some_and(|c| (p.x - c.x).hypot(p.y - c.y) <= BADGE_R + 5.0);
        let Some(hit) = self
            .placed
            .iter()
            .rev()
            .find(|b| b.alpha > 0.5 && (on_badge(b) || b.rect.inset(-2.0, -2.0).contains(p)))
        else {
            return false;
        };
        let Some(speaker) = hit.bubble.snapshot().map(|s| s.speaker) else { return false };
        let pos = self.floats.iter().find(|f| f.speaker == speaker).map(|f| f.pos).unwrap_or(p);
        self.press = Some(Press {
            start: p,
            bubble: hit.bubble.clone(),
            speaker,
            grab: Vec2::new(p.x - pos.x, p.y - pos.y),
            on_badge: on_badge(hit),
            question: hit.question,
            title: hit.lines.first().cloned().unwrap_or_default(),
            dragging: false,
        });
        true
    }

    /// Radial menu a question bubble asked for this frame, along with the speaker who asked it.
    pub fn take_radial_request_with_speaker(&mut self) -> Option<(Option<Speaker>, RadialRequest)> {
        let sp = self.pending_radial_speaker.take();
        self.pending_radial.take().map(|r| (sp, r))
    }

    /// Rects of balloons currently on screen.
    pub fn balloon_rects(&self) -> Vec<Rect> {
        self.placed.iter().map(|b| b.rect).collect()
    }

    /// Seconds until a bubble needs a frame: the earliest expiry (or a soon re-check for unplaced ones).
    pub fn next_frame_in(&self) -> f32 {
        if self.animating || self.floats.iter().any(|f| f.pos != f.target || f.alpha < 1.0) {
            return 0.0; // gliding, fading or resizing
        }
        let now = self.now();
        let mut wait = f32::INFINITY;
        for b in &self.active {
            match b.snapshot() {
                Some(Snap { life: Life::Secs(s), shown_at: Some(t0), .. }) => {
                    wait = wait.min(((t0 + s as f64) - now).max(0.0) as f32)
                }
                // Unshown: right away if it's only waiting for a fresh map, else re-check soon.
                Some(Snap { shown_at: None, .. }) => wait = wait.min(if self.busy_fresh { 0.25 } else { 0.0 }),
                _ => {}
            }
        }
        wait
    }

    pub fn draw(&self, c: &mut dyn Canvas) {
        // Ink pass (silhouettes enlarged by the outline width), then paper pass, then text.
        for pass in 0..2 {
            let (base, grow) = if pass == 0 { (INK, OUTLINE) } else { (PAPER, 0.0) };
            for (i, b) in self.placed.iter().enumerate() {
                let col = [base[0], base[1], base[2], base[3] * b.alpha];
                // Link bar to the next balloon of the same chain.
                if let Some(next) = self.placed.get(i + 1) {
                    if next.tail_to.is_none() {
                        let (a, z) = (b.rect, next.rect);
                        let x = (a.center().x + z.center().x) * 0.5;
                        let (y0, y1) = if a.y < z.y { (a.bottom() - 4.0, z.y + 4.0) } else { (z.bottom() - 4.0, a.y + 4.0) };
                        let bar = Rect::new(x - 5.0 - grow, y0, 10.0 + grow * 2.0, (y1 - y0).max(0.0));
                        if b.kind == BubbleKind::Thought {
                            let mid = Vec2::new(x, (y0 + y1) * 0.5);
                            c.fill_circle(mid, 3.5 + grow, col);
                        } else {
                            c.fill_rect(bar, col);
                        }
                    }
                }
                match b.kind {
                    BubbleKind::Speech => {
                        c.fill_rounded_rect(b.rect.inset(-grow, -grow), 9.0 + grow, col);
                        if let (Some(sp), true) = (b.tail_to, b.straw) {
                            // Long tail: opaque taper off the balloon, then a see-through hairline.
                            let (exit, d, end) = straw_geometry(b.rect, sp);
                            let n = Vec2::new(-d.y, d.x);
                            let half = 7.0 + grow;
                            let base_a = Vec2::new(exit.x + n.x * half - d.x * 2.0, exit.y + n.y * half - d.y * 2.0);
                            let base_b = Vec2::new(exit.x - n.x * half - d.x * 2.0, exit.y - n.y * half - d.y * 2.0);
                            let tip_len = STRAW_TAPER + grow * 1.6;
                            let tip = Vec2::new(exit.x + d.x * tip_len, exit.y + d.y * tip_len);
                            fill_triangle(c, base_a, base_b, tip, col);
                            if pass == 0 {
                                let from = Vec2::new(exit.x + d.x * (STRAW_TAPER - 4.0), exit.y + d.y * (STRAW_TAPER - 4.0));
                                // Two-tone like the balloon (ink edge, paper core) so it reads on dark and light cards.
                                let edge = [INK[0], INK[1], INK[2], STRAW_ALPHA * b.alpha];
                                let core = [PAPER[0], PAPER[1], PAPER[2], STRAW_ALPHA * 1.6 * b.alpha];
                                fill_line(c, from, end, 3.2, edge);
                                c.fill_circle(end, 3.2, edge);
                                fill_line(c, from, end, 1.4, core);
                                c.fill_circle(end, 2.0, core);
                            }
                        } else if let Some(sp) = b.tail_to {
                            let (base_a, base_b, tip) = tail_geometry(b.rect, sp);
                            let g = grow * 1.6;
                            let center = Vec2::new((base_a.x + base_b.x + tip.x) / 3.0, (base_a.y + base_b.y + tip.y) / 3.0);
                            let push = |p: Vec2| {
                                let d = Vec2::new(p.x - center.x, p.y - center.y);
                                let l = (d.x * d.x + d.y * d.y).sqrt().max(1e-3);
                                Vec2::new(p.x + d.x / l * g, p.y + d.y / l * g)
                            };
                            fill_triangle(c, push(base_a), push(base_b), push(tip), col);
                        }
                    }
                    BubbleKind::Thought => {
                        let r = b.rect;
                        c.fill_rounded_rect(r.inset(-grow, -grow), 12.0 + grow, col);
                        // Bumps around the edge.
                        let bump = 7.0;
                        let nx = ((r.w / (bump * 1.6)).floor() as usize).max(2);
                        let ny = ((r.h / (bump * 1.6)).floor() as usize).max(1);
                        for k in 0..=nx {
                            let x = r.x + r.w * k as f32 / nx as f32;
                            c.fill_circle(Vec2::new(x, r.y + 1.0), bump + grow, col);
                            c.fill_circle(Vec2::new(x, r.bottom() - 1.0), bump + grow, col);
                        }
                        for k in 0..=ny {
                            let y = r.y + r.h * k as f32 / ny as f32;
                            c.fill_circle(Vec2::new(r.x + 1.0, y), bump + grow, col);
                            c.fill_circle(Vec2::new(r.right() - 1.0, y), bump + grow, col);
                        }
                        if let (Some(sp), true) = (b.tail_to, b.straw) {
                            // Long trail: two solid puffs, then faint dots all the way to the thinker.
                            let (exit, d, end) = straw_geometry(r, sp);
                            for (k, rad) in [(9.0_f32, 5.0_f32), (20.0, 3.5)] {
                                c.fill_circle(Vec2::new(exit.x + d.x * k, exit.y + d.y * k), rad + grow, col);
                            }
                            if pass == 0 {
                                let edge = [INK[0], INK[1], INK[2], STRAW_ALPHA * b.alpha];
                                let core = [PAPER[0], PAPER[1], PAPER[2], STRAW_ALPHA * 1.6 * b.alpha];
                                let total = (end.x - exit.x).hypot(end.y - exit.y);
                                let mut k = 32.0;
                                while k <= total {
                                    let at = Vec2::new(exit.x + d.x * k, exit.y + d.y * k);
                                    c.fill_circle(at, 2.8, edge);
                                    c.fill_circle(at, 1.8, core);
                                    k += 10.0;
                                }
                            }
                        } else if let Some(sp) = b.tail_to {
                            // Trail of puffs from the balloon's edge facing the speaker out to the tail tip.
                            let (ba, bb, tip) = tail_geometry(r, sp);
                            let start = Vec2::new((ba.x + bb.x) * 0.5, (ba.y + bb.y) * 0.5);
                            for (k, rad) in [(0.55_f32, 5.5_f32), (1.0, 3.5)] {
                                let p = Vec2::new(start.x + (tip.x - start.x) * k, start.y + (tip.y - start.y) * k);
                                c.fill_circle(p, rad + grow, col);
                            }
                        }
                    }
                }
            }
        }
        // Text and question stars.
        let size = FONT_SIZE;
        for b in &self.placed {
            // Text is laid out at the balloon's full size and clipped to its (possibly still growing) outline.
            c.push_clip(b.rect.inset(1.0, 1.0));
            let f = b.full;
            let line_h = (f.h - PAD * 2.0) / b.lines.len().max(1) as f32;
            let text_w = f.w - if b.question { 16.0 } else { 0.0 };
            let ink = [INK[0], INK[1], INK[2], b.alpha];
            let last = b.lines.len().saturating_sub(1);
            // Code lines line up on one left edge: the widest code line is centred, the rest share its left.
            let code_w = b
                .lines
                .iter()
                .zip(&b.code)
                .filter(|(_, c)| **c)
                .map(|(l, _)| c.measure_text(FontRole::Mono, l, size).x)
                .fold(0.0_f32, f32::max);
            let code_x = f.x + text_w * 0.5 - code_w * 0.5;
            for (i, line) in b.lines.iter().enumerate() {
                let y = f.y + PAD + line_h * (i as f32 + 0.5);
                let is_code = b.code.get(i).copied().unwrap_or(false);
                let face = role(is_code);
                if i == last && b.badge.is_some() {
                    // Last line and badge are centred together as one group.
                    let w = c.measure_text(face, line, size).x;
                    let x = f.x + text_w * 0.5 - (w + BADGE_W) * 0.5;
                    c.text(face, line, Vec2::new(x, y), size, ink, Align::Left);
                } else if is_code {
                    c.text(face, line, Vec2::new(code_x, y), size, ink, Align::Left);
                } else {
                    c.text(face, line, Vec2::new(f.x + text_w * 0.5, y), size, ink, Align::Center);
                }
            }
            if let Some(bc) = b.badge {
                c.fill_circle(bc, BADGE_R + 1.0, [INK[0], INK[1], INK[2], b.alpha]);
                c.fill_circle(bc, BADGE_R, [BADGE_YELLOW[0], BADGE_YELLOW[1], BADGE_YELLOW[2], b.alpha]);
                c.text(FontRole::Mono, "...", Vec2::new(bc.x, bc.y - 1.5), TEXT_SMALL, ink, Align::Center);
            }
            c.pop_clip();
            if b.question {
                let open = b.menu.is_some();
                let star_c = Vec2::new(b.rect.right() - 12.0, b.rect.y + 12.0);
                let star = if open { [0.85, 0.55, 0.10, b.alpha] } else { [0.62, 0.48, 0.18, b.alpha] };
                crate::widgets::gauge::draw_star(c, star_c, 6.5, star);
            }
        }
    }
}

/// Font for a wrapped line: code lines (a paragraph wrapped in backticks) use the mono face.
fn role(code: bool) -> FontRole {
    if code { FontRole::Mono } else { FontRole::Ui }
}

/// Is this paragraph a code line? A whole line wrapped in backticks: `` `let q = desk.ask(..);` ``.
fn code_body(para: &str) -> Option<&str> {
    let p = para.trim_end();
    (p.len() >= 2 && p.starts_with('`') && p.ends_with('`')).then(|| &p[1..p.len() - 1])
}

/// Wrapped bubble text: one entry per line, with whether it's a code line.
struct Wrapped {
    lines: Vec<String>,
    code: Vec<bool>,
    widest: f32,
    line_h: f32,
    truncated: bool,
}

/// Greedy word wrap for prose (very long words break by character); code lines (whole paragraph in backticks)
/// keep their spacing, use the mono face, and break only by character. At most `max_lines` are kept; if anything
/// was cut, the last line is shortened to leave room for the "..." badge.
fn wrap_lines(text: &mut TextEngine, size: f32, s: &str, max_w: f32, max_lines: usize) -> Wrapped {
    let mut lines: Vec<String> = Vec::new();
    let mut code: Vec<bool> = Vec::new();
    for para in s.split('\n') {
        if let Some(body) = code_body(para) {
            let mut chunk = String::new();
            for ch in body.chars() {
                chunk.push(ch);
                if text.measure(FontRole::Mono, &chunk, size).x > max_w && chunk.chars().count() > 1 {
                    chunk.pop();
                    // Prefer to break just after a space, comma, bracket or dot in the back half of the line.
                    let n = chunk.chars().count();
                    let cut = chunk
                        .char_indices()
                        .enumerate()
                        .filter(|(k, (_, c))| *k * 5 >= n * 2 && matches!(c, ' ' | ',' | '(' | '.' | ';'))
                        .map(|(_, (at, c))| at + c.len_utf8())
                        .last();
                    let carry = match cut {
                        Some(at) if at < chunk.len() => chunk.split_off(at),
                        _ => String::new(),
                    };
                    lines.push(std::mem::take(&mut chunk));
                    code.push(true);
                    chunk = carry;
                    chunk.push(ch);
                }
            }
            lines.push(chunk);
            code.push(true);
            continue;
        }
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if text.measure(FontRole::Ui, &candidate, size).x <= max_w {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                code.push(false);
            }
            // The word alone may still be too wide: break it by characters.
            let mut chunk = String::new();
            for ch in word.chars() {
                chunk.push(ch);
                if text.measure(FontRole::Ui, &chunk, size).x > max_w && chunk.chars().count() > 1 {
                    chunk.pop();
                    lines.push(std::mem::take(&mut chunk));
                    code.push(false);
                    chunk.push(ch);
                }
            }
            line = chunk;
        }
        lines.push(line);
        code.push(false);
    }
    let max_lines = max_lines.max(1);
    let truncated = lines.len() > max_lines;
    if truncated {
        lines.truncate(max_lines);
        code.truncate(max_lines);
        let r = role(code[max_lines - 1]);
        let last = lines.last_mut().expect("max_lines >= 1");
        while !last.is_empty() && text.measure(r, last.trim_end(), size).x + BADGE_W > max_w {
            last.pop();
        }
        *last = last.trim_end().to_string();
    }
    let widest = lines.iter().zip(&code).map(|(l, c)| text.measure(role(*c), l, size).x).fold(0.0_f32, f32::max);
    let line_h = text
        .measure(FontRole::Ui, "Mg", size)
        .y
        .max(text.measure(FontRole::Mono, "Mg", size).y)
        .max(size);
    Wrapped { lines, code, widest, line_h, truncated }
}

/// Do segments p1-p2 and q1-q2 properly cross?
fn segments_cross(p1: Vec2, p2: Vec2, q1: Vec2, q2: Vec2) -> bool {
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let (d1, d2) = (cross(q1, q2, p1), cross(q1, q2, p2));
    let (d3, d4) = (cross(p1, p2, q1), cross(p1, p2, q2));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// Does the segment a-b pass through rect `r` (sampled; tails are short and rects are large)?
fn segment_hits_rect(a: Vec2, b: Vec2, r: &Rect) -> bool {
    (1..16).any(|k| {
        let t = k as f32 / 16.0;
        r.contains(Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t))
    })
}

/// Nearest spot to `want` (top-left of a `size` box) that `clear` accepts: first `want` itself kept inside `view`,
/// then rings of growing radius (8 px apart, 24 directions) out to `reach`.
fn nearest_clear(want: Vec2, size: Vec2, view: Rect, reach: f32, clear: impl Fn(&Rect) -> bool) -> Option<Vec2> {
    let keep_in = |p: Vec2| {
        Vec2::new(
            p.x.clamp(view.x, (view.right() - size.x).max(view.x)),
            p.y.clamp(view.y, (view.bottom() - size.y).max(view.y)),
        )
    };
    let home = keep_in(want);
    let fits = |p: Vec2| clear(&Rect::new(p.x, p.y, size.x, size.y));
    if fits(home) {
        return Some(home);
    }
    let mut ring = 8.0;
    while ring <= reach {
        let mut best: Option<(f32, Vec2)> = None;
        for k in 0..24 {
            let a = k as f32 * std::f32::consts::TAU / 24.0;
            let p = keep_in(Vec2::new(home.x + ring * a.cos(), home.y + ring * a.sin()));
            let d = (p.x - want.x).hypot(p.y - want.y);
            if fits(p) && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, p));
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
        ring += 8.0;
    }
    None
}

/// Gap between two rects (0 if they touch or overlap).
fn rect_gap(a: &Rect, b: &Rect) -> f32 {
    let dx = (b.x - a.right()).max(a.x - b.right()).max(0.0);
    let dy = (b.y - a.bottom()).max(a.y - b.bottom()).max(0.0);
    dx.hypot(dy)
}

/// Long tail for a balloon away from its speaker: `(exit point on the balloon edge, unit direction, end point
/// just short of the speaker)`.
fn straw_geometry(balloon: Rect, speaker: Rect) -> (Vec2, Vec2, Vec2) {
    let c = balloon.center();
    // Aim at the point of the speaker nearest the balloon's centre, pulled 4 px inside.
    let end = Vec2::new(
        c.x.clamp(speaker.x + 4.0, (speaker.right() - 4.0).max(speaker.x + 4.0)),
        c.y.clamp(speaker.y + 4.0, (speaker.bottom() - 4.0).max(speaker.y + 4.0)),
    );
    let (dx, dy) = (end.x - c.x, end.y - c.y);
    let len = dx.hypot(dy).max(1e-3);
    let dir = Vec2::new(dx / len, dy / len);
    // Leave the balloon where the ray crosses its edge.
    let tx = if dir.x.abs() > 1e-4 { balloon.w * 0.5 / dir.x.abs() } else { f32::INFINITY };
    let ty = if dir.y.abs() > 1e-4 { balloon.h * 0.5 / dir.y.abs() } else { f32::INFINITY };
    let t = tx.min(ty) - 1.0;
    (Vec2::new(c.x + dir.x * t, c.y + dir.y * t), dir, end)
}

/// A straight line of width `w` as two triangles.
fn fill_line(c: &mut dyn Canvas, a: Vec2, b: Vec2, w: f32, col: [f32; 4]) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l = dx.hypot(dy).max(1e-3);
    let n = Vec2::new(-dy / l * w * 0.5, dx / l * w * 0.5);
    let (p0, p1) = (Vec2::new(a.x + n.x, a.y + n.y), Vec2::new(a.x - n.x, a.y - n.y));
    let (p2, p3) = (Vec2::new(b.x + n.x, b.y + n.y), Vec2::new(b.x - n.x, b.y - n.y));
    fill_triangle(c, p0, p1, p2, col);
    fill_triangle(c, p1, p3, p2, col);
}

fn overlap_area(a: &Rect, b: &Rect) -> f32 {
    let w = (a.right().min(b.right()) - a.x.max(b.x)).max(0.0);
    let h = (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.0);
    w * h
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// Tail from the balloon toward the speaker: base on the balloon edge facing the speaker, tip just short of
/// the speaker's nearest edge.
fn tail_geometry(balloon: Rect, speaker: Rect) -> (Vec2, Vec2, Vec2) {
    let sc = speaker.center();
    let target = Vec2::new(sc.x.clamp(speaker.x + 6.0, speaker.right() - 6.0), sc.y.clamp(speaker.y + 6.0, speaker.bottom() - 6.0));
    // Which side of the balloon faces the speaker?
    let half = 9.0;
    if speaker.y >= balloon.bottom() {
        let x = target.x.clamp(balloon.x + 16.0, balloon.right() - 16.0);
        (Vec2::new(x - half, balloon.bottom() - 1.0), Vec2::new(x + half, balloon.bottom() - 1.0), Vec2::new(x + (target.x - x).clamp(-12.0, 12.0), balloon.bottom() + TAIL_LEN))
    } else if speaker.bottom() <= balloon.y {
        let x = target.x.clamp(balloon.x + 16.0, balloon.right() - 16.0);
        (Vec2::new(x - half, balloon.y + 1.0), Vec2::new(x + half, balloon.y + 1.0), Vec2::new(x + (target.x - x).clamp(-12.0, 12.0), balloon.y - TAIL_LEN))
    } else if speaker.x >= balloon.right() {
        let y = target.y.clamp(balloon.y + 12.0, balloon.bottom() - 12.0);
        (Vec2::new(balloon.right() - 1.0, y - half * 0.8), Vec2::new(balloon.right() - 1.0, y + half * 0.8), Vec2::new(balloon.right() + TAIL_LEN, y))
    } else {
        let y = target.y.clamp(balloon.y + 12.0, balloon.bottom() - 12.0);
        (Vec2::new(balloon.x + 1.0, y - half * 0.8), Vec2::new(balloon.x + 1.0, y + half * 0.8), Vec2::new(balloon.x - TAIL_LEN, y))
    }
}

fn fill_triangle(c: &mut dyn Canvas, a: Vec2, b: Vec2, d: Vec2, col: [f32; 4]) {
    use crate::canvas::Vertex;
    let v = |p: Vec2| Vertex { pos: [p.x, p.y], color: col };
    c.push_raw_triangles(&[v(a), v(b), v(d)], &[0, 1, 2]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::Desk;
    use crate::piece::{Event, Fold};
    use crate::var::Var;
    use crate::widgets::{DialGauge, WatchFace};

    fn overlap(a: &Rect, b: &Rect) -> bool {
        super::overlaps(a, b)
    }

    fn frames(desk: &mut Desk, vp: Vec2, n: usize) {
        for _ in 0..n {
            let _ = desk.frame(vp, 0.016, &[]);
        }
    }

    fn click(desk: &mut Desk, vp: Vec2, p: Vec2) {
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(p)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(p)]);
    }

    /// Press at `from`, move to `to` in a few steps (a frame each), release.
    fn drag(desk: &mut Desk, vp: Vec2, from: Vec2, to: Vec2) {
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(from)]);
        for k in 1..=6 {
            let t = k as f32 / 6.0;
            let p = Vec2::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            let _ = desk.frame(vp, 0.016, &[Event::PointerMove(p)]);
        }
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(to)]);
    }

    fn three(boiler_psi: f32) -> (Desk, crate::desk::PieceId, crate::desk::PieceId, crate::desk::PieceId, Var<f32>) {
        let mut desk = Desk::new();
        let a = desk.add(WatchFace::new("Chrono", 745.0));
        let b = desk.add(DialGauge::new("Fuel", Var::new(60.0)));
        let psi = Var::new(boiler_psi);
        let c = desk.add(DialGauge::new("Boiler", psi.clone()).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        (desk, a, b, c, psi)
    }

    #[test]
    fn a_piece_speaks_without_covering_itself_and_inside_the_window() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 20);
        desk.say(fuel, "Running on fumes? Not yet: 60 % left.");
        frames(&mut desk, vp, 2);
        let rects = desk.bubble_rects();
        assert_eq!(rects.len(), 1);
        let me = desk.main.placements()[fuel].rect;
        assert!(!overlap(&rects[0], &me), "bubble covers its speaker");
        let r = rects[0];
        assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= vp.x && r.bottom() <= vp.y);
    }

    #[test]
    fn a_bubble_never_covers_an_alarming_gauge() {
        let (mut desk, _, fuel, boiler, _) = three(170.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 120); // alarm settles in and widens the boiler
        desk.say(fuel, "Hey, look over there!").until_clicked();
        frames(&mut desk, vp, 2);
        let urgent = desk.main.placements()[boiler].rect;
        for r in desk.bubble_rects() {
            assert!(!overlap(&r, &urgent), "bubble {r:?} covers alarming boiler {urgent:?}");
        }
        assert_eq!(desk.bubble_rects().len(), 1, "it still found somewhere legal");
    }

    #[test]
    fn statements_time_out_or_go_away_when_clicked() {
        let (mut desk, chrono, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 10);
        let brief = desk.think(chrono, "tick... tock...").for_secs(10.0);
        let sticky = desk.say(fuel, "Click me already to continue").until_clicked();
        frames(&mut desk, vp, 2);
        desk.bubbles.set_clock(9.9);
        frames(&mut desk, vp, 1);
        assert!(brief.answer().is_none());
        desk.bubbles.set_clock(10.1);
        frames(&mut desk, vp, 1);
        assert_eq!(brief.answer(), Some(Answer::TimedOut));
        desk.bubbles.set_clock(500.0);
        frames(&mut desk, vp, 1);
        assert!(sticky.answer().is_none(), "until_clicked ignores time");
        let r = desk.bubble_rects()[0];
        click(&mut desk, vp, r.center());
        assert_eq!(sticky.answer(), Some(Answer::Clicked));
        assert!(desk.bubble_rects().is_empty());
    }

    #[test]
    fn a_speakers_bubbles_chain_and_the_oldest_statement_retires() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(1000.0, 420.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 10);
        let q = desk.say(fuel, "Refill now?").choices(&[("Yes", "yes"), ("Later", "later")]);
        let first = desk.say(fuel, "one");
        let _ = desk.say(fuel, "two");
        let _ = desk.say(fuel, "three");
        frames(&mut desk, vp, 2);
        assert_eq!(first.answer(), Some(Answer::Dismissed), "chain cap retires the oldest statement");
        assert!(q.answer().is_none(), "questions are never retired by the cap");
        let rs = desk.bubble_rects();
        assert_eq!(rs.len(), 3);
        for i in 0..rs.len() {
            for j in i + 1..rs.len() {
                assert!(!overlap(&rs[i], &rs[j]), "linked balloons overlap");
            }
        }
    }

    #[test]
    fn questions_answer_through_the_star_menu_with_no_default() {
        let (mut desk, chrono, _, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 360.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 10);
        let q = desk.say(chrono, "Install Manjaro over Windows 3.1?").choices(&[("Install", "install"), ("Keep 3.1", "keep")]);
        frames(&mut desk, vp, 2);
        let r = desk.bubble_rects()[0];
        click(&mut desk, vp, r.center());
        assert!(desk.radial.is_open(), "clicking a question opens its choices");
        assert!(q.answer().is_none(), "opening the menu answers nothing");
        // Back out by clicking empty space far from the wheel: still no answer, bubble stays.
        let away = Vec2::new(if r.center().x > vp.x * 0.5 { 6.0 } else { vp.x - 6.0 }, vp.y - 6.0);
        click(&mut desk, vp, away);
        frames(&mut desk, vp, 5);
        assert!(q.answer().is_none(), "dismissing the menu is not an answer");
        assert_eq!(desk.bubble_rects().len(), 1);
        // Now answer properly: open, then pick the second petal ("Keep 3.1").
        let r = desk.bubble_rects()[0];
        click(&mut desk, vp, r.center());
        frames(&mut desk, vp, 30);
        let keep = desk.radial.spoke_slots()[1].center;
        click(&mut desk, vp, keep);
        frames(&mut desk, vp, 1);
        assert_eq!(q.answer(), Some(Answer::Choice("keep".into())));
        assert!(desk.bubble_rects().is_empty());
    }

    #[test]
    fn a_timed_question_reports_timed_out_not_a_guess() {
        let (mut desk, chrono, _, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 360.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 5);
        let q = desk.say(chrono, "Proceed?").choices(&[("Yes", "yes")]).for_secs(5.0);
        frames(&mut desk, vp, 2);
        desk.bubbles.set_clock(6.0);
        frames(&mut desk, vp, 1);
        assert_eq!(q.answer(), Some(Answer::TimedOut));
    }

    #[test]
    fn other_threads_can_make_pieces_talk() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        let voice = desk.voice();
        let handle = std::thread::spawn(move || voice.think(fuel, "GPIO says the float switch flickered").answer());
        assert_eq!(handle.join().unwrap(), None);
        frames(&mut desk, vp, 2);
        assert_eq!(desk.bubbles.live_count(), 1);
        assert_eq!(desk.bubble_rects().len(), 1);
    }

    fn pocket_desk() -> (Desk, crate::desk::PocketId, usize) {
        use crate::desk::{Edge, Pocket};
        use crate::widgets::Label;
        let mut desk = Desk::new();
        desk.add(WatchFace::new("Chrono", 745.0));
        desk.add(DialGauge::new("Fuel", Var::new(60.0)));
        let mut pocket = Pocket::new("Tools", Edge::Right, 200.0);
        let wrench = pocket.contents.add(Label::new("Wrench"));
        let id = desk.add_pocket(pocket);
        (desk, id, wrench)
    }

    #[test]
    fn a_pocket_talks_from_its_tab() {
        let (mut desk, tools, _) = pocket_desk();
        let vp = Vec2::new(900.0, 360.0);
        frames(&mut desk, vp, 20);
        desk.think(tools, "mmhhh... I'm in here... so squished... mmmhhh");
        frames(&mut desk, vp, 2);
        let tab = desk.pocket(tools).unwrap().tab_rect;
        let rs = desk.bubble_rects();
        assert_eq!(rs.len(), 1);
        assert!(!overlap(&rs[0], &tab), "the bubble mustn't cover the tab it speaks from");
        let gap = (rs[0].center().x - tab.center().x).abs() + (rs[0].center().y - tab.center().y).abs();
        assert!(gap < 400.0, "bubble should be near the tab, got {gap}");
    }

    #[test]
    fn a_piece_in_a_closed_pocket_speaks_through_the_tab_then_from_itself_when_open() {
        use crate::desk::Speaker;
        let (mut desk, tools, wrench) = pocket_desk();
        let vp = Vec2::new(900.0, 360.0);
        frames(&mut desk, vp, 20);
        let b = desk.say(Speaker::InPocket(tools, wrench), "Let me out!").until_clicked();
        frames(&mut desk, vp, 2);
        let tab = desk.pocket(tools).unwrap().tab_rect;
        let closed = desk.bubble_rects()[0];
        assert!(!overlap(&closed, &tab));
        desk.pocket_mut(tools).unwrap().toggle();
        frames(&mut desk, vp, 60);
        let p = desk.pocket(tools).unwrap();
        assert!(p.open && p.body_rect.w > 1.0);
        let me = p.contents.placements()[wrench].rect;
        let open = desk.bubble_rects()[0];
        assert!(!overlap(&open, &me), "once visible, the piece speaks from itself without covering itself");
        assert!(open != closed, "the bubble moved from the tab to the piece");
        assert!(b.answer().is_none());
    }

    #[test]
    fn saying_the_same_thing_every_frame_is_one_bubble() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        frames(&mut desk, vp, 5);
        let first = desk.say(fuel, "Running low!");
        for _ in 0..120 {
            let again = desk.say(fuel, "Running low!");
            assert!(Arc::ptr_eq(&again.inner, &first.inner), "same live message must be the same bubble");
            let _ = desk.frame(vp, 0.016, &[]);
        }
        assert_eq!(desk.bubbles.live_count(), 1);
        assert_eq!(desk.bubble_rects().len(), 1);
        assert!(first.answer().is_none(), "never retired by its own repeats");
        // A *different* message is a new bubble.
        let other = desk.say(fuel, "Really low now!");
        assert!(!Arc::ptr_eq(&other.inner, &first.inner));
    }

    #[test]
    fn bubbles_prefer_calm_space_over_busy_detail() {
        use crate::widgets::{Label, Oscilloscope, ScopeVar};
        let mut desk = Desk::new();
        let sv = ScopeVar::new(400);
        // Full-height trace: busy from top to bottom of the plot (a ±0.9 wave left a quiet strip a bubble fits in).
        for i in 0..400 {
            sv.push(((i as f32) * 0.9).sin() * 1.0);
        }
        desk.add(Oscilloscope::new("Busy scope", sv));
        let speaker = desk.add(WatchFace::new("Chrono", 745.0));
        desk.add(Label::new("calm"));
        let vp = Vec2::new(1200.0, 300.0);
        frames(&mut desk, vp, 30);
        desk.say(speaker, "Where shall I put this?").until_clicked();
        frames(&mut desk, vp, 3);
        let me = desk.main.placements()[speaker].rect;
        let r = desk.bubble_rects()[0];
        assert!(r.x >= me.right(), "should land over the calm card on the right, got {r:?} vs speaker {me:?}");
    }

    /// Gauge | speaker | gauge. Whichever gauge the bubble settles over is made to alarm, so the only legal place left
    /// is over the other one: the bubble must get there without ever visibly jumping or covering its speaker.
    #[test]
    fn bubbles_leave_a_gauge_that_starts_alarming_without_jumping() {
        let mut desk = Desk::new();
        let left_psi = Var::new(100.0);
        let left = desk.add(DialGauge::new("Left", left_psi.clone()).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        let speaker = desk.add(WatchFace::new("Chrono", 745.0));
        let right_psi = Var::new(100.0);
        let right = desk.add(DialGauge::new("Right", right_psi.clone()).with_range(0.0, 200.0, "PSI").with_safety_high(150.0));
        let vp = Vec2::new(1100.0, 300.0);
        frames(&mut desk, vp, 30);
        desk.say(speaker, "Nice and calm over here.").until_clicked();
        frames(&mut desk, vp, 5);
        let before = desk.bubble_rects()[0];
        let on_left = overlap(&before, &desk.main.placements()[left].rect);
        let on_right = overlap(&before, &desk.main.placements()[right].rect);
        assert!(on_left || on_right, "setup: with no room above or below, it rests over one of the gauges");
        let (alarming, alarm_psi) = if on_left { (left, &left_psi) } else { (right, &right_psi) };
        alarm_psi.set(175.0);

        let me = desk.main.placements()[speaker].rect;
        let mut prev = before;
        let mut prev_alpha = 1.0_f32;
        for f in 0..90 {
            let _ = desk.frame(vp, 0.016, &[]);
            let rs = desk.bubble_rects();
            assert_eq!(rs.len(), 1, "frame {f}: the bubble is still there (possibly mid-fade)");
            let (r, alpha) = (rs[0], desk.bubbles.placed[0].alpha);
            if alpha > 0.05 {
                assert!(!overlap(&r, &me), "frame {f}: visibly covering its own speaker mid-move");
            }
            let step = (r.x - prev.x).abs() + (r.y - prev.y).abs();
            if step > 40.0 {
                assert!(prev_alpha.min(alpha) < 0.05, "frame {f}: visible jump of {step} px (alpha {prev_alpha} -> {alpha})");
            }
            prev = r;
            prev_alpha = alpha;
        }
        let hot = desk.main.placements()[alarming].rect;
        assert!(!overlap(&prev, &hot), "still covering the alarm after 1.5 s: {prev:?} vs {hot:?}");
        assert!(prev_alpha > 0.99, "fully faded back in");
        let total = (prev.x - before.x).abs() + (prev.y - before.y).abs();
        assert!(total > 50.0, "it should have moved to the other side, moved {total}");
    }

    #[test]
    fn a_settled_bubble_stays_put_when_someone_else_starts_talking() {
        let (mut desk, chrono, fuel, _, _) = three(100.0);
        let vp = Vec2::new(1000.0, 360.0);
        frames(&mut desk, vp, 20);
        desk.say(fuel, "I was here first.").until_clicked();
        frames(&mut desk, vp, 60);
        let settled = desk.bubble_rects()[0];
        let _ = fuel;
        desk.think(chrono, "Hmm.").until_clicked();
        frames(&mut desk, vp, 2);
        let mine = desk.bubbles.placed.iter().find(|b| b.lines == ["I was here first."]).expect("still shown").rect;
        assert!((mine.x - settled.x).abs() < 1.0 && (mine.y - settled.y).abs() < 1.0, "moved from {settled:?} to {mine:?}");
    }

    const LONG: &str = "An old silent pond. A frog jumps into the pond, splash! Silence again. And then the frog \
        climbs out, dries off, and files a detailed incident report in triplicate, with a cover sheet, a summary, \
        three appendices, and a strongly worded note about the splash.";

    #[test]
    fn long_messages_stop_at_four_lines_with_a_yellow_badge() {
        let (mut desk, chrono, _, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 400.0);
        frames(&mut desk, vp, 5);
        let b = desk.say(chrono, LONG).until_clicked();
        frames(&mut desk, vp, 2);
        assert!(b.is_truncated());
        let bal = &desk.bubbles.placed[0];
        assert_eq!(bal.lines.len(), MAX_LINES, "{:?}", bal.lines);
        assert!(bal.badge.is_some(), "hidden text is marked by the badge");
        assert!(!bal.lines.last().unwrap().ends_with("..."), "the badge replaces typed dots");
        assert!(b.was_seen() && b.is_visible());
    }

    #[test]
    fn clicking_the_badge_reveals_everything_grows_smoothly_and_pauses_the_clock() {
        let (mut desk, chrono, _, _, _) = three(100.0);
        let vp = Vec2::new(1000.0, 500.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 5);
        let b = desk.say(chrono, LONG).for_secs(5.0);
        frames(&mut desk, vp, 2);
        let small = desk.bubbles.placed[0].full;
        let badge = desk.bubbles.placed[0].badge.unwrap();
        click(&mut desk, vp, badge);
        assert!(b.is_expanded() && b.answer().is_none(), "the badge expands; it doesn't dismiss");
        let _ = desk.frame(vp, 0.016, &[]);
        let bal = &desk.bubbles.placed[0];
        assert!(bal.full.w * bal.full.h > small.w * small.h, "the target grew (wider and/or taller)");
        assert!(bal.rect.w * bal.rect.h < bal.full.w * bal.full.h - 1.0, "and the outline grows toward it rather than popping");
        frames(&mut desk, vp, 60);
        let bal = &desk.bubbles.placed[0];
        assert!(!b.is_truncated() && bal.badge.is_none(), "the whole message shows: {:?}", bal.lines);
        assert!(bal.lines.last().unwrap().ends_with("splash."), "right to the end: {:?}", bal.lines);
        assert!((bal.rect.w - bal.full.w).abs() < 1.0 && (bal.rect.h - bal.full.h).abs() < 1.0, "finished growing");
        desk.bubbles.set_clock(100.0);
        frames(&mut desk, vp, 1);
        assert!(b.answer().is_none(), "someone is reading: an expanded bubble doesn't time out");
        let body = desk.bubbles.placed[0].rect.center();
        click(&mut desk, vp, body);
        assert_eq!(b.answer(), Some(Answer::Clicked), "the body still dismisses");
    }

    #[test]
    fn expanding_in_a_tight_window_never_makes_the_bubble_vanish() {
        use crate::widgets::Label;
        let mut desk = Desk::new();
        desk.add(DialGauge::new("Fuel", Var::new(60.0)));
        let chrono = desk.add(WatchFace::new("Chrono", 745.0));
        desk.add(Label::new("calm"));
        let vp = Vec2::new(1000.0, 420.0);
        frames(&mut desk, vp, 20);
        let b = desk.say(chrono, LONG).until_clicked();
        frames(&mut desk, vp, 3);
        let badge = desk.bubbles.placed[0].badge.expect("long text gets a badge");
        click(&mut desk, vp, badge);
        for f in 0..60 {
            let _ = desk.frame(vp, 0.016, &[]);
            assert!(b.is_visible(), "frame {f}: asking to read more must never hide the message");
        }
        let bal = &desk.bubbles.placed[0];
        assert!(
            bal.lines.last().unwrap().ends_with("splash.") || bal.badge.is_some(),
            "either the whole message shows, or what fits shows with the badge still there"
        );
    }

    #[test]
    fn crossing_tails_are_detected() {
        let v = |x: f32, y: f32| Vec2::new(x, y);
        assert!(super::segments_cross(v(0.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(10.0, 0.0)));
        assert!(!super::segments_cross(v(0.0, 0.0), v(10.0, 0.0), v(0.0, 5.0), v(10.0, 5.0)));
        assert!(super::segment_hits_rect(v(0.0, 5.0), v(20.0, 5.0), &Rect::new(8.0, 0.0, 4.0, 10.0)));
        assert!(!super::segment_hits_rect(v(0.0, 50.0), v(20.0, 50.0), &Rect::new(8.0, 0.0, 4.0, 10.0)));
    }

    #[test]
    fn status_text_updates_in_place() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        frames(&mut desk, vp, 5);
        let b = desk.say(fuel, "Heating... 45 %").until_clicked();
        frames(&mut desk, vp, 2);
        b.set_text("Heating... 60 %");
        frames(&mut desk, vp, 1);
        assert_eq!(desk.bubbles.placed[0].lines, vec!["Heating... 60 %".to_string()]);
        assert_eq!(desk.bubbles.live_count(), 1);
    }

    #[test]
    fn speaking_from_another_thread_wakes_a_sleeping_desk_once_per_frame() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        frames(&mut desk, vp, 2);
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        desk.waker().set_hook(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        let voice = desk.voice();
        std::thread::spawn(move || {
            for i in 0..50 {
                voice.think(fuel, format!("reading {i}"));
            }
        })
        .join()
        .unwrap();
        assert_eq!(wakes.load(Ordering::SeqCst), 1, "50 messages, one wake until the desk draws");
        frames(&mut desk, vp, 1);
        let chart = crate::widgets::ChartVar::live(60.0).with_waker(desk.waker());
        chart.push(0.5);
        assert_eq!(wakes.load(Ordering::SeqCst), 2, "chart data wakes the desk too");
    }

    #[test]
    fn with_no_legal_room_a_bubble_waits_unshown_and_unexpired() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(150.0, 40.0); // a sliver: nowhere to put a balloon
        desk.bubbles.set_clock(0.0);
        let b = desk.say(fuel, "I have a lot to say about this window size").for_secs(2.0);
        frames(&mut desk, vp, 5);
        desk.bubbles.set_clock(60.0);
        frames(&mut desk, vp, 5);
        assert!(desk.bubble_rects().is_empty());
        assert!(b.answer().is_none(), "a bubble nobody could see hasn't timed out");
        let _ = Fold::Pip;
    }
    #[test]
    fn statements_go_away_on_release_not_on_press() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 4);
        let b = desk.say(fuel, "Read me, then let go").until_clicked();
        frames(&mut desk, vp, 2);
        let c = desk.bubble_rects()[0].center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(c)]);
        frames(&mut desk, vp, 3);
        assert!(b.answer().is_none(), "a press alone decides nothing");
        // A wobble under the drag threshold is still a click.
        let _ = desk.frame(vp, 0.016, &[Event::PointerMove(Vec2::new(c.x + 3.0, c.y + 2.0))]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(Vec2::new(c.x + 3.0, c.y + 2.0))]);
        assert_eq!(b.answer(), Some(Answer::Clicked));
    }

    #[test]
    fn dragging_moves_a_bubble_which_stays_where_dropped_with_a_straw_tail() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 4);
        let b = desk.say(fuel, "Move me somewhere else").until_clicked();
        frames(&mut desk, vp, 30);
        let before = desk.bubble_rects()[0];
        let fuel_rect = desk.main.placements()[fuel].rect;
        // Carry it well away from Fuel, toward the far side of the window.
        let to = Vec2::new(if before.center().x < vp.x * 0.5 { vp.x - 120.0 } else { 120.0 }, vp.y - 60.0);
        drag(&mut desk, vp, before.center(), to);
        assert!(b.answer().is_none(), "a drag is not a click");
        frames(&mut desk, vp, 120);
        let after = desk.bubble_rects()[0];
        assert!((after.center().x - to.x).abs() < 2.0 && (after.center().y - to.y).abs() < 2.0, "{after:?} vs {to:?}");
        // Someone else talking doesn't shove it.
        desk.say(fuel, "and another thing").until_clicked();
        frames(&mut desk, vp, 120);
        let still = desk.bubble_rects()[0];
        assert!((still.center().x - after.center().x).abs() < 2.0 && (still.y - after.y).abs() < 60.0);
        assert!(super::rect_gap(&after, &fuel_rect) > TAIL_LEN);
        assert!(desk.bubbles.placed.iter().any(|p| p.straw), "far from its speaker it trails a straw");
    }

    #[test]
    fn an_alarm_nudges_a_pinned_bubble_aside_and_the_pin_is_remembered() {
        let (mut desk, _, fuel, boiler, psi) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 4);
        desk.say(fuel, "I'll sit on the boiler").until_clicked();
        frames(&mut desk, vp, 30);
        let from = desk.bubble_rects()[0].center();
        let onto = desk.main.placements()[boiler].rect.center();
        drag(&mut desk, vp, from, onto);
        frames(&mut desk, vp, 30);
        let pinned = desk.bubble_rects()[0];
        assert!(overlap(&pinned, &desk.main.placements()[boiler].rect), "the user may cover a calm gauge");
        let pin = desk.bubbles.floats[0].pin;
        psi.set(170.0);
        frames(&mut desk, vp, 150);
        let urgent = desk.main.placements()[boiler].rect;
        let r = desk.bubble_rects();
        assert_eq!(r.len(), 1, "nudged, not hidden");
        assert!(!overlap(&r[0], &urgent), "{:?} still covers the alarm {urgent:?}", r[0]);
        assert_eq!(desk.bubbles.floats[0].pin, pin, "the user's spot is remembered for later");
    }

    #[test]
    fn a_pinned_bubble_returns_after_a_resize_pushes_it_inward() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let wide = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, wide, 4);
        desk.say(fuel, "Park me by the edge").until_clicked();
        frames(&mut desk, wide, 30);
        let from = desk.bubble_rects()[0].center();
        let edge = Vec2::new(wide.x - 90.0, 40.0);
        drag(&mut desk, wide, from, edge);
        frames(&mut desk, wide, 30);
        let parked = desk.bubble_rects()[0];
        let narrow = Vec2::new(600.0, 320.0);
        frames(&mut desk, narrow, 120);
        let squeezed = desk.bubble_rects()[0];
        assert!(squeezed.right() <= narrow.x - 4.0 + 0.5, "kept in the window: {squeezed:?}");
        frames(&mut desk, wide, 120);
        let back = desk.bubble_rects()[0];
        assert!((back.x - parked.x).abs() < 2.0 && (back.y - parked.y).abs() < 2.0, "{back:?} vs {parked:?}");
    }

    #[test]
    fn a_held_statement_does_not_expire_and_its_clock_restarts_on_drop() {
        let (mut desk, _, fuel, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 4);
        let b = desk.say(fuel, "Quick, catch me").for_secs(2.0);
        frames(&mut desk, vp, 10);
        let c = desk.bubble_rects()[0].center();
        let _ = desk.frame(vp, 0.016, &[Event::PointerDown(c)]);
        let _ = desk.frame(vp, 0.016, &[Event::PointerMove(Vec2::new(c.x + 30.0, c.y))]);
        desk.bubbles.set_clock(10.0);
        frames(&mut desk, vp, 3);
        assert!(b.answer().is_none(), "not while it's in someone's hand");
        let _ = desk.frame(vp, 0.016, &[Event::PointerUp(Vec2::new(c.x + 30.0, c.y))]);
        desk.bubbles.set_clock(11.9);
        frames(&mut desk, vp, 1);
        assert!(b.answer().is_none(), "fresh two seconds from the drop");
        desk.bubbles.set_clock(12.1);
        frames(&mut desk, vp, 1);
        assert_eq!(b.answer(), Some(Answer::TimedOut));
    }

    #[test]
    fn a_question_opens_its_menu_on_release_and_can_be_dragged_instead() {
        let (mut desk, chrono, _, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 4);
        let q = desk.say(chrono, "Tea or coffee?").choices(&[("Tea", "tea"), ("Coffee", "coffee")]);
        frames(&mut desk, vp, 30);
        let c = desk.bubble_rects()[0].center();
        drag(&mut desk, vp, c, Vec2::new(c.x + 80.0, c.y + 30.0));
        assert!(!desk.radial.is_open(), "dragging a question doesn't ask it");
        let c = desk.bubble_rects()[0].center();
        click(&mut desk, vp, c);
        assert!(desk.radial.is_open(), "a click does");
        assert!(q.answer().is_none());
    }

    #[test]
    fn ask_is_say_with_choices() {
        let (mut desk, chrono, _, _, _) = three(100.0);
        let vp = Vec2::new(900.0, 320.0);
        desk.bubbles.set_clock(0.0);
        frames(&mut desk, vp, 4);
        let q = desk.ask(chrono, "Lunch time is in 3 minutes. Need a nudge?", &[("Yes", "yes"), ("No", "no")]);
        desk.bubbles.set_clock(1000.0);
        frames(&mut desk, vp, 4);
        assert!(q.answer().is_none(), "a question waits; it doesn't time out on its own");
        let c = desk.bubble_rects()[0].center();
        click(&mut desk, vp, c);
        assert!(desk.radial.is_open());
    }

    #[test]
    fn the_app_can_retire_a_popup_once_its_request_is_met() {
        let mut desk = Desk::new();
        desk.add(WatchFace::new("Chrono", 0.0));
        let vp = Vec2::new(600.0, 300.0);
        let note = desk.popup(crate::widgets::Popup::text("Carla: reduce the drive speed?"));
        frames(&mut desk, vp, 3);
        assert_eq!(desk.popups.len(), 1);
        note.dismiss();
        frames(&mut desk, vp, 1);
        assert!(desk.popups.is_empty());
        // And the app can see when the user closed one.
        let fred = desk.popup(crate::widgets::Popup::text("Fred: gauge six?"));
        frames(&mut desk, vp, 3);
        let _ = desk.frame(vp, 0.016, &[Event::Key(crate::piece::Key::Escape)]);
        assert!(fred.is_dismissed());
    }

    #[test]
    fn code_lines_use_mono_keep_spaces_and_break_at_punctuation() {
        let mut text = TextEngine::new();
        let w = wrap_lines(&mut text, 12.0, "Prose here.\n`    &[(\"Yes\", \"y\")]`", 400.0, 4);
        assert_eq!(w.code, vec![false, true]);
        assert_eq!(w.lines[1], "    &[(\"Yes\", \"y\")]", "indent kept, backticks gone");
        let narrow = wrap_lines(&mut text, 12.0, "`let reset = desk.add_button(Button::action(\"Reset\"));`", 260.0, 8);
        assert!(narrow.lines.len() >= 2 && narrow.code.iter().all(|c| *c));
        let first = &narrow.lines[0];
        assert!(first.ends_with([' ', ',', '(', '.', ';']), "broke at punctuation: {:?}", narrow.lines);
        assert_eq!(narrow.lines.concat(), "let reset = desk.add_button(Button::action(\"Reset\"));", "nothing lost");
    }

    #[test]
    fn two_characters_on_one_card_each_get_their_own_tail() {
        use crate::desk::Spot;
        let mut desk = Desk::new();
        let card = desk.add(WatchFace::new("Stage", 0.0));
        let (left, right) = (Spot::new(0.05, 0.5, 0.3, 0.45), Spot::new(0.65, 0.5, 0.3, 0.45));
        let vp = Vec2::new(700.0, 420.0);
        frames(&mut desk, vp, 3);
        desk.say((card, left), "Hi! I'm Tri.").until_clicked();
        desk.think((card, right), "...and I'm Angle.").until_clicked();
        frames(&mut desk, vp, 60);
        let stage = desk.main.placements()[card].rect;
        let (l, r) = (left.within(stage), right.within(stage));
        let placed = &desk.bubbles.placed;
        assert_eq!(placed.len(), 2);
        for b in placed {
            let own = b.tail_to.expect("each chain's first balloon has a tail");
            assert!(own == l || own == r, "tail aims at a spot, not the whole card: {own:?}");
            assert!(!overlap(&b.rect, &l) && !overlap(&b.rect, &r), "covers a character: {:?}", b.rect);
        }
        assert_ne!(placed[0].tail_to, placed[1].tail_to);
    }

}











