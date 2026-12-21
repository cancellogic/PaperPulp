//! The desk as a screen reader sees it: a tree of described places, in plain Rust (no accessibility library here;
//! the desktop host translates it for AccessKit, a web host could for ARIA).
//!
//! Function roadmap
//! ----------------
//! The tree is built from the same place list the Tab key walks (`Desk::focusables`), so the screen reader, the
//! keyboard and the focus ring can never disagree about what's there. Each place gets a stable id hashed from its
//! address ("main 0/2", "pocket 1 tab", "bubble 17"), so ids survive relayouts and resizes. Places inside nested
//! columns hang under a group node for each column; places in a pocket hang under a group for the pocket, beside
//! its tab; bubbles hang off the root. Folded pieces stay in the tree with their full description: to a listener,
//! folding is invisible. Actions come back by id and are turned into the same key presses a keyboard user would
//! make (Space to press, + / - to step), so every piece's own key handling is reused, star menus included.

use crate::describe::{Description, Role};
use crate::geom::Rect;

/// Reserved id: the window (the host's root node).
pub const ROOT_ID: u64 = 1;
/// Reserved id: the announcement line (a live region the host keeps for bubbles and alarms).
pub const LIVE_ID: u64 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    pub id: u64,
    pub parent: u64,
    pub rect: Rect,
    pub desc: Description,
    /// A place the keyboard can reach (groups aren't).
    pub focusable: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessTree {
    /// Parents always come before their children.
    pub nodes: Vec<AccessNode>,
    pub focus: Option<u64>,
}

impl AccessTree {
    /// The children of `id`, in order.
    pub fn children_of(&self, id: u64) -> Vec<u64> {
        self.nodes.iter().filter(|n| n.parent == id).map(|n| n.id).collect()
    }
}

/// What a screen reader (or a test) asks a place to do.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AccessAction {
    Focus,
    Click,
    Increment,
    Decrement,
    /// Next / previous page (a book, a notebook, the teleprinter's paper).
    NextPage,
    PreviousPage,
}

// roadmap: FNV-1a over the address text, then kept clear of the reserved ids.
pub(crate) fn id_for(address: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in address.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h | 0x100
}

pub(crate) fn path_text(path: &[usize]) -> String {
    path.iter().map(|i| i.to_string()).collect::<Vec<_>>().join("/")
}

pub(crate) fn group(id: u64, parent: u64, rect: Rect, name: String) -> AccessNode {
    AccessNode { id, parent, rect, desc: Description::new(Role::Group, name), focusable: false }
}
