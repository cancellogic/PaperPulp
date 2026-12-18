//! Human-friendly, comment-preserving plain-text parameter persistence.
//! Generalized from `tinsel::pulp::seeds` + `tinsel::pulp::mod`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::var::{TextVar, Var};

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Scale {
    /// Continuous or stepped ratio clamped to `lo..=hi`. `steps == 0` means continuous.
    Ratio { lo: f32, hi: f32, steps: u16 },
    /// Discrete choice in `0..count`.
    Pick { count: usize },
    /// Boolean toggle.
    Bool,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Val {
    Ratio(f32),
    Pick(usize),
    Bool(bool),
}

impl Val {
    pub fn as_ratio(self) -> Option<f32> {
        match self {
            Val::Ratio(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_pick(self) -> Option<usize> {
        match self {
            Val::Pick(i) => Some(i),
            _ => None,
        }
    }

    pub fn as_bool(self) -> Option<bool> {
        match self {
            Val::Bool(b) => Some(b),
            _ => None,
        }
    }
}

/// Declarative descriptor for one persistent app knob/parameter.
#[derive(Copy, Clone, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub scale: Scale,
    pub default: Val,
    pub comment: &'static str,
}

/// Clamp and snap `v` into `scale`. Returns `None` if variant doesn't match or is NaN.
pub fn clamp_val(scale: Scale, v: Val) -> Option<Val> {
    match (scale, v) {
        (Scale::Ratio { lo, hi, steps }, Val::Ratio(x)) if x.is_finite() => {
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            let clamped = x.clamp(lo, hi);
            let snapped = if steps >= 2 && (hi - lo) > 1e-6 {
                let t = ((clamped - lo) / (hi - lo) * (steps - 1) as f32).round()
                    / (steps - 1) as f32;
                lo + t * (hi - lo)
            } else {
                clamped
            };
            Some(Val::Ratio(snapped))
        }
        (Scale::Pick { count }, Val::Pick(i)) if count > 0 => Some(Val::Pick(i.min(count - 1))),
        (Scale::Bool, Val::Bool(b)) => Some(Val::Bool(b)),
        _ => None,
    }
}

/// Clamped, schema-backed parameter bag with dirty tracking.
#[derive(Clone, Debug)]
pub struct Store {
    specs: Vec<ParamSpec>,
    values: Vec<Val>,
    dirty: bool,
}

impl Store {
    pub fn new(specs: &[ParamSpec]) -> Self {
        let values = specs
            .iter()
            .map(|s| clamp_val(s.scale, s.default).unwrap_or(s.default))
            .collect();
        Self { specs: specs.to_vec(), values, dirty: false }
    }

    pub fn specs(&self) -> &[ParamSpec] {
        &self.specs
    }

    pub fn get(&self, idx: usize) -> Val {
        self.values[idx]
    }

    pub fn get_by_name(&self, name: &str) -> Option<Val> {
        let idx = self.specs.iter().position(|s| s.name == name)?;
        Some(self.values[idx])
    }

    pub fn set(&mut self, idx: usize, v: Val) -> bool {
        let Some(clamped) = clamp_val(self.specs[idx].scale, v) else {
            return false;
        };
        if self.values[idx] != clamped {
            self.values[idx] = clamped;
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn reset_all(&mut self) {
        for (i, s) in self.specs.iter().enumerate() {
            let d = clamp_val(s.scale, s.default).unwrap_or(s.default);
            if self.values[i] != d {
                self.values[i] = d;
                self.dirty = true;
            }
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }
}

fn format_val(v: Val) -> String {
    match v {
        Val::Ratio(x) => format!("{x:.4}"),
        Val::Pick(i) => i.to_string(),
        Val::Bool(b) => if b { "true" } else { "false" }.to_string(),
    }
}

fn parse_val(scale: Scale, raw: &str) -> Option<Val> {
    let s = raw.trim();
    match scale {
        Scale::Ratio { .. } => s.parse::<f32>().ok().and_then(|x| clamp_val(scale, Val::Ratio(x))),
        Scale::Pick { .. } => s.parse::<usize>().ok().and_then(|i| clamp_val(scale, Val::Pick(i))),
        Scale::Bool => match s.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(Val::Bool(true)),
            "false" | "0" | "no" | "off" => Some(Val::Bool(false)),
            _ => None,
        },
    }
}

/// Parse plain-text `key = value` settings. Tolerates UTF-8 BOM, comments (`#`),
/// duplicate keys (last valid wins), unknown keys, and junk/out-of-range values.
pub fn parse(specs: &[ParamSpec], text: &str) -> Store {
    let mut store = Store::new(specs);
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = body.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if let Some(idx) = specs.iter().position(|s| s.name == key) {
            if let Some(parsed) = parse_val(specs[idx].scale, v) {
                store.values[idx] = parsed;
            }
        }
    }
    store.mark_clean();
    store
}

/// Render `store` to plain text, preserving any existing file's comments, ordering,
/// trailing inline comments, and unknown keys.
pub fn render(old: Option<&str>, store: &Store) -> String {
    let mut by_name: HashMap<&str, Val> = HashMap::new();
    for (i, spec) in store.specs.iter().enumerate() {
        by_name.insert(spec.name, store.values[i]);
    }

    let mut written: HashMap<&str, bool> = HashMap::new();
    let mut out = String::new();

    if let Some(prev) = old {
        let prev = prev.strip_prefix('\u{feff}').unwrap_or(prev);
        for line in prev.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                out.push_str(line);
                out.push('\n');
                continue;
            }
            let (code, comment) = match line.find('#') {
                Some(pos) => (&line[..pos], Some(&line[pos..])),
                None => (line, None),
            };
            if let Some((k, _)) = code.split_once('=') {
                let key = k.trim();
                if let Some(&val) = by_name.get(key) {
                    if !written.contains_key(key) {
                        out.push_str(key);
                        out.push_str(" = ");
                        out.push_str(&format_val(val));
                        if let Some(c) = comment {
                            out.push_str("  ");
                            out.push_str(c.trim_end());
                        }
                        out.push('\n');
                        written.insert(key, true);
                    }
                    continue;
                }
            }
            // Unknown key or unparseable line: preserve untouched.
            out.push_str(line);
            out.push('\n');
        }
    } else {
        out.push_str("# PaperPulp settings\n");
    }

    for (i, spec) in store.specs.iter().enumerate() {
        if !written.contains_key(spec.name) {
            out.push_str(spec.name);
            out.push_str(" = ");
            out.push_str(&format_val(store.values[i]));
            if !spec.comment.is_empty() {
                out.push_str("  # ");
                out.push_str(spec.comment);
            }
            out.push('\n');
        }
    }
    out
}

/// Cross-platform per-user config directory (`~/.config/<app>`, `~/Library/Application Support/<app>`, `%APPDATA%\<app>`).
///
/// Sanitizes `app_name` into a single safe directory component so traversal sequences cannot escape the user config root.
pub fn app_data_dir(app_name: &str) -> Option<PathBuf> {
    let slug = crate::prefs::sanitize_app_slug(app_name)?;
    #[cfg(target_os = "windows")]
    {
        let p = PathBuf::from(std::env::var_os("APPDATA")?);
        p.is_absolute().then(|| p.join(slug))
    }
    #[cfg(target_os = "macos")]
    {
        let h = PathBuf::from(std::env::var_os("HOME")?);
        h.is_absolute().then(|| h.join("Library/Application Support").join(slug))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(xdg);
            if p.is_absolute() {
                return Some(p.join(slug));
            }
        }
        let h = PathBuf::from(std::env::var_os("HOME")?);
        h.is_absolute().then(|| h.join(".config").join(slug))
    }
}

/// Atomic save: writes an exclusive owner-only sibling temp file (refusing symlinks) then renames into place.
pub fn save_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    crate::prefs::write_private_atomic(path, contents.as_bytes())
}

/// Convenience bridge connecting live `Var<T>` and `TextVar` handles straight to plain-text `seeds` files.
#[derive(Default)]
pub struct VarSeeds {
    entries: Vec<BoundEntry>,
}

enum BoundEntry {
    F32(&'static str, Var<f32>, f32, f32),
    Usize(&'static str, Var<usize>, usize),
    Rgb(&'static str, Var<[f32; 3]>),
    Text(&'static str, TextVar),
}

impl VarSeeds {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bind_f32(&mut self, name: &'static str, var: Var<f32>, lo: f32, hi: f32) {
        self.entries.push(BoundEntry::F32(name, var, lo, hi));
    }

    pub fn bind_usize(&mut self, name: &'static str, var: Var<usize>, max_count: usize) {
        self.entries.push(BoundEntry::Usize(name, var, max_count.max(1)));
    }

    pub fn bind_rgb(&mut self, name: &'static str, var: Var<[f32; 3]>) {
        self.entries.push(BoundEntry::Rgb(name, var));
    }

    pub fn bind_text(&mut self, name: &'static str, var: TextVar) {
        self.entries.push(BoundEntry::Text(name, var));
    }

    /// Apply plain-text `key = value` lines directly into all bound live handles.
    pub fn apply(&self, text: &str) {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let body = trimmed.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = body.split_once('=') else { continue };
            let (key, val) = (k.trim(), v.trim());
            for e in &self.entries {
                match e {
                    BoundEntry::F32(name, var, lo, hi) if *name == key => {
                        if let Ok(x) = val.parse::<f32>() {
                            if x.is_finite() {
                                var.set(x.clamp(*lo, *hi));
                            }
                        }
                    }
                    BoundEntry::Usize(name, var, count) if *name == key => {
                        if let Ok(i) = val.parse::<usize>() {
                            var.set(i.min(*count - 1));
                        }
                    }
                    BoundEntry::Rgb(name, var) if *name == key => {
                        let nums: Vec<f32> = val
                            .split(',')
                            .filter_map(|p| p.trim().parse::<f32>().ok())
                            .filter(|x| x.is_finite())
                            .collect();
                        if nums.len() == 3 {
                            var.set([nums[0].clamp(0.0, 1.0), nums[1].clamp(0.0, 1.0), nums[2].clamp(0.0, 1.0)]);
                        }
                    }
                    BoundEntry::Text(name, var) if *name == key => {
                        var.set(val.to_string());
                    }
                    _ => {}
                }
            }
        }
    }

    /// Snapshot all bound live handles into plain-text `key = value` lines.
    pub fn snapshot(&self) -> String {
        let mut out = String::from("# PaperPulp settings\n");
        for e in &self.entries {
            match e {
                BoundEntry::F32(name, var, _, _) => out.push_str(&format!("{name} = {:.4}\n", var.get())),
                BoundEntry::Usize(name, var, _) => out.push_str(&format!("{name} = {}\n", var.get())),
                BoundEntry::Rgb(name, var) => {
                    let [r, g, b] = var.get();
                    out.push_str(&format!("{name} = {r:.4}, {g:.4}, {b:.4}\n"));
                }
                BoundEntry::Text(name, var) => {
                    let clean = var.get().replace(['\n', '\r'], " ");
                    out.push_str(&format!("{name} = {clean}\n"));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECS: &[ParamSpec] = &[
        ParamSpec {
            name: "speed",
            scale: Scale::Ratio { lo: 0.0, hi: 1.0, steps: 9 },
            default: Val::Ratio(0.5),
            comment: "tempo",
        },
        ParamSpec {
            name: "mode",
            scale: Scale::Pick { count: 4 },
            default: Val::Pick(1),
            comment: "preset",
        },
        ParamSpec {
            name: "glow",
            scale: Scale::Bool,
            default: Val::Bool(true),
            comment: "warm rim",
        },
    ];

    #[test]
    fn preserves_comments_unknown_keys_and_clamps_hostile_input() {
        let hostile = "\u{feff}# User's own note\n\
                       unknown_future_key = keep_me\n\
                       speed = 999.0  # way too high\n\
                       mode = 99\n\
                       glow = nope\n\
                       corrupt line without equals\n";
        let store = parse(SPECS, hostile);
        assert_eq!(store.get(0), Val::Ratio(1.0)); // clamped to hi
        assert_eq!(store.get(1), Val::Pick(3));    // clamped to count - 1
        assert_eq!(store.get(2), Val::Bool(true)); // kept default on junk

        let saved = render(Some(hostile), &store);
        assert!(saved.contains("# User's own note"));
        assert!(saved.contains("unknown_future_key = keep_me"));
        assert!(saved.contains("# way too high"));
        assert!(saved.contains("speed = 1.0000"));
        assert!(saved.contains("mode = 3"));

        let back = parse(SPECS, &saved);
        for i in 0..SPECS.len() {
            assert_eq!(store.get(i), back.get(i));
        }
    }

    #[test]
    fn app_data_dir_sanitizes_traversal_and_save_atomic_is_private() {
        let dir = app_data_dir("../../etc/passwd").expect("config dir");
        assert!(
            !dir.to_string_lossy().contains(".."),
            "app_data_dir must never contain parent traversal: {:?}",
            dir
        );
        assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("etcpasswd"));

        let tmp_dir = std::env::temp_dir().join(format!("paperpulp-seeds-sec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let cfg = tmp_dir.join("settings.seeds");
        save_atomic(&cfg, "gain = 0.5\n").unwrap();
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "gain = 0.5\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "settings file must be owner-only 0600");
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
