use super::leftovers::{self, ACCOUNTS};
use super::*;
use crate::app::NoticeLevel;
use crate::session_tests::{child_paused_before_exec, child_paused_before_exec_of, eventually};
use std::ffi::OsString;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// How long a child forked during a test stays between its fork and its exec: well past the
/// moment the next pass takes the lock, and short, since the child also holds a copy of every
/// other test's descriptors meanwhile.
const FORK_PAUSE: Duration = Duration::from_millis(100);

/// Whether no process holds a flock on the file at `path` (a missing file holds none). Read
/// from `/proc/locks`, never by opening the file: a check that took the lock itself would be
/// one more descriptor a child forked meanwhile could copy.
fn flock_free(path: &Path) -> bool {
    let Ok(m) = std::fs::metadata(path) else {
        return true;
    };
    let ino = m.ino().to_string();
    let locks = std::fs::read_to_string("/proc/locks").unwrap();
    // `<n>: [-> ]FLOCK <ADVISORY> <READ|WRITE> <pid> <major>:<minor>:<inode> <start> <end>`
    // Matched on the inode alone: the device printed there differs from `st_dev` on some
    // filesystems (btrfs, overlayfs), so a device match could miss a held lock. An unrelated
    // lock with the same inode on another device only makes the wait longer.
    !locks.lines().any(|l| {
        let mut fields = l.split_whitespace().skip_while(|f| *f != "FLOCK");
        fields
            .nth(4)
            .and_then(|id| id.rsplit(':').next())
            .is_some_and(|i| i == ino)
    })
}

/// Waits until every lock of `paths` is let go, before a pass that takes them. A child another
/// test thread forked while one was open holds a copy until its exec closes it; a lock this
/// process still holds, or one a child keeps past its exec, stays and fails the wait.
fn let_go(paths: &[PathBuf]) {
    for p in paths {
        assert!(
            eventually(|| flock_free(p)),
            "{} is still locked 2 s after it was let go",
            p.display()
        );
    }
}

fn state() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("vr-ide");
    std::fs::create_dir(&state).unwrap();
    (d, state)
}

/// A complete scan in which no process uses anything.
fn unused() -> InUse {
    InUse {
        complete: true,
        ..InUse::default()
    }
}

fn removed(names: &[&str]) -> Outcome {
    Outcome::Removed(names.iter().map(|n| n.to_string()).collect())
}

fn never_scanned() -> InUse {
    panic!("nothing to remove: /proc must not be read")
}

/// The real /proc read with the host's own unreadable processes set aside (a hidden foreign
/// process makes a scan incomplete, which would keep the folders for that reason alone): the
/// subject is the child the test started, which must have been read.
fn real_scan_of(pid: u32) -> InUse {
    let deadline = std::time::Duration::from_secs(30);
    let mut seen = procscan::scan(Path::new("/proc"), fsx::euid(), deadline);
    let mine = format!("/proc/{pid}/");
    assert!(
        !seen.unread.iter().any(|u| u.contains(&mine)),
        "the child was not read: {:?}",
        seen.unread
    );
    seen.complete = true;
    seen
}

fn kept_in_use(outcome: Outcome) {
    let Outcome::Kept(why) = outcome else {
        panic!("a folder in use must be kept: {outcome:?}");
    };
    assert!(why.contains("in use"), "{why}");
}

/// The team layout older versions left: snapshots (read-only), runs, monitor and work clone.
fn old_data(state: &Path) {
    let snap = state.join("team/snap/0123abcd/skills");
    std::fs::create_dir_all(&snap).unwrap();
    std::fs::write(snap.join("SKILL.md"), "x").unwrap();
    std::fs::set_permissions(&snap, std::fs::Permissions::from_mode(0o500)).unwrap();
    std::fs::create_dir_all(state.join("team/runs")).unwrap();
    std::fs::write(state.join("team/runs/r1"), "0123abcd\n").unwrap();
    std::fs::create_dir_all(state.join("team/monitor")).unwrap();
    std::fs::write(state.join("team/monitor/monitor.json"), "{}").unwrap();
    std::fs::create_dir_all(state.join("team/work/.git")).unwrap();
    std::fs::create_dir_all(state.join("team/src")).unwrap();
    std::fs::create_dir_all(state.join("ai-run-log")).unwrap();
    std::fs::write(state.join("ai-run-log/events.jsonl"), "{}\n").unwrap();
}

fn all_kept(state: &Path) {
    assert!(state.join("team/snap/0123abcd/skills/SKILL.md").is_file());
    assert!(state.join("team/runs/r1").is_file());
    assert!(state.join("ai-run-log/events.jsonl").is_file());
}

/// A child process killed and reaped when the test ends, also on a failed assertion.
struct Live(Child);

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// ---------------------------------------------------------------------------------------------
// Old team data

#[test]
fn removes_exactly_the_team_folders_and_keeps_accounts_and_siblings() {
    let (_d, state) = state();
    old_data(&state);
    std::fs::create_dir_all(state.join("accounts/work")).unwrap();
    std::fs::write(state.join("accounts/work/.credentials.json"), "{}").unwrap();
    std::fs::write(state.join("ai-accounts"), "work\n").unwrap();
    std::fs::write(state.join("team-notes"), "mine").unwrap();
    std::fs::create_dir(state.join("ai-usage")).unwrap();

    assert_eq!(
        remove_team(&state, unused),
        removed(&["team", "ai-run-log"])
    );
    assert!(!state.join("team").exists());
    assert!(!state.join("ai-run-log").exists());
    assert!(state.join("accounts/work/.credentials.json").is_file());
    assert!(state.join("ai-accounts").is_file());
    assert!(state.join("team-notes").is_file());
    assert!(state.join("ai-usage").is_dir());
}

/// An older window still running writes the folders after a removal; the next start removes
/// that too, and no mark ever stops it.
#[test]
fn every_start_removes_what_an_older_window_wrote_since() {
    let (_d, state) = state();
    old_data(&state);
    assert!(matches!(remove_team(&state, unused), Outcome::Removed(_)));
    std::fs::create_dir_all(state.join("team/monitor")).unwrap();
    std::fs::write(state.join("team/monitor/monitor.json"), "{}").unwrap();
    std::fs::create_dir(state.join("ai-run-log")).unwrap();
    std::fs::write(state.join("ai-run-log/events.jsonl"), "{}\n").unwrap();

    assert_eq!(
        remove_team(&state, unused),
        removed(&["team", "ai-run-log"])
    );
    assert!(!state.join("team").exists());
    assert!(!state.join("ai-run-log").exists());
    let left: Vec<OsString> = std::fs::read_dir(&state)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "no mark file: {left:?}");
    assert_eq!(remove_team(&state, never_scanned), Outcome::Nothing);
}

#[test]
fn a_fresh_state_folder_removes_nothing_and_never_reads_proc() {
    let (_d, state) = state();
    assert_eq!(remove_team(&state, never_scanned), Outcome::Nothing);
    assert_eq!(remove_team(&state, never_scanned), Outcome::Nothing);
}

#[test]
fn the_team_mark_file_is_dropped_silently() {
    let (_d, state) = state();
    std::fs::write(state.join(OLD_MARKER), "").unwrap();
    assert_eq!(remove_team(&state, never_scanned), Outcome::Nothing);
    assert!(!state.join(OLD_MARKER).exists());
}

/// An older vr-ide launching a snapshot holds the team lock shared; nothing is removed, /proc
/// is not read, and a later start finishes once the lock is free.
#[test]
fn a_held_team_lock_keeps_everything_for_a_later_start() {
    let (_d, state) = state();
    old_data(&state);
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state.join("team").join(LOCK_NAME))
        .unwrap();
    rustix::fs::flock(&held, FlockOperation::NonBlockingLockShared).unwrap();

    let Outcome::Kept(why) = remove_team(&state, never_scanned) else {
        panic!("a held lock must keep the folders");
    };
    assert!(why.contains(LOCK_NAME), "{why}");
    all_kept(&state);

    // A terminal another thread starts now keeps a copy of the held fd until its exec.
    let child = child_paused_before_exec(FORK_PAUSE);
    drop(held);
    let_go(&[state.join("team").join(LOCK_NAME)]);
    assert_eq!(
        remove_team(&state, unused),
        removed(&["team", "ai-run-log"])
    );
    child.join().unwrap();
}

/// A running claude of an older window uses its snapshot (open or mapped files, cwd, a
/// `--plugin-dir` argument), or a run writes the run log: nothing is removed.
#[test]
fn a_folder_in_use_keeps_everything() {
    let (_d, state) = state();
    old_data(&state);
    let snap = state.join("team/snap/0123abcd");
    let uses = [
        InUse {
            complete: true,
            paths: vec![snap.join("skills/SKILL.md")],
            ..InUse::default()
        },
        InUse {
            complete: true,
            arg_paths: vec![snap.clone()],
            ..InUse::default()
        },
        InUse {
            complete: true,
            cmdlines: vec![vec![
                OsString::from("claude"),
                OsString::from(format!("--plugin-dir={}", snap.display())),
            ]],
            ..InUse::default()
        },
        InUse {
            complete: true,
            paths: vec![state.join("ai-run-log/events.jsonl")],
            ..InUse::default()
        },
    ];
    let mut child = None;
    for seen in uses {
        // Each pass takes the team lock the pass before it let go.
        let_go(&[state.join("team").join(LOCK_NAME)]);
        // A terminal another thread starts while the first pass holds the team lock.
        let scan = || {
            child.get_or_insert_with(|| child_paused_before_exec(FORK_PAUSE));
            seen.clone()
        };
        let Outcome::Kept(why) = remove_team(&state, scan) else {
            panic!("in use, must be kept: {seen:?}");
        };
        assert!(why.contains("in use"), "{why}");
        all_kept(&state);
    }
    child.unwrap().join().unwrap();
}

#[test]
fn an_incomplete_scan_keeps_everything() {
    let (_d, state) = state();
    old_data(&state);
    let seen = InUse {
        unread: vec!["no answer within 2s".into()],
        ..InUse::default()
    };
    let Outcome::Kept(why) = remove_team(&state, || seen) else {
        panic!("an incomplete scan must keep the folders");
    };
    assert!(why.contains("incomplete"), "{why}");
    all_kept(&state);
}

/// The scan sees this process's own fd of the lock it holds; that is no use by another.
#[test]
fn its_own_lock_is_not_a_use() {
    let (_d, state) = state();
    old_data(&state);
    let lock = state.join("team").join(LOCK_NAME);
    let seen = move || InUse {
        complete: true,
        paths: vec![lock.canonicalize().unwrap()],
        ..InUse::default()
    };
    assert_eq!(remove_team(&state, seen), removed(&["team", "ai-run-log"]));
}

/// The locks a pass takes are close-on-exec: a child forked while the pass holds the team lock
/// (a terminal or git started meanwhile by another thread) keeps a copy only until it runs its
/// program. The program runs 6 s, well past the 2 s [`let_go`] waits, so a lock fd that a child
/// kept past its exec fails here.
#[test]
fn a_child_forked_during_a_pass_lets_its_lock_go_at_its_exec() {
    let (_d, state) = state();
    old_data(&state);
    let lock = state.join("team").join(LOCK_NAME);
    let mut child = None;
    let scan = || {
        child = Some(child_paused_before_exec_of(
            Duration::from_millis(500),
            &["/bin/sleep", "6"],
        ));
        InUse {
            complete: true,
            paths: vec![state.join("team/runs/r1")],
            ..InUse::default()
        }
    };
    kept_in_use(remove_team(&state, scan));
    assert!(
        !flock_free(&lock),
        "the child forked meanwhile holds a copy"
    );
    let_go(std::slice::from_ref(&lock));
    all_kept(&state);
    child.unwrap().join().unwrap();
}

/// With the real /proc: a live process working inside a snapshot keeps it.
#[test]
fn a_live_process_working_in_a_snapshot_keeps_everything() {
    let (_d, state) = state();
    old_data(&state);
    let child = Command::new("sleep")
        .arg("60")
        .current_dir(state.join("team/snap/0123abcd"))
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let live = Live(child);
    let mut forked = None;
    let scan = || {
        let seen = real_scan_of(pid);
        // A terminal another thread starts while the pass holds the team lock.
        forked = Some(child_paused_before_exec(FORK_PAUSE));
        seen
    };
    kept_in_use(remove_team(&state, scan));
    all_kept(&state);
    drop(live);
    let_go(&[state.join("team").join(LOCK_NAME)]);
    assert!(matches!(remove_team(&state, unused), Outcome::Removed(_)));
    forked.unwrap().join().unwrap();
}

/// With the real /proc: a live process naming a snapshot as `--plugin-dir`.
#[test]
fn a_live_process_started_with_a_snapshot_keeps_everything() {
    let (_d, state) = state();
    old_data(&state);
    let snap = state.join("team/snap/0123abcd");
    // The shell itself waits (a builtin read on a pipe, no child of its own), so killing it
    // leaves nothing running.
    let child = Command::new("sh")
        .arg("-c")
        .arg("read x")
        .arg("sh")
        .arg(format!("--plugin-dir={}", snap.display()))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let live = Live(child);
    kept_in_use(remove_team(&state, || real_scan_of(pid)));
    all_kept(&state);
    drop(live);
}

/// Another window starting at the same time removed a folder first; that counts as removed by
/// it, not as a failure here.
#[test]
fn a_folder_another_window_removed_meanwhile_is_no_failure() {
    let (_d, state) = state();
    old_data(&state);
    let other = state.join("ai-run-log");
    let seen = move || {
        std::fs::remove_dir_all(&other).unwrap();
        unused()
    };
    assert_eq!(remove_team(&state, seen), removed(&["team"]));
    assert!(!state.join("ai-run-log").exists());
}

/// An older window starts a tab while the removal empties the folder: it makes a new `team`
/// with its own lock and snapshot, which survives; the moved-aside one goes.
#[test]
fn a_window_starting_a_tab_during_the_removal_keeps_its_new_folder() {
    let (_d, state) = state();
    old_data(&state);
    let held = std::cell::RefCell::new(None);
    let writer = || {
        assert_eq!(
            aside_names(&state, &TEAM).unwrap().len(),
            2,
            "both folders are moved aside before anything is emptied"
        );
        let snap = state.join("team/snap/fedcba98/skills");
        std::fs::create_dir_all(&snap).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(state.join("team").join(LOCK_NAME))
            .unwrap();
        rustix::fs::flock(&lock, FlockOperation::NonBlockingLockShared).unwrap();
        *held.borrow_mut() = Some(lock);
        std::fs::write(snap.join("SKILL.md"), "new").unwrap();
        std::fs::create_dir(state.join("ai-run-log")).unwrap();
        std::fs::write(state.join("ai-run-log/events.jsonl"), "{}\n").unwrap();
    };

    assert_eq!(
        remove_team_with(&state, unused, writer),
        removed(&["team", "ai-run-log"])
    );
    assert_eq!(
        std::fs::read_to_string(state.join("team/snap/fedcba98/skills/SKILL.md")).unwrap(),
        "new"
    );
    assert!(state.join("team").join(LOCK_NAME).is_file());
    assert!(state.join("ai-run-log/events.jsonl").is_file());
    assert!(!state.join("team/runs").exists(), "the old content is gone");
    assert_eq!(aside_names(&state, &TEAM).unwrap(), Vec::<String>::new());
    drop(held);
}

/// A quit between the move aside and the end of the drain leaves an aside folder; the next
/// start removes it, and only names of that exact form.
#[test]
fn an_aside_folder_a_quit_left_is_removed_at_the_next_start() {
    let (_d, state) = state();
    std::fs::create_dir_all(state.join("team.removing-41-00ff/snap/x")).unwrap();
    std::fs::write(state.join("team.removing-41-00ff/snap/x/f"), "x").unwrap();
    std::fs::create_dir(state.join("ai-run-log.removing-41-0a")).unwrap();
    std::fs::create_dir(state.join("team.removing")).unwrap();
    std::fs::create_dir(state.join("teamwork.removing-1-1")).unwrap();

    assert_eq!(
        remove_team(&state, unused),
        removed(&["ai-run-log.removing-41-0a", "team.removing-41-00ff"])
    );
    assert!(!state.join("team.removing-41-00ff").exists());
    assert!(!state.join("ai-run-log.removing-41-0a").exists());
    assert!(state.join("team.removing").is_dir());
    assert!(state.join("teamwork.removing-1-1").is_dir());
    assert_eq!(remove_team(&state, never_scanned), Outcome::Nothing);
}

#[test]
fn an_aside_folder_in_use_is_kept() {
    let (_d, state) = state();
    let aside = state.join("team.removing-41-00ff");
    std::fs::create_dir_all(aside.join("snap/x")).unwrap();
    let seen = InUse {
        complete: true,
        paths: vec![aside.join("snap/x")],
        ..InUse::default()
    };
    kept_in_use(remove_team(&state, || seen));
    assert!(aside.join("snap/x").is_dir());
}

#[test]
fn a_linked_aside_folder_is_refused() {
    let (d, state) = state();
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep"), "x").unwrap();
    symlink(&elsewhere, state.join("team.removing-41-00ff")).unwrap();
    let Outcome::Failed(why) = remove_team(&state, never_scanned) else {
        panic!("a linked aside folder must be refused");
    };
    assert!(why.contains("link"), "{why}");
    assert!(elsewhere.join("keep").is_file());
}

#[test]
fn never_follows_a_linked_team_folder_and_tries_at_the_next_start() {
    let (d, state) = state();
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep"), "x").unwrap();
    symlink(&elsewhere, state.join("team")).unwrap();
    std::fs::create_dir(state.join("ai-run-log")).unwrap();

    let Outcome::Failed(why) = remove_team(&state, unused) else {
        panic!("a linked folder must be refused");
    };
    assert!(why.contains("link"), "{why}");
    assert!(elsewhere.join("keep").is_file(), "the link's target stays");
    assert!(
        std::fs::symlink_metadata(state.join("team"))
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link stays"
    );

    // The next start, once the link is gone, has nothing left to do.
    std::fs::remove_file(state.join("team")).unwrap();
    assert_eq!(remove_team(&state, never_scanned), Outcome::Nothing);
    assert!(elsewhere.join("keep").is_file());
}

#[test]
fn never_follows_a_link_inside_the_team_folder() {
    let (d, state) = state();
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep"), "x").unwrap();
    std::fs::create_dir_all(state.join("team/snap")).unwrap();
    symlink(&elsewhere, state.join("team/snap/link")).unwrap();

    assert_eq!(remove_team(&state, unused), removed(&["team"]));
    assert!(elsewhere.join("keep").is_file());
}

#[test]
fn a_linked_lock_file_is_refused() {
    let (d, state) = state();
    old_data(&state);
    let elsewhere = d.path().join("elsewhere");
    std::fs::write(&elsewhere, "x").unwrap();
    symlink(&elsewhere, state.join("team").join(LOCK_NAME)).unwrap();
    assert!(matches!(
        remove_team(&state, never_scanned),
        Outcome::Failed(_)
    ));
    all_kept(&state);
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "x");
}

#[test]
fn refuses_a_linked_state_folder() {
    let (d, state) = state();
    old_data(&state);
    let link = d.path().join("state-link");
    symlink(&state, &link).unwrap();
    assert!(matches!(
        remove_team(&link, never_scanned),
        Outcome::Failed(_)
    ));
    all_kept(&state);
}

#[test]
fn a_linked_state_folder_without_team_data_is_silent() {
    let (d, state) = state();
    let link = d.path().join("state-link");
    symlink(&state, &link).unwrap();
    assert_eq!(remove_team(&link, never_scanned), Outcome::Nothing);
}

#[test]
fn no_state_folder_is_nothing_to_do() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(
        remove_team(&d.path().join("missing"), never_scanned),
        Outcome::Nothing
    );
    assert!(!d.path().join("missing").exists());
}

// ---------------------------------------------------------------------------------------------
// AI tools data

const STEM: &str = "4242-1-0123456789abcdef0123456789abcdef";

/// The history folder outside the state folder that account links point into (the user's own
/// `~/.claude/projects`), with one conversation in it.
fn history(d: &Path) -> PathBuf {
    let h = d.join("home/.claude/projects");
    std::fs::create_dir_all(h.join("-w")).unwrap();
    std::fs::write(h.join("-w/conv.jsonl"), "{}\n").unwrap();
    h
}

/// Everything the AI panel of older versions wrote in the state folder: two accounts (each
/// with a lock file and a link into `history`), the per-run files, the records and their
/// locks and temp files, the change store and the login data.
fn ai_data(state: &Path, history: &Path) {
    for name in ["work", "home"] {
        let acc = state.join("accounts").join(name);
        std::fs::create_dir_all(&acc).unwrap();
        std::fs::write(acc.join(".credentials.json"), "{}").unwrap();
        symlink(history, acc.join("projects")).unwrap();
        std::fs::write(state.join("accounts").join(format!(".{name}.lock")), "").unwrap();
    }
    std::fs::set_permissions(
        state.join("accounts"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let usage = state.join("ai-usage");
    std::fs::create_dir(&usage).unwrap();
    for ext in ["json", "report", "roots"] {
        std::fs::write(usage.join(format!("{STEM}.{ext}")), "x").unwrap();
    }
    std::fs::write(state.join("ai-accounts"), "work claude\nhome claude\n").unwrap();
    std::fs::write(state.join("ai-accounts.lock"), "").unwrap();
    std::fs::write(state.join(".ai-accounts.77.tmp"), "").unwrap();
    std::fs::write(state.join("ai-account-state"), "{}").unwrap();
    std::fs::write(state.join("ai-account-state.lock"), "").unwrap();
    std::fs::write(state.join("ai-account-state.tmp77"), "").unwrap();
    std::fs::create_dir_all(state.join("ai/handoff")).unwrap();
    std::fs::write(state.join("ai/index"), "vr-ide-ai-changes 1\n").unwrap();
    std::fs::create_dir_all(state.join("ai/.new-1-2-0011")).unwrap();
    std::fs::create_dir_all(state.join("ai-login/bin")).unwrap();
    std::fs::write(state.join("ai-login/bin/vr-ide-login.claude.work"), "").unwrap();
}

/// vr-ide's own files that are not AI tools data, with names close to it.
fn own_files(state: &Path) {
    std::fs::create_dir(state.join("recovery")).unwrap();
    std::fs::write(state.join("session.toml"), "x").unwrap();
    std::fs::write(state.join("ai-notes"), "mine").unwrap();
    std::fs::create_dir(state.join("aix")).unwrap();
    std::fs::create_dir(state.join("cleanup")).unwrap();
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

/// [`leftovers::remove`] with no older window running (the real check reads `/proc`, where a
/// vr-ide of the host could hold the fixtures' pid).
fn rm(state: &Path, scan: impl FnOnce() -> InUse) -> Report {
    leftovers::remove_with(state, scan, |_| false, || {})
}

const ALL_FOUND: [&str; 11] = [
    ".ai-accounts.77.tmp",
    "accounts",
    "ai",
    "ai-account-state",
    "ai-account-state.lock",
    "ai-account-state.tmp77",
    "ai-accounts",
    "ai-accounts.lock",
    "ai-login",
    "ai-usage",
    "ai-usage.removing-9-ff",
];

#[test]
fn found_names_exactly_the_ai_tools_data() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    own_files(&state);
    old_data(&state);
    std::fs::create_dir(state.join("ai-usage.removing-9-ff")).unwrap();
    std::fs::create_dir(state.join("ai-usage.removing")).unwrap();
    std::fs::write(state.join(".ai-accounts.tmp"), "").unwrap();
    std::fs::write(state.join("ai-account-state.tmpx"), "").unwrap();
    assert_eq!(leftovers::found(&state), names(&ALL_FOUND));
}

#[test]
fn found_nothing_in_a_fresh_missing_or_linked_state_folder() {
    let (d, state) = state();
    own_files(&state);
    assert!(leftovers::found(&state).is_empty());
    assert!(leftovers::found(&d.path().join("missing")).is_empty());
    ai_data(&state, &history(d.path()));
    let link = d.path().join("state-link");
    symlink(&state, &link).unwrap();
    assert!(leftovers::found(&link).is_empty(), "never through a link");
    assert_eq!(rm(&link, never_scanned).removed, Vec::<String>::new());
    assert!(state.join("accounts/work/.credentials.json").is_file());
}

/// AC-3 Yes: every leftover goes, vr-ide's own files and the user's history stay.
#[test]
fn remove_takes_every_leftover_and_keeps_the_rest() {
    let (d, state) = state();
    let history = history(d.path());
    ai_data(&state, &history);
    own_files(&state);
    std::fs::create_dir_all(state.join("ai-login.removing-3-1/x")).unwrap();

    let report = rm(&state, unused);
    assert_eq!(report.failed, Vec::<String>::new());
    assert_eq!(report.skipped, Vec::<(String, String)>::new());
    let mut got = report.removed.clone();
    got.sort();
    let mut want = names(&ALL_FOUND);
    want.retain(|n| n != "ai-usage.removing-9-ff");
    want.push("ai-login.removing-3-1".into());
    want.sort();
    assert_eq!(got, want);
    assert!(leftovers::found(&state).is_empty());
    for own in ["recovery", "session.toml", "ai-notes", "aix", "cleanup"] {
        assert!(state.join(own).exists(), "{own} stays");
    }
    assert!(history.join("-w/conv.jsonl").is_file(), "the history stays");
    assert!(aside_names(&state, &leftovers::DIRS).unwrap().is_empty());
}

/// The `projects` link inside an account folder is unlinked, never followed: its target, the
/// user's own history, survives; in the one-account path too.
#[test]
fn a_link_inside_an_account_folder_is_never_followed() {
    for one_in_use in [false, true] {
        let (d, state) = state();
        let history = history(d.path());
        ai_data(&state, &history);
        let _held = one_in_use.then(|| hold(&state.join("accounts/.home.lock")));
        let report = rm(&state, unused);
        assert_eq!(report.failed, Vec::<String>::new(), "{one_in_use}");
        assert!(!state.join("accounts/work").exists());
        assert!(history.join("-w/conv.jsonl").is_file(), "{one_in_use}");
        assert!(history.is_dir());
    }
}

/// A top-level leftover that is a link is refused: the link and its target stay.
#[test]
fn a_linked_leftover_is_refused_and_its_target_stays() {
    let (d, state) = state();
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep"), "x").unwrap();
    symlink(&elsewhere, state.join("ai")).unwrap();
    let file = d.path().join("file");
    std::fs::write(&file, "x").unwrap();
    symlink(&file, state.join("ai-account-state")).unwrap();

    let report = rm(&state, never_scanned);
    assert_eq!(report.refused.len(), 2, "{report:?}");
    assert!(
        report.refused.iter().all(|f| f.contains("link")),
        "{report:?}"
    );
    assert_eq!(report.failed, Vec::<String>::new());
    assert!(elsewhere.join("keep").is_file());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
    assert!(std::fs::symlink_metadata(state.join("ai")).is_ok());
}

/// A listed name `remove` refuses (a link, a file where a folder belongs, a folder where a
/// file belongs, a linked lock and the data it guards) is never found: nothing is asked for
/// it, and after Remove a later start neither tries it nor warns about it again. The Yes
/// report says it once, as a warning.
#[test]
fn a_refused_entry_is_said_once_and_never_asked_about() {
    let (d, state) = state();
    let file = d.path().join("file");
    std::fs::write(&file, "x").unwrap();
    symlink(d.path(), state.join("ai")).unwrap();
    std::fs::write(state.join("ai-usage"), "a file").unwrap();
    std::fs::create_dir(state.join("ai-accounts")).unwrap();
    symlink(&file, state.join("ai-account-state.lock")).unwrap();
    std::fs::write(state.join("ai-account-state"), "{}").unwrap();

    assert_eq!(leftovers::found(&state), Vec::<String>::new());
    assert_eq!(
        answers_of(&state, Some("i-a"), never_scanned),
        vec![Answer::Team(Outcome::Nothing)],
        "nothing asked"
    );
    write_decision(&state, &Decision::Remove(leftovers::kinds_id())).unwrap();
    assert_eq!(
        answers_of(&state, Some("i-a"), never_scanned),
        vec![Answer::Team(Outcome::Nothing)],
        "no pass, no warning at a later start"
    );

    let report = rm(&state, never_scanned);
    assert_eq!(report.refused.len(), 5, "{report:?}");
    assert!(report.removed.is_empty() && report.failed.is_empty());
    assert!(
        state.join("ai-account-state").is_file(),
        "kept without its lock"
    );
    let d2 = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d2.path());
    let before = app.notices.len();
    assert!(notify(
        &mut app,
        &state,
        &Answer::Ai {
            report: report.clone(),
            asked: true
        }
    ));
    assert_eq!(app.notices.len(), before + 1);
    assert_eq!(app.notices.back().unwrap().level, NoticeLevel::Warning);
    assert!(!notify(
        &mut app,
        &state,
        &Answer::Ai {
            report,
            asked: false
        }
    ));
}

/// An open lock, as an older window holds it for a session of the account.
fn hold(path: &Path) -> File {
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .unwrap();
    rustix::fs::flock(&f, FlockOperation::NonBlockingLockShared).unwrap();
    f
}

/// AC-3: an account an older window still uses (its lock held) is skipped and said; the free
/// one goes, and the account records stay with the account in use.
#[test]
fn an_account_in_use_is_skipped_and_reported() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let held = hold(&state.join("accounts/.work.lock"));

    let mut child = None;
    let scan = || {
        // A terminal another thread starts while the pass and the older window hold locks.
        child = Some(child_paused_before_exec(FORK_PAUSE));
        unused()
    };
    let report = rm(&state, scan);
    assert_eq!(report.failed, Vec::<String>::new());
    assert!(
        report
            .skipped
            .contains(&("accounts/work".into(), "its account is in use".into())),
        "{report:?}"
    );
    assert!(report.removed.contains(&"accounts/home".to_string()));
    assert!(!report.removed.contains(&ACCOUNTS.to_string()));
    assert!(state.join("accounts/work/.credentials.json").is_file());
    assert!(state.join("accounts/.work.lock").is_file());
    assert!(!state.join("accounts/home").exists());
    assert!(!state.join("accounts/.home.lock").exists());
    for kept in [
        "ai-accounts",
        "ai-accounts.lock",
        "ai-account-state",
        ".ai-accounts.77.tmp",
    ] {
        assert!(
            state.join(kept).exists(),
            "{kept} stays with the account in use"
        );
        assert!(report.skipped.iter().any(|(n, _)| n == kept), "{kept}");
    }
    assert!(!state.join("ai-usage").exists(), "unrelated folders go");

    // Once the older window let go, a later pass takes the rest.
    drop(held);
    let_go(&[
        state.join("accounts/.work.lock"),
        state.join("ai-accounts.lock"),
        state.join("ai-account-state.lock"),
    ]);
    let report = rm(&state, unused);
    assert_eq!(report.skipped, Vec::<(String, String)>::new());
    assert!(report.removed.contains(&ACCOUNTS.to_string()), "{report:?}");
    assert!(leftovers::found(&state).is_empty());
    child.unwrap().join().unwrap();
}

/// An account folder a live process uses (its cwd or an open file) is skipped as well.
#[test]
fn an_account_folder_in_use_by_a_process_is_skipped() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let seen = InUse {
        complete: true,
        paths: vec![state.join("accounts/home/.credentials.json")],
        ..InUse::default()
    };
    let report = rm(&state, || seen);
    assert!(
        report
            .skipped
            .iter()
            .any(|(n, why)| n == "accounts/home" && why.contains("in use")),
        "{report:?}"
    );
    assert!(state.join("accounts/home/.credentials.json").is_file());
    assert!(!state.join("accounts/work").exists());
}

/// AC-3: a live claude started by an older window names `--settings <state>/ai-usage/…`: the
/// per-run folder is skipped and said, the rest goes.
#[test]
fn ai_usage_is_skipped_while_a_live_argv_names_it() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let settings = state.join(format!("ai-usage/{STEM}.json"));
    let seen = InUse {
        complete: true,
        cmdlines: vec![vec![
            OsString::from("claude"),
            OsString::from("--settings"),
            settings.clone().into_os_string(),
        ]],
        ..InUse::default()
    };
    let report = rm(&state, || seen);
    assert!(
        report
            .skipped
            .iter()
            .any(|(n, why)| n == "ai-usage" && why.contains("in use")),
        "{report:?}"
    );
    assert!(settings.is_file());
    assert!(!state.join("accounts").exists());
    assert!(!state.join("ai").exists());
}

/// The same with the real /proc: a live process whose arguments name the settings file.
#[test]
fn ai_usage_is_skipped_while_a_live_process_names_it() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let settings = state.join(format!("ai-usage/{STEM}.json"));
    // The shell itself waits (a builtin read on a pipe, no child of its own).
    let child = Command::new("sh")
        .arg("-c")
        .arg("read x")
        .arg("sh")
        .arg("--settings")
        .arg(&settings)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let live = Live(child);
    let report = rm(&state, || real_scan_of(pid));
    assert!(
        report.skipped.iter().any(|(n, _)| n == "ai-usage"),
        "{report:?}"
    );
    assert!(settings.is_file());
    drop(live);
    let report = rm(&state, unused);
    assert_eq!(report.removed, names(&["ai-usage"]));
    assert!(!state.join("ai-usage").exists());
}

#[test]
fn an_incomplete_scan_removes_no_ai_tools_data() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let seen = InUse {
        unread: vec!["no answer within 2s".into()],
        ..InUse::default()
    };
    let report = rm(&state, || seen);
    assert!(report.removed.is_empty(), "{report:?}");
    assert!(!report.skipped.is_empty());
    let mut kept = leftovers::found(&state);
    kept.sort();
    assert_eq!(kept, {
        let mut all = names(&ALL_FOUND);
        all.retain(|n| n != "ai-usage.removing-9-ff");
        all
    });
}

/// A held record lock (an older window writing the account record) keeps the record and its
/// lock.
#[test]
fn a_held_record_lock_keeps_the_record() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let held = hold(&state.join("ai-account-state.lock"));
    let report = rm(&state, unused);
    assert!(state.join("ai-account-state").is_file());
    assert!(
        report
            .skipped
            .contains(&("ai-account-state".into(), "its lock is held".into())),
        "{report:?}"
    );
    assert!(!state.join("ai-accounts").exists());
    drop(held);
}

/// No leftover: the scan is never read and nothing is reported.
#[test]
fn nothing_to_remove_never_reads_proc() {
    let (_d, state) = state();
    own_files(&state);
    assert!(rm(&state, never_scanned).is_empty());
}

/// Whether another opener could take `path` shared right now (an older window starting a
/// session of the account, or writing the account record).
fn free_to_take(path: &Path) -> bool {
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .unwrap();
    rustix::fs::flock(&f, FlockOperation::NonBlockingLockShared).is_ok()
}

/// Every lock is held for the whole pass, also one whose file older versions had not made yet
/// (made 0600, never through a link), so no older window can start a session of an account,
/// or write the account record, while its data goes; the lock files this pass made go too.
#[test]
fn every_lock_is_held_during_the_removal_also_when_missing() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    for gone in [
        "accounts/.work.lock",
        "accounts/.home.lock",
        "ai-accounts.lock",
    ] {
        std::fs::remove_file(state.join(gone)).unwrap();
    }
    let checked_locks = std::cell::Cell::new(false);
    let scan = || {
        for lock in [
            "accounts/.work.lock",
            "accounts/.home.lock",
            "ai-accounts.lock",
        ] {
            let path = state.join(lock);
            let m = std::fs::symlink_metadata(&path).expect("made by the pass");
            assert!(m.file_type().is_file(), "{lock}");
            assert_eq!(m.permissions().mode() & 0o777, 0o600, "{lock}");
            assert!(!free_to_take(&path), "{lock} is held by the pass");
        }
        checked_locks.set(true);
        unused()
    };
    let report = rm(&state, scan);
    assert!(checked_locks.get());
    assert_eq!(report.failed, Vec::<String>::new());
    assert!(report.removed.contains(&ACCOUNTS.to_string()), "{report:?}");
    assert!(report.removed.contains(&"ai-accounts".to_string()));
    assert!(
        !report.removed.contains(&"ai-accounts.lock".to_string()),
        "a lock file the pass made is not reported"
    );
    assert!(!state.join("ai-accounts.lock").exists());
    assert!(leftovers::found(&state).is_empty());
}

/// An older window wrote a run's settings in `ai-usage/` but has not started that claude yet
/// (no process names the file): `ai-usage/` stays while the window that wrote it (the pid its
/// file names start with) runs; the rest goes, and a later pass takes it once that window
/// ended.
#[test]
fn ai_usage_is_skipped_while_the_window_that_wrote_it_runs() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    let report = leftovers::remove_with(&state, unused, |pid| pid == 4242, || {});
    assert!(
        report
            .skipped
            .contains(&("ai-usage".into(), leftovers::WINDOW_RUNNING.into())),
        "{report:?}"
    );
    assert!(state.join(format!("ai-usage/{STEM}.json")).is_file());
    assert!(!state.join("accounts").exists(), "the rest goes");
    let report = rm(&state, unused);
    assert_eq!(report.removed, names(&["ai-usage"]));
}

/// The same with the real /proc: a live process of this user named vr-ide is a window; this
/// process, an ended one and one of another name are not.
#[test]
fn a_live_vr_ide_process_is_a_window() {
    let (d, state) = state();
    std::fs::create_dir(d.path().join("bin")).unwrap();
    let bin = d.path().join("bin").join(leftovers::WINDOW_COMM);
    symlink("/bin/sh", &bin).unwrap();
    // The shell itself waits (a builtin read on a pipe, no child of its own).
    let child = Command::new(&bin)
        .arg("-c")
        .arg("read x")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let live = Live(child);
    let other = Command::new("sh")
        .arg("-c")
        .arg("read x")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let other_pid = other.id();
    let other = Live(other);
    assert!(leftovers::window_alive(pid));
    assert!(!leftovers::window_alive(other_pid));
    assert!(!leftovers::window_alive(std::process::id()));

    std::fs::create_dir(state.join("ai-usage")).unwrap();
    let file = state.join(format!(
        "ai-usage/{pid}-1-0123456789abcdef0123456789abcdef.json"
    ));
    std::fs::write(&file, "{}").unwrap();
    let report = leftovers::remove(&state, unused);
    assert!(
        report
            .skipped
            .contains(&("ai-usage".into(), leftovers::WINDOW_RUNNING.into())),
        "{report:?}"
    );
    assert!(file.is_file());
    drop(live);
    drop(other);
    assert!(!leftovers::window_alive(pid));
    assert_eq!(
        leftovers::remove(&state, unused).removed,
        names(&["ai-usage"])
    );
}

/// A vr-ide that newest.rs started through `execveat(fd, "", AT_EMPTY_PATH)` has the fd number
/// as `comm` on kernels before 6.14: its program's file name (also with the kernel's
/// ` (deleted)` mark once an install put another file at its path) or its argv0's file name
/// still shows it is a window; another program is not one. A fake `/proc` entry of this user.
#[test]
fn a_window_whose_comm_is_an_fd_number_is_still_a_window() {
    let d = tempfile::tempdir().unwrap();
    let proc = d.path();
    let pid = std::process::id().wrapping_add(1_000_000);
    let fake = |comm: &str, exe: &str, cmdline: &[u8]| {
        let dir = proc.join(pid.to_string());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
        symlink(exe, dir.join("exe")).unwrap();
        std::fs::write(dir.join("cmdline"), cmdline).unwrap();
    };
    let windows: [(&str, &str, &[u8], &str); 5] = [
        (
            "5",
            "/usr/bin/vr-ide (deleted)",
            b"/x/other\0",
            "program, deleted",
        ),
        ("5", "/usr/bin/vr-ide", b"sh\0", "program"),
        ("5", "/usr/bin/dash", b"vr-ide\0--x\0", "argv0"),
        (
            "5",
            "/usr/bin/dash",
            b"/w/.cargo/bin/vr-ide\0",
            "argv0 path",
        ),
        ("vr-ide", "/usr/bin/dash", b"sh\0", "comm"),
    ];
    for (comm, exe, cmdline, by) in windows {
        fake(comm, exe, cmdline);
        assert!(leftovers::window_alive_in(proc, pid), "by {by}");
    }
    let others: [(&str, &str, &[u8]); 3] = [
        ("5", "/usr/bin/dash", b"sh\0--vr-ide\0"),
        ("5", "/usr/bin/vr-ide-old", b"vr-ide-x\0"),
        ("sh", "/usr/bin/dash", b"\0"),
    ];
    for (comm, exe, cmdline) in others {
        fake(comm, exe, cmdline);
        assert!(
            !leftovers::window_alive_in(proc, pid),
            "{comm} {exe} {cmdline:?}"
        );
    }
    assert!(
        !leftovers::window_alive_in(proc, pid + 1),
        "no such process"
    );
}

/// An older window writes while the removal runs: it makes a new `ai-usage/` with a run's
/// settings and adds an account, after every folder is moved aside and before any is emptied.
/// What it made survives, the moved-aside data goes; with one account in use too (the
/// accounts go one by one and `accounts/` stays).
#[test]
fn an_older_window_writing_during_the_removal_keeps_what_it_made() {
    const NEW: &str = "5151-2-fedcba9876543210fedcba9876543210";
    for one_in_use in [false, true] {
        let (d, state) = state();
        ai_data(&state, &history(d.path()));
        let _held = one_in_use.then(|| hold(&state.join("accounts/.home.lock")));
        let writer = || {
            assert!(!state.join("ai-usage").exists(), "moved aside first");
            assert!(!state.join("accounts/work").exists(), "moved aside first");
            assert!(
                state.join("accounts").exists() == one_in_use,
                "the whole folder moves when no account is in use"
            );
            std::fs::create_dir(state.join("ai-usage")).unwrap();
            std::fs::write(state.join(format!("ai-usage/{NEW}.json")), "new").unwrap();
            std::fs::create_dir_all(state.join("accounts/new")).unwrap();
            std::fs::write(state.join("accounts/new/.credentials.json"), "new").unwrap();
        };
        let report = leftovers::remove_with(&state, unused, |_| false, writer);
        assert_eq!(report.failed, Vec::<String>::new(), "{one_in_use}");
        assert!(report.removed.contains(&"ai-usage".to_string()));
        let account = if one_in_use {
            "accounts/work"
        } else {
            ACCOUNTS
        };
        assert!(report.removed.contains(&account.to_string()), "{report:?}");
        assert_eq!(
            std::fs::read_to_string(state.join(format!("ai-usage/{NEW}.json"))).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(state.join("accounts/new/.credentials.json")).unwrap(),
            "new"
        );
        assert!(!state.join(format!("ai-usage/{STEM}.json")).exists());
        assert!(aside_names(&state, &leftovers::DIRS).unwrap().is_empty());
        assert!(
            aside_names(&state.join("accounts"), &["work"])
                .unwrap()
                .is_empty()
        );
    }
}

/// A quit between moving one account aside and emptying it leaves `accounts/<name>.removing-…`;
/// a later pass finds it and removes it, alone (another account in use) or with the folder.
#[test]
fn an_account_aside_folder_a_quit_left_is_removed() {
    const ASIDE: &str = "work.removing-41-00ff";
    for one_in_use in [false, true] {
        let (d, state) = state();
        ai_data(&state, &history(d.path()));
        std::fs::create_dir_all(state.join("accounts").join(ASIDE).join("x")).unwrap();
        std::fs::write(
            state
                .join("accounts")
                .join(ASIDE)
                .join("x/.credentials.json"),
            "{}",
        )
        .unwrap();
        let _held = one_in_use.then(|| hold(&state.join("accounts/.home.lock")));
        let report = rm(&state, unused);
        assert_eq!(report.failed, Vec::<String>::new(), "{one_in_use}");
        assert!(!state.join("accounts").join(ASIDE).exists(), "{one_in_use}");
        let gone = if one_in_use {
            format!("accounts/{ASIDE}")
        } else {
            ACCOUNTS.to_string()
        };
        assert!(report.removed.contains(&gone), "{report:?}");
        assert_eq!(state.join("accounts/home").is_dir(), one_in_use);
    }
}

// ---------------------------------------------------------------------------------------------
// The answer and what a start does with it

#[test]
fn the_answer_is_kept_and_read_back() {
    let (_d, state) = state();
    assert_eq!(read_decision(&state), Decision::Unknown);
    write_decision(&state, &Decision::Keep("1:2:3.000000004".into())).unwrap();
    assert_eq!(
        read_decision(&state),
        Decision::Keep("1:2:3.000000004".into())
    );
    let kinds = leftovers::kinds_id();
    write_decision(&state, &Decision::Remove(kinds.clone())).unwrap();
    assert_eq!(read_decision(&state), Decision::Remove(kinds));
    for unknown in ["maybe\n", "remove\n", "keep\n", ""] {
        std::fs::write(state.join(DECISION_FILE), unknown).unwrap();
        assert_eq!(read_decision(&state), Decision::Unknown, "{unknown:?}");
    }
}

#[test]
fn a_linked_answer_file_is_not_read() {
    let (d, state) = state();
    let elsewhere = d.path().join("elsewhere");
    std::fs::write(&elsewhere, "remove\n").unwrap();
    symlink(&elsewhere, state.join(DECISION_FILE)).unwrap();
    assert_eq!(read_decision(&state), Decision::Unknown);
}

/// AC-3 No: Keep counts for this install only (another install, or none readable, asks);
/// Remove counts for good for the kinds it was given for; nothing found asks nothing whatever
/// the answer.
#[test]
fn the_step_follows_the_answer_and_the_install() {
    let found = names(&["ai-usage"]);
    let k = "k1";
    assert_eq!(
        step(&Decision::Unknown, Some("i-a"), k, found.clone()),
        Step::Ask(found.clone())
    );
    assert_eq!(
        step(&Decision::Keep("i-a".into()), Some("i-a"), k, found.clone()),
        Step::Nothing
    );
    assert_eq!(
        step(&Decision::Keep("i-a".into()), Some("i-b"), k, found.clone()),
        Step::Ask(found.clone())
    );
    assert_eq!(
        step(&Decision::Keep("i-a".into()), None, k, found.clone()),
        Step::Ask(found.clone())
    );
    assert_eq!(
        step(&Decision::Remove(k.into()), Some("i-a"), k, found.clone()),
        Step::Remove
    );
    for d in [
        Decision::Unknown,
        Decision::Remove(k.into()),
        Decision::Keep("i-a".into()),
    ] {
        assert_eq!(step(&d, Some("i-a"), k, Vec::new()), Step::Nothing);
    }
}

/// A Remove given for other kinds of data (a build that removes a kind the user never agreed
/// to) counts as no answer: the user is asked, nothing is removed unasked.
#[test]
fn a_remove_given_for_other_kinds_asks_again() {
    let found = names(&["ai-usage"]);
    assert_eq!(
        step(
            &Decision::Remove("k0".into()),
            Some("i-a"),
            "k1",
            found.clone()
        ),
        Step::Ask(found)
    );
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    write_decision(&state, &Decision::Remove("0000000000000000".into())).unwrap();
    assert!(matches!(
        answers_of(&state, Some("i-a"), never_scanned).last(),
        Some(Answer::Ask(_))
    ));
    assert!(
        state.join("accounts/work").is_dir(),
        "nothing removed unasked"
    );
    let id = leftovers::kinds_id();
    assert_eq!(id.len(), 16, "{id}");
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
    assert_eq!(id, leftovers::kinds_id(), "stable");
}

/// The install identity is that of the running binary, stable while it runs, and another file
/// at the same path (what each build and install writes) is another install.
#[test]
fn keep_holds_until_another_build_or_install_runs() {
    let id = install_id().expect("the running binary is readable");
    assert_eq!(install_id().as_deref(), Some(id.as_str()));

    let d = tempfile::tempdir().unwrap();
    let bin = d.path().join("vr-ide");
    std::fs::write(&bin, "build 1").unwrap();
    let first = install_id_of(&bin).unwrap();
    assert_eq!(install_id_of(&bin).as_deref(), Some(first.as_str()));
    let next = d.path().join("vr-ide.new");
    std::fs::write(&next, "build 1").unwrap();
    std::fs::rename(&next, &bin).unwrap();
    let second = install_id_of(&bin).unwrap();
    assert_ne!(
        first, second,
        "the same bytes installed again are another install"
    );
    assert_eq!(install_id_of(&d.path().join("missing")), None);

    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    write_decision(&state, &Decision::Keep(first.clone())).unwrap();
    assert_eq!(
        answers_of(&state, Some(first.as_str()), never_scanned),
        vec![Answer::Team(Outcome::Nothing)]
    );
    assert!(matches!(
        answers_of(&state, Some(second.as_str()), never_scanned).last(),
        Some(Answer::Ask(_))
    ));
}

fn answers_of(state: &Path, install: Option<&str>, scan: impl Fn() -> InUse) -> Vec<Answer> {
    let mut out = Vec::new();
    at_start(state, install, scan, |_| false, |a| out.push(a));
    out
}

/// A start with both kinds: the team data goes without asking (that pass is unchanged), the
/// AI tools data is asked about; after Keep for this install the start asks nothing, the next
/// install asks.
#[test]
fn a_start_removes_team_data_and_asks_about_ai_tools_data() {
    let (d, state) = state();
    old_data(&state);
    ai_data(&state, &history(d.path()));
    let got = answers_of(&state, Some("i-a"), unused);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0], Answer::Team(removed(&["team", "ai-run-log"])));
    let Answer::Ask(found) = &got[1] else {
        panic!("{got:?}");
    };
    assert!(found.contains(&"accounts".to_string()), "{found:?}");
    assert!(
        state.join("accounts/work").is_dir(),
        "nothing removed unasked"
    );

    write_decision(&state, &Decision::Keep("i-a".into())).unwrap();
    assert_eq!(
        answers_of(&state, Some("i-a"), never_scanned),
        vec![Answer::Team(Outcome::Nothing)]
    );
    assert!(matches!(
        answers_of(&state, Some("i-b"), never_scanned).last(),
        Some(Answer::Ask(_))
    ));
    assert!(state.join("accounts/work").is_dir());
}

/// After Remove, a later start removes what was skipped, without asking; its skips are logged
/// only.
#[test]
fn after_remove_a_later_start_takes_the_rest_without_asking() {
    let (d, state) = state();
    ai_data(&state, &history(d.path()));
    write_decision(&state, &Decision::Remove(leftovers::kinds_id())).unwrap();
    let got = answers_of(&state, Some("i-a"), unused);
    let Some(Answer::Ai { report, asked }) = got.last() else {
        panic!("{got:?}");
    };
    assert!(!asked);
    assert!(
        report.removed.contains(&"accounts".to_string()),
        "{report:?}"
    );
    assert!(leftovers::found(&state).is_empty());
}

fn pending(state: &Path, answers: Vec<Answer>) -> Pending {
    let (tx, rx) = mpsc::channel();
    for a in answers {
        tx.send(a).unwrap();
    }
    Pending {
        state: state.to_path_buf(),
        rx: Some(rx),
        ask: None,
    }
}

/// The team notice comes once and only for a removal or a failure; a kept or empty answer
/// shows nothing; a thread still running shows nothing yet.
#[test]
fn the_team_notice_comes_once_and_only_for_a_removal_or_a_failure() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    let s = Path::new("/s");
    let before = app.notices.len();
    for quiet in [Outcome::Nothing, Outcome::Kept("in use".into())] {
        app.legacy = Some(pending(s, vec![Answer::Team(quiet)]));
        assert!(!tick(&mut app));
        assert!(app.legacy.is_none());
    }
    assert_eq!(app.notices.len(), before);

    app.legacy = Some(pending(s, vec![Answer::Team(removed(&["team"]))]));
    assert!(tick(&mut app));
    assert!(!tick(&mut app), "once");
    assert_eq!(app.notices.len(), before + 1);
    assert!(
        app.notices.iter().any(|n| n.text.contains("/s/team")),
        "the removed path is named"
    );

    let (_tx, rx) = mpsc::channel();
    app.legacy = Some(Pending {
        state: s.to_path_buf(),
        rx: Some(rx),
        ask: None,
    });
    assert!(!tick(&mut app));
    assert!(app.legacy.is_some());
}

/// The question waits while another dialog is open, opens once it is free, Keep selected;
/// Keep is kept for this version and asks nothing more.
#[test]
fn the_question_waits_for_a_free_moment_and_keep_is_remembered() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    let (_s, state) = state();
    app.open_dialog(
        DialogWidget::Confirm(ConfirmDialog::new("other", "m", &["Ok"])),
        DialogAction::GotoLine,
    );
    app.legacy = Some(pending(&state, vec![Answer::Ask(names(&["ai-usage"]))]));
    assert!(!tick(&mut app));
    assert!(matches!(
        app.dialog.as_ref().map(|d| &d.action),
        Some(DialogAction::GotoLine)
    ));
    assert!(app.legacy.is_some(), "the question is held");

    app.dialog = None;
    assert!(tick(&mut app));
    let Some(dialog) = app.dialog.take() else {
        panic!("the question is open");
    };
    let DialogAction::RemoveAiLeftovers(asked) = &dialog.action else {
        panic!("{:?}", dialog.action);
    };
    assert_eq!(asked, &state);
    let DialogWidget::Confirm(c) = &dialog.widget else {
        panic!("a confirm dialog");
    };
    assert_eq!(c.selected, 1, "Keep first");
    assert!(c.message.contains("ai-usage"), "{}", c.message);
    assert!(app.legacy.is_none());

    answer(&mut app, &state, 1);
    let install = install_id();
    assert_eq!(
        read_decision(&state),
        Decision::Keep(install.clone().unwrap())
    );
    assert!(app.legacy.is_none(), "Keep starts nothing");
    let kinds = leftovers::kinds_id();
    assert_eq!(
        step(
            &read_decision(&state),
            install.as_deref(),
            &kinds,
            names(&["ai-usage"])
        ),
        Step::Nothing
    );
}

/// Esc on the question keeps no answer: nothing is written, nothing starts, and the next start
/// asks again.
#[test]
fn esc_on_the_question_keeps_no_answer_and_the_next_start_asks() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    let (_s, state) = state();
    std::fs::create_dir(state.join("ai-usage")).unwrap();
    app.legacy = Some(pending(&state, vec![Answer::Ask(names(&["ai-usage"]))]));
    assert!(tick(&mut app));
    let dialog = app.dialog.take().expect("the question is open");
    assert!(matches!(dialog.action, DialogAction::RemoveAiLeftovers(_)));
    crate::commands::dialog::answer(&mut app, dialog, crate::ui::dialog::Outcome::Cancelled);

    assert_eq!(read_decision(&state), Decision::Unknown);
    assert!(std::fs::symlink_metadata(state.join(DECISION_FILE)).is_err());
    assert!(app.legacy.is_none(), "nothing starts");
    assert!(state.join("ai-usage").is_dir());
    assert_eq!(
        answers_of(&state, install_id().as_deref(), never_scanned),
        vec![
            Answer::Team(Outcome::Nothing),
            Answer::Ask(names(&["ai-usage"]))
        ]
    );
}

/// Remove is kept for good, for this build's kinds of data, and starts the removal thread.
#[test]
fn remove_is_remembered_and_starts_the_removal() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    let (_s, state) = state();
    answer(&mut app, &state, 0);
    assert_eq!(
        read_decision(&state),
        Decision::Remove(leftovers::kinds_id())
    );
    assert!(app.legacy.is_some(), "the removal runs");
}

/// A removal that failed in part gives a warning, after the user's Remove and at a later
/// start alike (the next start tries again); every text shown from the file system is made
/// safe, the error texts included.
#[test]
fn a_partial_failure_warns_and_every_shown_text_is_sanitized() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    let s = Path::new("/s");
    let report = Report {
        failed: vec!["/s/ai\x1b[2J: Permission denied".into()],
        ..Report::default()
    };
    for asked in [true, false] {
        let before = app.notices.len();
        assert!(notify(
            &mut app,
            s,
            &Answer::Ai {
                report: report.clone(),
                asked
            }
        ));
        assert_eq!(app.notices.len(), before + 1, "{asked}");
        let n = app.notices.back().unwrap();
        assert_eq!(n.level, NoticeLevel::Warning);
        assert!(n.text.contains("Permission denied"), "{}", n.text);
        assert!(!n.text.contains('\x1b'), "{:?}", n.text);
    }

    assert!(notify(
        &mut app,
        s,
        &Answer::Team(Outcome::Failed("/s/team\x1b[2J is a link".into()))
    ));
    let n = app.notices.back().unwrap();
    assert!(
        n.text.contains("is a link") && !n.text.contains('\x1b'),
        "{:?}",
        n.text
    );

    // The answer cannot be kept: the error names the state path, made safe.
    let bad = d.path().join("st\x1b[2Jate");
    std::fs::write(&bad, "a file").unwrap();
    let before = app.notices.len();
    answer(&mut app, &bad, 0);
    let n = app.notices.get(before).expect("a warning");
    assert_eq!(n.level, NoticeLevel::Warning);
    assert!(!n.text.contains('\x1b'), "{:?}", n.text);
}

/// What the user's Remove removed and skipped is said; a later start's skips are not.
#[test]
fn the_ai_notices_name_removed_and_skipped_paths() {
    let d = tempfile::tempdir().unwrap();
    let (mut app, _) = crate::app_tests::test_app(d.path());
    let s = Path::new("/s");
    let report = Report {
        removed: names(&["ai-usage"]),
        skipped: vec![("accounts/work".into(), "its account is in use".into())],
        ..Report::default()
    };
    let before = app.notices.len();
    assert!(notify(
        &mut app,
        s,
        &Answer::Ai {
            report: report.clone(),
            asked: true
        }
    ));
    assert_eq!(app.notices.len(), before + 2);
    assert!(app.notices.iter().any(|n| n.text.contains("/s/ai-usage")));
    assert!(
        app.notices
            .iter()
            .any(|n| n.text.contains("/s/accounts/work") && n.text.contains("in use"))
    );

    let quiet = Report {
        skipped: report.skipped.clone(),
        ..Report::default()
    };
    let before = app.notices.len();
    assert!(!notify(
        &mut app,
        s,
        &Answer::Ai {
            report: quiet,
            asked: false
        }
    ));
    assert_eq!(app.notices.len(), before);
}
