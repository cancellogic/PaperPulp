//! User-isolated, app-specific preference storage (used for cross-run book bookmarks).
//!
//! Security & privacy model:
//! - Never writes to `/tmp`, the current working directory, or shared system folders.
//! - Uses the OS user-private config root (`$XDG_CONFIG_HOME` / `$HOME/.config` on Linux/BSD,
//!   `$HOME/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows). If none exists,
//!   degrades safely to in-memory-only.
//! - Isolates each application under `<config_root>/paperpulp/<sanitized_app_slug>/bookmarks.tsv`.
//! - Enforces owner-only permissions on Unix (`0o700` directories, `0o600` file) with atomic
//!   temp-file write + rename so other users on the same computer cannot read or tamper with it.
//! - Stores only 64-bit FNV-1a hex hashes of book identifiers mapped to page numbers, so book
//!   titles are never written to disk in plaintext.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Upper bound on a bookmark file read into memory (64 KiB).
const MAX_BOOKMARK_BYTES: u64 = 64 * 1024;
/// Upper bound on distinct book entries tracked in a single app's bookmark store.
const MAX_BOOKMARK_ENTRIES: usize = 1024;
static TMP_NONCE: AtomicU64 = AtomicU64::new(1);

/// Cheap-to-clone, thread-safe bookmark store for `Book` and `Shelf`.
///
/// Use [`BookmarkStore::in_memory`] for session-only bookmarks, or
/// [`BookmarkStore::user_app`] / [`BookmarkStore::for_current_app`] for user-isolated,
/// app-specific persistence across runs.
#[derive(Clone, Default)]
pub struct BookmarkStore {
    inner: Arc<Mutex<StoreInner>>,
}

#[derive(Default)]
struct StoreInner {
    path: Option<PathBuf>,
    entries: HashMap<String, usize>,
}

impl std::fmt::Debug for BookmarkStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.inner.lock().map(|s| s.entries.len()).unwrap_or(0);
        write!(f, "BookmarkStore({count} bookmarks)")
    }
}

impl BookmarkStore {
    /// Session-only bookmark store (never touches the filesystem).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// User-isolated, app-specific bookmark store in the current OS user's private config folder.
    ///
    /// Falls back safely to in-memory-only if the environment has no private user config path
    /// or `app_id` cannot be sanitized.
    pub fn user_app(app_id: &str) -> Self {
        let Some(slug) = sanitize_app_slug(app_id) else {
            return Self::in_memory();
        };
        let Some(root) = private_config_root() else {
            return Self::in_memory();
        };
        Self::at_path(root.join("paperpulp").join(slug).join("bookmarks.tsv"))
    }

    /// User-isolated bookmark store keyed to the current executable's filename stem.
    pub fn for_current_app() -> Self {
        let stem = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_default();
        if stem.is_empty() {
            Self::in_memory()
        } else {
            Self::user_app(&stem)
        }
    }

    /// Bookmark store backed by an explicit file path (enforcing owner-only `0o600`/`0o700`
    /// permissions on Unix and atomic renames). Useful for tests or custom per-user folders.
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = load_entries(&path).unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(StoreInner { path: Some(path), entries })),
        }
    }

    /// Backing file path, if persistent.
    pub fn path(&self) -> Option<PathBuf> {
        self.inner.lock().ok().and_then(|s| s.path.clone())
    }

    /// Last saved page index for `book_id`, if any.
    pub fn get(&self, book_id: &str) -> Option<usize> {
        let key = hash_book_id(book_id);
        self.inner.lock().ok().and_then(|s| s.entries.get(&key).copied())
    }

    /// Record `page` as the bookmark for `book_id` and flush atomically if persistent.
    pub fn set(&self, book_id: &str, page: usize) {
        let key = hash_book_id(book_id);
        let snapshot = {
            let Ok(mut s) = self.inner.lock() else { return };
            if s.entries.get(&key).copied() == Some(page) {
                return;
            }
            if !s.entries.contains_key(&key) && s.entries.len() >= MAX_BOOKMARK_ENTRIES {
                if let Some(evict) = s.entries.keys().next().cloned() {
                    s.entries.remove(&evict);
                }
            }
            s.entries.insert(key, page);
            s.path.clone().map(|p| (p, s.entries.clone()))
        };
        if let Some((path, entries)) = snapshot {
            let _ = save_entries_atomic(&path, &entries);
        }
    }

    /// Remove any saved bookmark for `book_id`.
    pub fn remove(&self, book_id: &str) {
        let key = hash_book_id(book_id);
        let snapshot = {
            let Ok(mut s) = self.inner.lock() else { return };
            if s.entries.remove(&key).is_none() {
                return;
            }
            s.path.clone().map(|p| (p, s.entries.clone()))
        };
        if let Some((path, entries)) = snapshot {
            let _ = save_entries_atomic(&path, &entries);
        }
    }
}

/// Deterministic 64-bit FNV-1a hex digest so book titles are never written to disk in plaintext.
fn hash_book_id(book_id: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in book_id.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Sanitize an application identifier into a safe single directory component (`[a-z0-9_-]`, <= 48 chars).
pub fn sanitize_app_slug(raw: &str) -> Option<String> {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_' | ' ' | '.') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() { None } else { Some(trimmed) }
}

/// OS-specific private config root belonging exclusively to the current user.
pub(crate) fn private_config_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        let p = PathBuf::from(home);
        if p.is_absolute() {
            Some(p.join("Library").join("Application Support"))
        } else {
            None
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg);
            if p.is_absolute() {
                return Some(p);
            }
        }
        let home = std::env::var_os("HOME")?;
        let p = PathBuf::from(home);
        if p.is_absolute() {
            Some(p.join(".config"))
        } else {
            None
        }
    }
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA")?;
        let p = PathBuf::from(local);
        if p.is_absolute() { Some(p) } else { None }
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

pub(crate) fn reject_if_symlink(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing symlink target",
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn load_entries(path: &Path) -> std::io::Result<HashMap<String, usize>> {
    reject_if_symlink(path)?;
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "bookmark store path is not a regular file",
        ));
    }
    let f = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    f.take(MAX_BOOKMARK_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_BOOKMARK_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "bookmark file exceeds size limit",
        ));
    }
    let raw = String::from_utf8_lossy(&buf);
    let mut map = HashMap::new();
    for line in raw.lines() {
        if map.len() >= MAX_BOOKMARK_ENTRIES {
            break;
        }
        let mut parts = line.split('\t');
        let (Some(k), Some(v), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(page) = v.trim().parse::<usize>() {
                map.insert(k.to_ascii_lowercase(), page);
            }
        }
    }
    Ok(map)
}

pub(crate) fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    reject_if_symlink(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        if let Some(parent) = dir.parent() {
            if parent.file_name().is_some_and(|n| n == "paperpulp") {
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Write `payload` to `path` atomically using an exclusive `0o600` sibling file and refusing symlinks.
pub(crate) fn write_private_atomic(path: &Path, payload: &[u8]) -> std::io::Result<()> {
    reject_if_symlink(path)?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        ensure_private_dir(dir)?;
    }
    let pid = std::process::id();
    let base = path.file_name().and_then(|n| n.to_str()).unwrap_or("prefs");
    let mut chosen: Option<(PathBuf, std::fs::File)> = None;
    for _ in 0..32 {
        let nonce = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{base}.tmp.{pid}.{nonce}");
        let tmp_path = match parent {
            Some(dir) => dir.join(tmp_name),
            None => PathBuf::from(tmp_name),
        };
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp_path) {
            Ok(f) => {
                chosen = Some((tmp_path, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let Some((tmp_path, mut f)) = chosen else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate unique temp file",
        ));
    };
    if let Err(e) = f.write_all(payload).and_then(|()| f.flush()) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    drop(f);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

fn save_entries_atomic(path: &Path, entries: &HashMap<String, usize>) -> std::io::Result<()> {
    let mut pairs: Vec<(&String, &usize)> = entries.iter().collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    let mut payload = String::new();
    for (k, v) in pairs {
        payload.push_str(&format!("{k}\t{v}\n"));
    }
    write_private_atomic(path, payload.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_app_slug_blocks_traversal_and_special_chars() {
        assert_eq!(sanitize_app_slug("../../etc/passwd").as_deref(), Some("etcpasswd"));
        assert_eq!(sanitize_app_slug("My Plant Log 2.0").as_deref(), Some("my-plant-log-2-0"));
        assert_eq!(sanitize_app_slug("///..."), None);
    }

    #[test]
    fn bookmark_store_persists_hashed_keys_with_owner_only_permissions() {
        let dir = std::env::temp_dir().join(format!("paperpulp-bm-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("paperpulp").join("test-app").join("bookmarks.tsv");

        let store = BookmarkStore::at_path(&file);
        store.set("Secret Journal", 14);
        store.set("Field Manual", 6);
        assert_eq!(store.get("Secret Journal"), Some(14));

        // Raw file must NOT contain plaintext book titles
        let raw = std::fs::read_to_string(&file).expect("read bookmarks");
        assert!(!raw.contains("Secret Journal"), "titles must be hashed on disk");
        assert!(!raw.contains("Field Manual"), "titles must be hashed on disk");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600, "bookmarks file must be owner-only 0600");
            let dir_mode = std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700, "app pref dir must be owner-only 0700");
        }

        // Reload in a fresh store instance (simulates a brand-new executable run)
        let reloaded = BookmarkStore::at_path(&file);
        assert_eq!(reloaded.get("Secret Journal"), Some(14));
        assert_eq!(reloaded.get("Field Manual"), Some(6));
        assert_eq!(reloaded.get("Unknown Book"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn weird_and_malicious_bookmark_files_are_safely_ignored() {
        let dir = std::env::temp_dir().join(format!("paperpulp-bm-weird-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bookmarks.tsv");
        let valid_hash = hash_book_id("Field Notes");
        let hostile = format!(
            "$(rm -rf /)\t0\n\
             {valid_hash}\t999999999999999999999999999999\n\
             {valid_hash}\t-5\n\
             {valid_hash}\t7\textra_column\n\
             deadbeefcafebabe\t42\n\
             \0\0\x07evil\t1\n\
             {valid_hash}\t12\n"
        );
        std::fs::write(&file, hostile).unwrap();
        let store = BookmarkStore::at_path(&file);
        assert_eq!(store.get("Field Notes"), Some(12));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_bookmark_file_is_rejected_without_oom() {
        let dir = std::env::temp_dir().join(format!("paperpulp-bm-big-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bookmarks.tsv");
        let big = "a".repeat((MAX_BOOKMARK_BYTES as usize) + 1024);
        std::fs::write(&file, big).unwrap();
        let store = BookmarkStore::at_path(&file);
        assert_eq!(store.get("Anything"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_bookmark_file_is_refused_on_load_and_save() {
        let dir = std::env::temp_dir().join(format!("paperpulp-bm-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "DO_NOT_OVERWRITE").unwrap();
        let link = dir.join("bookmarks.tsv");
        std::os::unix::fs::symlink(&victim, &link).unwrap();

        let store = BookmarkStore::at_path(&link);
        assert_eq!(store.get("Manual"), None);
        store.set("Manual", 3);
        assert_eq!(
            std::fs::read_to_string(&victim).unwrap(),
            "DO_NOT_OVERWRITE",
            "symlink target must never be modified"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
