# Review POLISH-media (commit c8267b43)

Verdict: APPROVED
Skills loaded: ai-dev-team:code-review-checklist

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/desktop.rs | diff, path_note, find_in callers |
| crates/vr-ide/src/desktop_tests.rs | diff, find_in and PATH uses |
| crates/vr-ide/src/links.rs | diff, opener, place markers |
| crates/vr-ide/src/place_audit_tests.rs | diff, MARKED rows, test names |
| crates/vr-ide/tests/ssh_sources.rs | diff, SSH_WORDS, PROGRAMS, against, find_ssh guards |
| crates/vr-remote/src/ssh/argv.rs | diff, find_ssh uses |
| crates/vr-search/Cargo.toml | diff, rustix uses across the crate |

Also read for contract: crates/vr-core/src/program.rs.

## Comparison of the three copies with `find_program`
- Absolute entries only, so empty PATH and empty or relative entries supply nothing: same in all three.
- Order: first match in PATH order: same.
- Regular file, symlinks followed (`metadata`): same.
- Executable bit `0o111`: same for links.rs and argv.rs; new for `find_in` (intended, covered by `a_file_without_the_executable_bit_is_no_program`). Its effect on `path_note`, the `gnome-terminal` entry form and `update-desktop-database` is that a file that cannot run is no longer picked.
- Names holding a slash: `join` behaves as before; every caller passes a fixed bare name.
- Unset PATH: `find_in(None, ..)` still returns `None`.
- Callers and error text: all return `Option<PathBuf>` as before; `ConnectError::NoSsh` and `path_note` text unchanged.

## Guards
- ssh_sources.rs: the pin now names the one new line in argv.rs that holds `"ssh"`, count 1; any other unlisted ssh word still fails. The absolute-entry rule of the lookup is tested in program.rs.
- place_audit_tests.rs: the marked `fs::metadata` call left links.rs, so `local-state` 2 to 1 is exactly the change; the remaining mark is the opener spawn.

## rustix in vr-search
Only use is replace.rs:963-967, inside `#[cfg(test)] mod tests` (from line 461). No build.rs, nothing in tests/.

## Findings
None.

## Rule check T POLISH-media

| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 7 files, each needed; place_audit_tests.rs row count accepted |
| BASE-2 | pass | `find_ssh`, `links::find_program`, `desktop::find_in` kept with the same signatures |
| BASE-6 | pass | one one-line doc comment (desktop.rs:341), no history |
| BASE-7 | pass | English imperative subject, author mvanvu, no AI trailer |
| BASE-8 | pass | rustix only moved to dev-dependencies |
| BASE-9 | pass | program.rs keeps only absolute PATH entries |
| BASE-16 | pass | no other PATH lookup of a program left in shipped code (grep `split_paths`) |
| BASE-20 | pass | removed copies and imports have no user left; notes record a clean all-targets check |
| BASE-23 | pass | every caller of the three names traced |
| BASE-32 | pass | no decision applies |
| BASE-47 | pass | grep of callers matches the notes' `## Readers` |
| BASE-56 | pass | three one-line delegations, no new abstraction |
| USER-21 | pass | added lines name no project, customer, host, account or company |

APPROVED POLISH-media
