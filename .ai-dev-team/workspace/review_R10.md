# Review R10 — Server fs, read side (code + security)

Scope: worktree `.claude/worktrees/r10`, commit 7703d39 on r10-task (`git show HEAD`). Notes: `04_dev_R10.md`.

## Files read
- `crates/vr-server/src/resolve.rs` — read
- `crates/vr-server/src/token.rs` — read
- `crates/vr-server/src/fs_read.rs` — read
- `crates/vr-server/src/lib.rs` (+2) — read
- `crates/vr-server/Cargo.toml` (+3) — read (accepted by D70)
- `crates/vr-server/tests/fs_read.rs` — read (helpers, resolve tests, read/outside/race/cancel/FIFO tests)
- `Cargo.lock` (+2) — skipped, lockfile (names only, no version change)
- Followed callees: `dispatch.rs` `Stream::data/send/finish`, `conn.rs` log calls (kinds only), `vr-proto` `RpcError::OutsideRoot`.

## Findings

[low] crates/vr-server/src/fs_read.rs:677-683 — CWE-367 type check on the O_PATH probe does not cover the read open; a swapped entry can still be opened as a device
Data path: client `Read{rel, allow_outside}` → `open_regular` probe (`Open::Path`, fstat, `check_regular`) → second, independent resolution by name (`Open::Read`, `O_RDONLY|O_NONBLOCK`) → dev/ino compared only after the open.
Exploit: a local process that can change the entry between the two resolutions (a link the user consented to with `allow_outside`, retargeted from a regular file to `/dev/<device>`; or, in a root that contains device nodes, an inside relative link) makes the helper `open()` that device. The dev/ino check then refuses the read, but the open (and close) already ran — side effects for tape/serial/some character devices. A FIFO is harmless (non-blocking open). The doc comment ("a FIFO or device is never opened at all") is therefore not strictly true. SEC-R13 is a non-blocker and the race needs a live local attacker, hence low.
Fix: open the read fd from the probe itself instead of re-resolving: `open(format!("/proc/self/fd/{}", probe.fd.as_raw_fd()), O_RDONLY|O_NONBLOCK|O_NOCTTY|O_CLOEXEC)` (reopens exactly the probed inode, no path lookup), falling back to the current re-resolve + dev/ino check only when `/proc` is not mounted; or reword the comment to "not opened unless swapped in a race; then refused before any byte".

[minor] crates/vr-server/src/resolve.rs:360,374-376 — `OutsideRoot.target` can name the wrong link
Scenario: root with `a -> b/../..`, `b -> c`, `c/` a dir; `Read a` → the `..` that leaves the root came from `a`'s text, but `last_link` was overwritten by `b`'s text, so the answer is `OutsideRoot{target: "c"}` — the consent prompt shows a harmless inside target. Containment is unaffected.
Fix: tag each queued component with the link text it came from (e.g. `VecDeque<(Vec<u8>, Option<Rc<[u8]>>)>`) and report the origin of the `..` that left the base.

[minor] crates/vr-server/src/resolve.rs:386-395 (testkit only) — `allow_outside` reads leave the `fs_prefix`
Scenario: testkit server with `fs_prefix`; a root link `k -> /home/u/x` read with `allow_outside` re-anchors at the real `/`, so it reads the local decoy path the prefix exists to keep apart (AC-R17 / SEC-R8 tests). Browse/OpenRoot already stay beneath the prefix.
Fix: give `Policy::AllowOutside` an anchor fd (the prefix fd in the testkit, `/` otherwise) and let `leave` use it; `Root` keeps that anchor.

## Deviations judged
- Escaping directory link → `Link(Loop)`, escaping file link → `Link(File)`: accepted. SEC-R12 asks that such links be shown as links and not expanded; `Loop` is the never-expand kind and the contract is frozen. `LinkTo::Outside` for a later contract version is a sensible proposal.
- `OutsideRoot.target` = the link text (cut to 4096): accepted. SEC-R26 covers logs and notices; the helper logs only event names and kinds (`conn.rs` log calls), and the target is the contract field the consent prompt needs. R17 must keep it out of client logs.
- openat2 forced off only at the resolve layer: accepted. Every SEC-R11 case runs under both `Method::Openat2` and `Method::Walk`, each `Open` variant used by the handlers is exercised there, and the serve-level code is method-independent (an `Outside` always comes from the walk). The plan's "whole suite with openat2 forced off" is only partly met; the leader may record it.
- Read opens twice (probe + open): the approach is right, but see the low finding.
- Stat of a link = lstat stamp; listing cap 100,000 → `truncated`; unknown root → `BadRequest`: accepted.

Checked without finding: `check_rel` repeats the wire rule; openat2 BENEATH|NO_MAGICLINKS, EXDEV → walk, EAGAIN retries, ENOSYS cached; walk uses held fds with `O_NOFOLLOW` per step, `..` re-walks physical names from the anchor with `O_NOFOLLOW|O_DIRECTORY` (a component turned link fails), absolute text refused under `Beneath`, magic links only followed as text, 40-link cap; RA4 hook test plus M3 mutation; token compares the full stamp (dev, ino, size, mtime, ctime, mode) before/after and stops before sending a chunk past the cap; `read_hashed` re-checks the type on the read fd; Hash never follows out; ignore files read through `open_regular` (no outside link, no FIFO, 1 MiB); root ids never reused, 64-root cap; DirBatch ≤ 10,000 entries and ≈192 KiB.

## Rule check R10
| Rule | Result | Evidence |
|---|---|---|
| AC-R5 | pass | `open_root` walk → physical `real`, dev/ino; `browse` names+kinds; tests `fs_read_open_root_returns_…`, `fs_read_browse_…`, testkit prefix test |
| AC-R6 | pass | `list` kinds/hidden/ignored, `.git` dropped, DirBatch stream; `fs_read_list_streams_…`, 20,000-entry test (read part only) |
| AC-R7 | pass | byte-exact round trip (NUL, CRLF, BOM, invalid UTF-8, multi-frame), FIFO/device/dir/>16 MiB refused; `fs_read_read_refuses_…` (read part only) |
| AC-R22 | pass | out-of-root paths → `OutsideRoot` before any Data (`r.got.data.is_empty()` asserted); errors are kinds; no logging of paths |
| SEC-R11 | pass | resolve.rs:172-214 + walker; all listed cases under both methods; RA4 unit + serve test; openat2-off at resolve layer (deviation accepted) |
| SEC-R12 (read) | pass | `allow_outside` only for Read (fs_read.rs:187, 692); `ReadDone.outside`; Hash/List/Stat refuse; dir links out shown as `Link(Loop)` |
| SEC-R13 | pass | regular-only on probe and read fd, cap = min(max, 16 MiB) before Data, 64 KiB chunks, cancel; race residue filed as low |
| SEC-R16 (root ids) | pass | fs_read.rs:278-305 dev/ino from fstat of the held root fd; replaced-dir test |
| SEC-R29 | pass | PAGE_ENTRIES 10,000, PAGE_BYTES 192 KiB, LIST_MAX 100,000, ROOTS_MAX 64 → Busy (test) |
| BASE-1 | pass | diff = the 7 listed files; manifest lines covered by D70 |
| BASE-2 | pass | vr-proto untouched; shapes per plan |
| BASE-3 | pass | red.log + mutations M1–M6 named with target tests |
| BASE-4 | pass | trimmed outputs in notes |
| BASE-9 | pass | rel re-checked server-side, containment after resolution, root lookup per request |
| BASE-16 | pass | reuse table; fence/`vr_fs::Tree` not usable fd-wise (reasoned) |
| BASE-25 | pass | guard as written in notes (fmt + workspace clippy via run-heavy, exit 0) |
| BASE-38 | pass | rustfmt on own files only |

APPROVED
