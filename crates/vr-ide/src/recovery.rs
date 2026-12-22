//! Crash recovery (C6): on a panic, every modified buffer is written to
//! `state_dir()/recovery/<timestamp>-<sanitized path>`. Never into the project.
//!
//! The panic hook cannot borrow the `App`, so the event loop publishes cheap rope clones
//! (ropey shares nodes) of the modified buffers before each frame. The same writer keeps
//! buffers the user discards (quit / close without saving) and the buffers left when the
//! event loop fails.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::ThreadId;
use std::time::Duration;

use vr_core::Document;
use vr_core::ropey::Rope;

use crate::workspace::Workspace;

/// Bytes of the sanitized path kept in a recovery file name. With the stamp and a counter the
/// name stays well under the 255-byte limit of common file systems; a smaller limit is caught
/// by the `untitled` fallback name.
pub const NAME_BUDGET: usize = 200;

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: Option<PathBuf>,
    pub text: Rope,
    /// Name of the workspace root the file belongs to (spec W), recorded in the file name.
    pub root: Option<String>,
    /// The SSH workspace the buffer came from ([`place_prefix`]), in front of the file name, so
    /// a copy of a server file is never taken for the local file of the same path (SEC-R9).
    pub place: Option<String>,
}

impl Entry {
    fn of(d: &Document) -> Entry {
        Entry {
            path: d.path.clone(),
            text: d.buffer.text().clone(),
            root: None,
            place: None,
        }
    }

    fn in_workspace(d: &Document, ws: &Workspace, place: Option<&str>) -> Entry {
        Entry::in_place(d, Some(ws), place)
    }

    /// The entry of a document of a place whose folders are `ws` (`None`: the place's folders
    /// are not known here, so no root name is recorded) and whose prefix is `place`.
    fn in_place(d: &Document, ws: Option<&Workspace>, place: Option<&str>) -> Entry {
        Entry {
            place: place.map(str::to_string),
            root: d
                .path
                .as_deref()
                .and_then(|p| ws?.root_of(p))
                .map(|r| r.name.clone()),
            ..Entry::of(d)
        }
    }
}

/// The entries of the window's documents (only the modified ones with `modified_only`), each
/// named by its own place (plan ssh-ws §2 Recovery, review_S0 B1): a LOCAL buffer with no
/// prefix and the LOCAL folders' root name, an SSH place's buffer with that place's prefix
/// ([`crate::app::App::recovery_place_of`]) and its own folders. So a local and a server
/// buffer of the same path never share a recovery name, whatever is focused.
pub fn app_entries(app: &crate::app::App, modified_only: bool) -> Vec<Entry> {
    use vr_core::place::PlaceId;
    // One prefix per place, worked out once per call (a frame publishes through here).
    let mut prefixes: Vec<(PlaceId, Option<String>)> = Vec::new();
    let mut out = Vec::new();
    for (i, d) in app.docs.iter().enumerate() {
        if (modified_only && !d.is_modified()) || crate::media::is(app, i) {
            continue;
        }
        let place = crate::commands::file::doc_place(app, i);
        let prefix = match prefixes.iter().find(|(p, _)| *p == place) {
            Some((_, pre)) => pre.clone(),
            None => {
                let pre = app.recovery_place_of(place);
                prefixes.push((place, pre.clone()));
                pre
            }
        };
        let ws = crate::place_jobs::workspace_of(app, place);
        out.push(Entry::in_place(d, ws, prefix.as_deref()));
    }
    out
}

/// Publishes the modified buffers of every place of the window for the panic hook.
pub fn publish_app(state: &RecoveryState, app: &crate::app::App) {
    state.publish_entries(app_entries(app, true));
}

/// Writes the modified buffers of every place of the window to `dir`, each named by its own
/// place (the event loop failed).
pub fn write_app(app: &crate::app::App, dir: &Path) -> Vec<PathBuf> {
    write_entries(&app_entries(app, true), dir, NAME_BUDGET)
}

/// The modified buffers as of the last publish.
#[derive(Debug, Default)]
pub struct RecoveryState {
    entries: Mutex<Vec<Entry>>,
    /// The terminal is in the alternate screen: nothing may print over it.
    tui_active: AtomicBool,
    /// Panic messages of non-main threads, printed once the terminal is restored.
    deferred: Mutex<Vec<String>>,
    /// Messages past [`MAX_DEFERRED`] that were only counted.
    dropped: AtomicUsize,
}

impl RecoveryState {
    pub const fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            tui_active: AtomicBool::new(false),
            deferred: Mutex::new(Vec::new()),
            dropped: AtomicUsize::new(0),
        }
    }

    /// While active, panics on other threads are kept instead of printed.
    pub fn set_tui_active(&self, active: bool) {
        self.tui_active.store(active, Ordering::SeqCst);
    }

    /// The kept panic messages (each is returned once).
    pub fn take_deferred(&self) -> Vec<String> {
        let mut kept =
            std::mem::take(&mut *self.deferred.lock().unwrap_or_else(|p| p.into_inner()));
        let dropped = self.dropped.swap(0, Ordering::SeqCst);
        if dropped > 0 {
            kept.push(format!("and {dropped} more worker panics"));
        }
        kept
    }

    fn defer(&self, msg: String) {
        let mut kept = self.deferred.lock().unwrap_or_else(|p| p.into_inner());
        if kept.len() < MAX_DEFERRED {
            kept.push(msg);
        } else {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Records the modified documents (rope clones share nodes, so this is cheap).
    pub fn publish(&self, docs: &[Document]) {
        let entries = docs
            .iter()
            .filter(|d| d.is_modified())
            .map(Entry::of)
            .collect();
        *self.entries.lock().unwrap_or_else(|p| p.into_inner()) = entries;
    }

    /// [`RecoveryState::publish`] recording each file's workspace root.
    pub fn publish_in(&self, docs: &[Document], ws: &Workspace) {
        self.publish_at(docs, ws, None);
    }

    /// [`RecoveryState::publish_in`] for the SSH workspace `place` ([`place_prefix`]; `None`
    /// in a local window).
    pub fn publish_at(&self, docs: &[Document], ws: &Workspace, place: Option<&str>) {
        let entries = docs
            .iter()
            .filter(|d| d.is_modified())
            .map(|d| Entry::in_workspace(d, ws, place))
            .collect();
        self.publish_entries(entries);
    }

    /// Records `entries` in place of the last publish (one call carries every place's
    /// buffers: a second call replaces the first).
    pub fn publish_entries(&self, entries: Vec<Entry>) {
        *self.entries.lock().unwrap_or_else(|p| p.into_inner()) = entries;
    }

    /// The published entries. Never blocks for long: a panic hook may run while another
    /// thread holds the lock for its short store, or on the thread that holds it.
    pub fn snapshot(&self) -> Vec<Entry> {
        for _ in 0..50 {
            match self.entries.try_lock() {
                Ok(g) => return g.clone(),
                Err(std::sync::TryLockError::Poisoned(p)) => return p.into_inner().clone(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(2))
                }
            }
        }
        Vec::new()
    }
}

/// Most panic messages of other threads kept for the exit; later ones are only counted.
pub const MAX_DEFERRED: usize = 20;

/// The process-wide state the panic hook reads.
pub static GLOBAL: RecoveryState = RecoveryState::new();

/// Year, month and day of `days` since 1970-01-01 (proleptic Gregorian, H. Hinnant's
/// civil-from-days); negative days are before the epoch.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `YYYYMMDDTHHMMSSZ` for seconds since the Unix epoch.
pub fn utc_stamp(secs: u64) -> String {
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// The document path flattened into one file-name component of at most `budget` bytes,
/// keeping the end (the file name) and cutting at a char boundary.
fn sanitize(path: Option<&Path>, budget: usize) -> String {
    let Some(p) = path else {
        return "untitled".to_string();
    };
    clean(p.to_string_lossy().trim_start_matches('/'), budget)
}

/// Bytes of the root name kept in a recovery file name.
const ROOT_BUDGET: usize = 40;

/// Bytes of the SSH workspace prefix kept in a recovery file name.
const PLACE_BUDGET: usize = 60;

/// The recovery-name prefix of buffers of an SSH workspace (SEC-R27): `ssh-<host>-<hash>`, the
/// host as the sanitizer leaves it (cut to 32 bytes) and a 64-bit FNV-1a hash of the helper's
/// install id, so two servers that report the same host name still get different names.
pub fn place_prefix(host: &str, install_id: &[u8; 16]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in install_id {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("ssh-{}-{h:016x}", clean(host, 32))
}

/// The file-name base of an entry: `<root name>+<sanitized path>` when the file is in a
/// workspace root ('+' never comes out of the sanitizer, so the root part is unambiguous),
/// else the sanitized path, within `budget` bytes.
fn entry_name(e: &Entry, budget: usize) -> String {
    // A server buffer: `<place>@<name>` ('@' never comes out of the sanitizer either). The
    // prefix is made of `clean` output, so no part of a server path can name another folder.
    if let Some(place) = &e.place {
        let place = clean(place, PLACE_BUDGET.min(budget / 2));
        let rest = budget.saturating_sub(place.len() + 1);
        let local = Entry {
            place: None,
            ..e.clone()
        };
        return format!("{place}@{}", entry_name(&local, rest));
    }
    match (&e.root, &e.path) {
        (Some(root), Some(_)) => {
            let root = clean(root, ROOT_BUDGET.min(budget / 2));
            let rest = budget.saturating_sub(root.len() + 1);
            format!("{root}+{}", sanitize(e.path.as_deref(), rest))
        }
        _ => sanitize(e.path.as_deref(), budget),
    }
}

/// `s` with every char but letters, digits, '.', '-' and '_' replaced by '_', keeping the
/// last `budget` bytes (cut at a char boundary).
fn clean(s: &str, budget: usize) -> String {
    let s: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut start = s.len().saturating_sub(budget);
    while !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].to_string()
}

/// Writes the published buffers to `dir` (see [`write_entries`]).
pub fn write_recovery(state: &RecoveryState, dir: &Path) -> Vec<PathBuf> {
    write_entries(&state.snapshot(), dir, NAME_BUDGET)
}

/// Writes `docs` to `dir` whether or not they are modified (callers pick them).
pub fn write_docs(docs: &[&Document], dir: &Path) -> Vec<PathBuf> {
    let entries: Vec<Entry> = docs.iter().map(|d| Entry::of(d)).collect();
    write_entries(&entries, dir, NAME_BUDGET)
}

/// [`write_docs`] recording each file's workspace root in its recovery file name.
pub fn write_docs_in(docs: &[&Document], ws: &Workspace, dir: &Path) -> Vec<PathBuf> {
    write_docs_at(docs, ws, None, dir)
}

/// [`write_docs_in`] for the SSH workspace `place` ([`place_prefix`]; `None` in a local window).
pub fn write_docs_at(
    docs: &[&Document],
    ws: &Workspace,
    place: Option<&str>,
    dir: &Path,
) -> Vec<PathBuf> {
    let entries: Vec<Entry> = docs
        .iter()
        .map(|d| Entry::in_workspace(d, ws, place))
        .collect();
    write_entries(&entries, dir, NAME_BUDGET)
}

/// Writes `entries` to `dir` (created 0700; files 0600, never replacing an existing file)
/// and returns the files written. A name the file system refuses falls back to
/// `<stamp>-untitled`. Errors are skipped: a panic hook must not panic again.
pub fn write_entries(entries: &[Entry], dir: &Path, name_budget: usize) -> Vec<PathBuf> {
    if entries.is_empty() || create_private_dir(dir).is_err() {
        return Vec::new();
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let stamp = utc_stamp(secs);
    let mut written = Vec::new();
    for e in entries {
        let bases = [entry_name(e, name_budget), "untitled".to_string()];
        'bases: for base in &bases {
            for n in 0..100 {
                let name = if n == 0 {
                    format!("{stamp}-{base}")
                } else {
                    format!("{stamp}-{n}-{base}")
                };
                let target = dir.join(name);
                match create_private_file(&target) {
                    Ok(mut f) => {
                        if write_rope(&mut f, &e.text).is_ok() {
                            written.push(target);
                        }
                        break 'bases;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => continue 'bases,
                }
            }
        }
    }
    written
}

/// Keeps `bytes` (the content of `path` before it is replaced or removed) in `dir` under the
/// same naming as [`write_entries`] and returns the file written, synced to disk. An error when
/// no complete copy exists: the caller must then leave `path` alone.
pub fn write_bytes_copy(
    path: &Path,
    root: Option<&str>,
    place: Option<&str>,
    bytes: &[u8],
    dir: &Path,
) -> std::io::Result<PathBuf> {
    use std::io::Write;
    create_private_dir(dir)?;
    let e = Entry {
        path: Some(path.to_path_buf()),
        text: Rope::new(),
        root: root.map(str::to_string),
        place: place.map(str::to_string),
    };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let stamp = utc_stamp(secs);
    let mut last = std::io::Error::other("no free recovery file name");
    for base in [entry_name(&e, NAME_BUDGET), "untitled".to_string()] {
        for n in 0..100 {
            let name = if n == 0 {
                format!("{stamp}-{base}")
            } else {
                format!("{stamp}-{n}-{base}")
            };
            let target = dir.join(name);
            match create_private_file(&target) {
                Ok(mut f) => {
                    // The copy's name must survive a power loss too: its folder is synced.
                    let synced = f
                        .write_all(bytes)
                        .and_then(|()| f.sync_all())
                        .and_then(|()| sync_dir(dir));
                    return match synced {
                        Ok(()) => Ok(target),
                        Err(err) => {
                            // A partial copy is no copy.
                            let _ = std::fs::remove_file(&target);
                            Err(err)
                        }
                    };
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    last = err;
                    break;
                }
            }
        }
    }
    Err(last)
}

fn write_rope(f: &mut std::fs::File, text: &Rope) -> std::io::Result<()> {
    use std::io::Write;
    for chunk in text.chunks() {
        f.write_all(chunk.as_bytes())?;
    }
    f.sync_all()
}

/// Flushes `dir`'s entries to disk. A file system that cannot sync a folder (`EINVAL`) has
/// nothing more to flush.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => Ok(()),
        r => r,
    }
}

pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

pub(crate) fn create_private_file(p: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(p)
}

/// Panic hook for the calling (main) thread; see [`install_hook_for`].
pub fn install_panic_hook(dir: PathBuf, restore_terminal: fn()) {
    install_hook_for(&GLOBAL, dir, restore_terminal, std::thread::current().id());
}

/// Prints `vr-ide: <line>` on stderr, dropping it when stderr is gone: a window that outlived
/// its terminal (SIGHUP is ignored there) gets EIO from a hung-up tty, and `eprintln!` would
/// panic in the middle of an exit sequence or a panic hook.
pub fn note(line: std::fmt::Arguments<'_>) {
    note_to(&mut std::io::stderr(), line);
}

/// [`note`] into any writer; a failing write is ignored.
fn note_to(out: &mut dyn std::io::Write, line: std::fmt::Arguments<'_>) {
    let _ = writeln!(out, "vr-ide: {line}");
}

/// Panic hook: a panic on `main` (the thread that owns the terminal and the buffers)
/// restores the terminal first so messages are readable, saves the buffers, then hands over
/// to the previous hook. Panics on other threads (file watcher, clipboard) only reach the
/// previous hook: the editor keeps running and its terminal must stay as it is.
pub fn install_hook_for(
    state: &'static RecoveryState,
    dir: PathBuf,
    restore_terminal: fn(),
    main: ThreadId,
) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == main {
            // Worker panics while main unwinds are printed by the previous hook.
            state.set_tui_active(false);
            restore_terminal();
            // `note`: a panic while printing would abort inside the hook.
            for p in write_recovery(state, &dir) {
                note(format_args!("unsaved buffer written to {}", p.display()));
            }
            // The worker is not joined here (it may be blocked in I/O, and the panic left
            // the app's state unknown), so only the fact is reported.
            if crate::commands::search::REPLACE_RUNNING.load(std::sync::atomic::Ordering::SeqCst) {
                note(format_args!(
                    "a project replace was interrupted; files it had not reached were \
                     not replaced, and the file it was writing may have a .vr-ide-save-*.tmp \
                     beside it (search again to see what is left)"
                ));
            }
            for m in state.take_deferred() {
                note(format_args!("{m}"));
            }
        } else if state.tui_active.load(Ordering::SeqCst) {
            let name = std::thread::current().name().map(str::to_owned);
            let msg = format!(
                "panic in thread {}: {info}",
                name.as_deref().unwrap_or("<unnamed>")
            );
            state.defer(msg);
            return;
        }
        previous(info);
    }));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn panic_hook_writes_recovery() {
        let project = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let a = project.path().join("src/main.rs");
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::write(&a, "fn main() {}\r\n").unwrap();
        let b = project.path().join("clean.txt");
        std::fs::write(&b, "untouched").unwrap();
        let mut da = Document::open_local(&crate::workspace::test_local(&a), u64::MAX).unwrap();
        da.buffer.insert_text("// Xin chào 👋\r\n");
        let db = Document::open_local(&crate::workspace::test_local(&b), u64::MAX).unwrap();

        let rs = RecoveryState::new();
        rs.publish(&[da, db]);
        let dir = state.path().join("recovery");
        let written = write_recovery(&rs, &dir);

        assert_eq!(written.len(), 1, "only modified buffers: {written:?}");
        let f = &written[0];
        assert!(f.starts_with(&dir), "never into the project: {f:?}");
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with("src_main.rs"), "{name}");
        assert!(!name.contains('/'));
        assert_eq!(
            std::fs::read_to_string(f).unwrap(),
            "// Xin chào 👋\r\nfn main() {}\r\n"
        );
        // The project itself is unchanged.
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "fn main() {}\r\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(f).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // A second crash in the same second does not overwrite the first file.
        let again = write_recovery(&rs, &dir);
        assert_eq!(again.len(), 1);
        assert_ne!(again[0], written[0]);
    }

    #[test]
    fn bytes_copy_keeps_exact_bytes_under_a_new_private_name() {
        use std::os::unix::fs::PermissionsExt;
        let state = tempfile::tempdir().unwrap();
        let dir = state.path().join("recovery");
        let p = Path::new("/w/src/a.bin");
        let bytes = b"\x00\xffmine\r\n";
        let one = write_bytes_copy(p, Some("w"), Some("ssh-h-01"), bytes, &dir).unwrap();
        let two = write_bytes_copy(p, Some("w"), Some("ssh-h-01"), bytes, &dir).unwrap();
        assert_ne!(one, two);
        assert_eq!(std::fs::read(&one).unwrap(), bytes);
        let name = one.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with("ssh-h-01@w+w_src_a.bin"), "{name}");
        assert_eq!(
            std::fs::metadata(&one).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A folder that cannot be made: an error, nothing claimed written.
        let blocked = state.path().join("file");
        std::fs::write(&blocked, "x").unwrap();
        assert!(write_bytes_copy(p, None, None, bytes, &blocked.join("sub")).is_err());
    }

    fn modified(path: Option<PathBuf>, text: &str) -> Document {
        let mut d = Document::untitled();
        d.buffer.insert_text(text);
        d.path = path;
        assert!(d.is_modified());
        d
    }

    #[test]
    fn long_accented_path_name_fits_the_file_name_limit() {
        let state = tempfile::tempdir().unwrap();
        let long = format!("/home/{}tệp-cuối.rs", "thư-mục-tiếng-việt/".repeat(12));
        assert!(long.chars().count() > 200 && long.len() > 255);
        let docs = [
            modified(Some(PathBuf::from(&long)), "một\n"),
            modified(None, "hai\n"),
        ];
        let written = write_docs(&docs.iter().collect::<Vec<_>>(), &state.path().join("r"));
        assert_eq!(written.len(), 2, "{written:?}");
        let name = written[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.len() <= 255, "{} bytes", name.len());
        assert!(name.ends_with("tệp-cuối.rs"), "{name}");
        assert_eq!(std::fs::read_to_string(&written[0]).unwrap(), "một\n");
    }

    #[test]
    fn refused_name_falls_back_to_a_short_one() {
        let state = tempfile::tempdir().unwrap();
        let long = format!("/{}.rs", "x".repeat(400));
        let doc = modified(Some(PathBuf::from(long)), "kept\n");
        let rs = RecoveryState::new();
        rs.publish(std::slice::from_ref(&doc));
        // A name budget past the file-system limit makes the first name fail (ENAMETOOLONG).
        let written = write_entries(&rs.snapshot(), &state.path().join("r"), 400);
        assert_eq!(written.len(), 1, "{written:?}");
        let name = written[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.ends_with("-untitled"), "{name}");
        assert_eq!(std::fs::read_to_string(&written[0]).unwrap(), "kept\n");
    }

    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    /// Tests that replace the process-wide panic hook run one at a time, for their whole body.
    pub(crate) static HOOK_TEST: Mutex<()> = Mutex::new(());

    fn hook_lock() -> std::sync::MutexGuard<'static, ()> {
        HOOK_TEST.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn leaked_state() -> &'static RecoveryState {
        Box::leak(Box::new(RecoveryState::new()))
    }

    static MAIN_ONLY_RESTORED: AtomicUsize = AtomicUsize::new(0);
    fn count_main_only_restore() {
        MAIN_ONLY_RESTORED.fetch_add(1, SeqCst);
    }

    #[test]
    fn panic_hook_acts_only_for_the_main_thread() {
        let _g = hook_lock();
        let state = tempfile::tempdir().unwrap();
        let dir = state.path().join("r");
        let rs = leaked_state();
        rs.publish(&[modified(None, "x\n")]);
        install_hook_for(
            rs,
            dir.clone(),
            count_main_only_restore,
            std::thread::current().id(),
        );
        let worker = std::thread::spawn(|| panic!("worker thread panic (expected by the test)"));
        assert!(worker.join().is_err());
        let after_worker = MAIN_ONLY_RESTORED.load(SeqCst);
        let files_after_worker = std::fs::read_dir(&dir).map_or(0, |d| d.count());
        let main = std::panic::catch_unwind(|| panic!("main thread panic (expected by the test)"));
        let _ = std::panic::take_hook();
        assert!(main.is_err());
        assert_eq!(
            (after_worker, files_after_worker),
            (0, 0),
            "worker panic acted"
        );
        assert_eq!(MAIN_ONLY_RESTORED.load(SeqCst), 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    /// Messages the "previous" hook was handed. The hook is process-wide, so a panic of any other
    /// test thread lands here too: tests look only for their own marker text.
    static PREVIOUS_MSGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn previous_saw(marker: &str) -> usize {
        let m = PREVIOUS_MSGS.lock().unwrap_or_else(|p| p.into_inner());
        m.iter().filter(|s| s.contains(marker)).count()
    }

    fn kept_with(kept: &[String], marker: &str) -> usize {
        kept.iter().filter(|s| s.contains(marker)).count()
    }
    fn no_restore() {}

    /// Installs a counting "previous" hook and then ours; returns the state.
    fn counted_hook(dir: &Path) -> &'static RecoveryState {
        let rs = leaked_state();
        PREVIOUS_MSGS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        std::panic::set_hook(Box::new(|info| {
            PREVIOUS_MSGS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(info.to_string());
        }));
        install_hook_for(rs, dir.join("r"), no_restore, std::thread::current().id());
        rs
    }

    #[test]
    fn worker_panic_while_the_tui_is_active_is_kept_not_printed() {
        let _g = hook_lock();
        let state = tempfile::tempdir().unwrap();
        let rs = counted_hook(state.path());
        // Without the TUI (before it starts, after it is restored) the previous hook prints.
        let _ = std::thread::spawn(|| panic!("early worker")).join();
        assert_eq!(previous_saw("early worker"), 1);
        assert_eq!(kept_with(&rs.take_deferred(), "early worker"), 0);
        rs.set_tui_active(true);
        let _ = std::thread::spawn(|| panic!("highlighter exploded")).join();
        let _ = std::panic::take_hook();
        assert_eq!(
            previous_saw("highlighter exploded"),
            0,
            "printed over the TUI"
        );
        let kept = rs.take_deferred();
        assert_eq!(kept_with(&kept, "highlighter exploded"), 1, "{kept:?}");
        assert_eq!(
            kept_with(&rs.take_deferred(), "highlighter exploded"),
            0,
            "taken once"
        );
    }

    #[test]
    fn deferred_panics_are_bounded_and_the_rest_counted() {
        let _g = hook_lock();
        let state = tempfile::tempdir().unwrap();
        let rs = counted_hook(state.path());
        rs.set_tui_active(true);
        for i in 0..MAX_DEFERRED + 5 {
            let _ = std::thread::spawn(move || panic!("again {i}")).join();
        }
        let _ = std::panic::take_hook();
        let kept = rs.take_deferred();
        assert_eq!(kept.len(), MAX_DEFERRED + 1, "{kept:?}");
        let tail = kept.last().unwrap();
        // Panics of other test threads may take slots or add to the count; with none seen the
        // result is exact.
        let foreign = kept[..kept.len() - 1]
            .iter()
            .filter(|m| !m.contains("again "))
            .count();
        let more: usize = tail
            .strip_prefix("and ")
            .and_then(|r| r.strip_suffix(" more worker panics"))
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("{kept:?}"));
        assert!(more >= 5, "{tail:?}");
        if foreign == 0 && more == 5 {
            assert!(kept[0].contains("again 0"));
        }
    }

    #[test]
    fn worker_panic_while_main_unwinds_is_printed_not_kept() {
        let _g = hook_lock();
        let state = tempfile::tempdir().unwrap();
        let rs = counted_hook(state.path());
        rs.set_tui_active(true);
        let main = std::panic::catch_unwind(|| panic!("main (expected by the test)"));
        assert!(main.is_err());
        let _ = std::thread::spawn(|| panic!("late worker")).join();
        let _ = std::panic::take_hook();
        assert_eq!(previous_saw("late worker"), 1, "late panic lost");
        assert_eq!(kept_with(&rs.take_deferred(), "late worker"), 0);
    }

    /// A local window with one SSH place `bob@devbox` and two modified tabs of the same path
    /// `/home/u/p/a.txt`: the first LOCAL, the second on the SSH place.
    fn two_places_same_path() -> (crate::app::App, vr_core::place::PlaceId, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let (mut app, _) = crate::app_tests::test_app(root.path());
        let ssh = app.places.test_add("bob@devbox");
        let path = PathBuf::from("/home/u/p/a.txt");
        for (place, text) in [
            (vr_core::place::PlaceId::LOCAL, "local edit\n"),
            (ssh, "server edit\n"),
        ] {
            app.docs.push(modified(Some(path.clone()), text));
            app.views.push(crate::app::View {
                place,
                ..Default::default()
            });
        }
        (app, ssh, root)
    }

    fn base_names(files: &[PathBuf]) -> Vec<String> {
        files
            .iter()
            .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    /// SEC-S2 (review_S0 B1): a local and a server buffer of the same path, both modified, get
    /// two recovery files with their own text, from the frame publish (panic hook) and from the
    /// failed event loop alike, whatever is focused.
    #[test]
    fn recovery_same_path_two_places_two_files() {
        let (mut app, _, _root) = two_places_same_path();
        let state = tempfile::tempdir().unwrap();
        for active in [0, 1] {
            app.set_active(active);
            let rs = RecoveryState::new();
            publish_app(&rs, &app);
            let dir = state.path().join(format!("hook{active}"));
            let hooked = write_recovery(&rs, &dir);
            let failed = write_app(&app, &state.path().join(format!("loop{active}")));
            for written in [&hooked, &failed] {
                assert_eq!(written.len(), 2, "{written:?}");
                let names = base_names(written);
                // Different names by place, not only by the same-second counter: the server
                // copy is never taken for the local file's.
                assert!(!names[0].contains("ssh-"), "{names:?}");
                assert!(names[1].contains("ssh-bob_devbox-"), "{names:?}");
                let texts: Vec<String> = written
                    .iter()
                    .map(|f| std::fs::read_to_string(f).unwrap())
                    .collect();
                assert_eq!(texts, ["local edit\n", "server edit\n"], "{names:?}");
            }
        }
    }

    /// The server buffer's file is named `<stamp>-<place prefix>@<path>` with its own place's
    /// prefix (host + install id hash); the local one carries no place prefix at all.
    #[test]
    fn recovery_server_buffer_named_with_place_prefix() {
        let (app, ssh, _root) = two_places_same_path();
        let prefix = app.places.ssh(ssh).unwrap().recovery_prefix();
        assert!(prefix.starts_with("ssh-bob_devbox-"), "{prefix}");
        let entries = app_entries(&app, true);
        assert_eq!(entries[0].place, None);
        assert_eq!(entries[1].place.as_deref(), Some(prefix.as_str()));
        let state = tempfile::tempdir().unwrap();
        let names = base_names(&write_app(&app, state.path()));
        assert!(
            names[1].contains(&format!("-{prefix}@home_u_p_a.txt")),
            "{names:?}"
        );
        assert!(
            !names[0].contains("ssh-") && !names[0].contains('@'),
            "{names:?}"
        );
        assert!(names[0].ends_with("-home_u_p_a.txt"), "{names:?}");
        // An unmodified buffer is not written; a place gone from the window keeps a prefix of
        // its own, never the local name.
        let (mut app, ssh, _root2) = two_places_same_path();
        app.docs[0] = Document::untitled();
        app.places.remove(ssh);
        let entries = app_entries(&app, true);
        assert_eq!(entries.len(), 1);
        let gone = entries[0].place.as_deref().unwrap_or_default();
        assert!(gone.starts_with("ssh-place-"), "{gone}");
    }

    #[test]
    fn timestamp_is_utc_calendar_time() {
        assert_eq!(utc_stamp(0), "19700101T000000Z");
        assert_eq!(utc_stamp(1_795_478_400), "20261124T000000Z");
        assert_eq!(utc_stamp(951_782_400 + 3661), "20000229T010101Z");
    }
}
