# Review MP-5 (commit 0c8a2131)

CHANGES_REQUESTED MP-5

Tools used: Skill, Bash, Write, SubagentHandback. No cargo command and no test run; one 4 s read probe of `/proc/self/pagemap`.

## Findings

### F1 [major] crates/vr-fs/src/place.rs:300-307 — SEC-MP-1, AC-8 (CWE-400): the local version hash reads without a limit
Data path: `/proc/self/fd/N` -> `DiskVersion::of_local` -> `hash_file` -> `hash_reader`, which reads to end of file. Only `read_capped`, after it, has a limit. The size check before it trusts `st_size`.
Scenario: a cloned repository holds the link `logo.png -> /proc/self/pagemap` (git stores links, and local links are followed). That is a regular file, mode 0400 and the user's own, with size 0. It passes `is_file` and `0 > max`, then the hash reads about 256 GiB. Measured here: 13.5 GiB in 4 s without hashing, data present just below the 256 GiB mark. So the tab loads for well over a minute instead of answering `TooLarge` within 1 s. Two such links fill both decode slots (SEC-MP-3), and no picture loads meanwhile.
Same cause, smaller: a file extended after the size check is hashed to its new end, up to five times. The notes list this as "left open".
Fix: read once from the open descriptor. For example, in vr-core: `DiskVersion::read_file(file: &File, max: u64) -> Result<(Vec<u8>, DiskVersion), DocError>`:
1. stamp from `file.metadata()`, then `is_racy`;
2. read at most `max + 1` bytes, over = `FileTooLarge`;
3. `content_hash(&bytes)`;
4. stamp again; if it differs, retry a bounded number of times from offset 0.

The version then belongs to exactly the returned bytes, and the file is read once instead of twice. This also fixes F2.
Proposed test, `crates/vr-fs/tests/place.rs` (the sparse-file case cannot catch this, its size is honest):
```rust
#[test]
fn local_read_media_stops_at_the_limit_of_a_file_that_hides_its_size() {
    let (_d, root) = local_tree();
    // A regular file of size 0 that holds gigabytes.
    std::os::unix::fs::symlink("/proc/self/pagemap", root.join("p.png")).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(LocalFs::new().read_media(&root.join("p.png"), 1 << 20, false));
    });
    let r = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("read past the limit");
    assert!(
        matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::FileTooLarge),
        "{:?}", r.map(|(b, _)| b.len())
    );
}
```

### F2 [minor] crates/vr-fs/src/place.rs:305-306 — the version depends on `/proc` and its errors name an internal path
Scenario: `/proc` is not mounted (a chroot). `DiskStamp::of` gets `NotFound`, and `of_local` returns the version "absent" without an error, together with good bytes. It never equals `seen(path)`, so a caller that compares them sees a change every time. `held_dir` (document.rs) and the server's `reopen` both have a fallback for this. Also, a file made unreadable between open and hash gives `PermissionDenied("/proc/self/fd/9")` as message text.
Fix: covered by F1's fix; map errors with the caller's path.

### F3 [minor] crates/vr-core/src/regular.rs:12-30 — BASE-16: third copy of the same guard
`vr_search::project::open_regular` (project.rs:138, with its own `not_regular`) and `hash_file` (document.rs:923) hold the same stat, non-blocking open and fstat. vr-search depends on vr-core. The notes' Reuse table names only `hash_file`.
Scenario: a later hardening of one copy misses the others.
Fix: let both call `vr_core::open_regular` (vr-search takes the length from `file.metadata()`), or have the leader record it as a follow-up task, since neither file is in MP-5's list.

### F4 [minor] crates/vr-fs/src/conformance.rs `read_media_refuses_what_is_not_a_file` — a blocking open hangs the suite instead of failing it
Scenario: `LocalFs::read_media` goes back to a plain open. The call on `pipe.png` never returns, so the `PATIENCE` assert after it is never reached and CI ends at its 60 min job limit. The notes say this test goes red.
Fix: run the calls in `std::thread::scope` with a channel and `recv_timeout(PATIENCE)`; on timeout open the FIFO for writing (non-blocking) to release the thread, then panic. Or correct the notes: only the vr-core test has a watchdog.

## Checked, no defect
- FIFO, socket, folder, device: refused before the open and again on the descriptor; no wait.
- Path replaced after the open: size, version and bytes come from one inode. A write between version and bytes leaves an older `Seen`, so the next compare shows a change.
- Server: `min(max, MAX_FILE)` on the request, capped again by the helper and the session; the token must match the bytes. No protocol change.
- The remembered yes: same set and key (link path, session) as `open_doc`. It also lets a later text open or reload of that path through without a question, and it follows the link if it is pointed elsewhere, exactly as for documents today. Writes stay refused. Other paths are not widened.
- `set_token` is not called; the open document's version stays.
- Error kinds: `FileTooLarge`, `InvalidInput`, `IsADirectory` (server folder), `NotFound` and `DocError::PermissionDenied` are distinct. `OutsideRoot` is an `Io` error of kind `PermissionDenied`: callers must ask `doc_failure` before looking at the kind.
- `Seen` equality ignores the racy flag, so the equality asserts are not time dependent. No test needs root; `/dev/zero` is already used by existing tests.

## Files read
| File | State |
|---|---|
| crates/vr-core/src/lib.rs | read |
| crates/vr-core/src/regular.rs | read |
| crates/vr-fs/src/conformance.rs | read |
| crates/vr-fs/src/place.rs | read |
| crates/vr-fs/tests/place.rs | read |
| crates/vr-remote/src/fs.rs | read |
| crates/vr-remote/tests/fs_conformance.rs | read |

## Rule check MP-5
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | seven files, all for this read; `read_bytes` only moved its tail into `read_capped` |
| BASE-2 | pass | signatures of `open_regular` and both `read_media` match contract items 3 and 4; the unlimited hash is filed under SEC-MP-1 |
| BASE-3 | pass | no red run (batch mode), reasoned per test in the notes; gaps in F1 and F4 |
| BASE-6 | pass | `rule-checks.sh comments MP-5`: only `other` lines for these files; read, English, at most 3 lines, no history |
| BASE-8 | pass | no manifest or lockfile in the commit |
| BASE-9 | fail | F1: `st_size` of an untrusted path is believed before an unlimited read; place check in `PlaceFs::read_media` is right |
| BASE-16 | fail | F3 (minor): vr-search project.rs:138 already had this helper |
| BASE-32 | pass | D-MP-7 followed: new trait method, `read_bytes` unchanged in behavior |
| BASE-56 | pass | no option, trait or cache beyond the contract |
| AC-8 | fail | F1: a linked file can keep the tab loading for over a minute |
| AC-10 (read part) | pass | vr-remote fs.rs `read_media` -> `read_max` with `min(max, MAX_FILE)`; `FileTooLarge` through `kind_of`; by reading, tests not run |
| SEC-MP-1 | fail | F1; non-blocking open, fstat, honest size over the limit and links are right |

CHANGES_REQUESTED MP-5

## Re-check round 1
Commit c8115862. By reading; no cargo command, tests not run.

| Finding | State | Evidence |
|---|---|---|
| F1 | fixed | document.rs `read_version`: refuses a stated size over `max`, reads at most `max + 1` bytes per try, at most five tries, hashes only the returned bytes, stamps before and after on the same descriptor. A link to `/proc/self/pagemap` ends in `FileTooLarge` on the first try |
| F2 | fixed | no `/proc/self/fd` path left in `read_media`; `read_opened` maps errors with the caller's path |
| F3 | fixed | `hash_file` and vr-search `open_regular` call `vr_core::open_regular` |
| F4 | fixed | conformance `or_release`: a waiting open is released through the FIFO after `PATIENCE`, then the case panics |

No new finding.

Leader's additions, checked:
- `hash_file`, vr-search `open_regular`: same order (stat, open, fstat), same flags (std already sets `O_CLOEXEC`), same kind and text of errors; `NotFound` and `PermissionDenied` pass through as before. The length comes from the same handle.
- `read_bytes` errors: absent = `NotFound`; link, dangling link, folder, FIFO = `InvalidInput`; over the limit = `FileTooLarge`; unreadable = `DocError::PermissionDenied(path)`. All as before.
- Link check and open: the lstat only decides early. `O_NOFOLLOW` on the open refuses a link put there afterwards, and `ELOOP` becomes the same `InvalidInput`. Bytes, size and version come from that one descriptor. Links in parent folders are still followed, as the trait documents.
- changes.rs: no behavior change. `read_current` handles a local path by itself before `read_bytes` (line 780), and `delete_on_server` runs for server paths only, so local `read_bytes` has no caller in the app today. "Keeps changing" is not a new outcome either: the old `of_local` call gave it. If a caller comes, `read_current` shows it as `Refusal::Failed` and `delete_on_server` puts the file back.
- A path replaced during the read gives the old file's bytes with the old file's version, so a later compare or checked write sees a change.
- New tests: hooks are one-shot and per thread; no sleep; the root case and a `/proc` that gives no data return early, and the limit has a portable twin (`read_version_stops_at_the_limit_of_a_file_that_was_empty`).

Note, no action needed: `rustix` in vr-search is now used by tests only and could move to `[dev-dependencies]` (declared in the notes).

Files read in this round:

| File | State |
|---|---|
| crates/vr-core/src/document.rs | read |
| crates/vr-core/src/regular.rs | read |
| crates/vr-fs/src/conformance.rs | read |
| crates/vr-fs/src/place.rs | read |
| crates/vr-fs/tests/place.rs | read |
| crates/vr-search/src/project.rs | read |
| crates/vr-ide/src/changes.rs | read (callers of `read_bytes`) |

| Rule | Result | Evidence |
|---|---|---|
| BASE-6 | pass | `rule-checks.sh comments MP-5`: only `other` lines; read |
| BASE-9 | pass | F1 fixed |
| BASE-16 | pass | F3 fixed |
| AC-8 | pass | F1 fixed; every local read is bounded |
| SEC-MP-1 | pass | opened once, fstat, size first, read and hash capped |

APPROVED MP-5
