# FR-TMPDIR notes

## Cause (test, not product)
A long TMPDIR makes the shell's output (cwd path, `pwd`) longer than the 80-column pty, so the
terminal wraps it onto the next row and `screen_text()` holds a newline inside the path. The
asserts in `remote_terminal_tests` (`shell_pwd`, `wait_ssh`) and `wait_text` searched the raw
screen. No product code is involved (cwd and socket paths are passed whole to the child).

## Changes (worktree .worktrees/fr-tmpdir, uncommitted)
- crates/vr-ide/src/terminal_tests.rs: `unwrapped(screen)` helper (joins rows); `wait_text` uses it.
- crates/vr-ide/src/remote_terminal_tests.rs: `shell_pwd` and `wait_ssh` match on `unwrapped(...)`.
- crates/vr-ide/src/remote_file_tests.rs `remote_file_link_prompt_in_vietnamese_at_80x24` (addendum):
  row 1 holds the raw temp path, cut at 80 columns, so the `<tmp>` replace missed it. The row is now
  asserted to start with the first 40 chars of the real path, then replaced by a fixed `<tmp>/ws` row;
  the golden is unchanged and holds no temp path.
- Stray `ssh_form_tests__s3c_key_public_en_80x24.snap.new` came from the 120-char full run: deleted.

## Evidence
- default TMPDIR, 70, 104 and 134 chars: `remote_file_link_prompt` + `remote_terminal_tests` 32 passed / 0 failed.
- rustfmt --edition 2024 applied to the 3 changed files. clippy -D warnings: see final report.

## Full lib run at a 120-char TMPDIR (run120full.txt): 1935 passed, 174 failed
None of the failures is in `remote_terminal_tests` or `remote_file_tests`. Classified by cause (the log
keeps only FAILED/panicked lines, so causes are by test family, not by re-run output):
- sun_path 108-byte limit (likely; tests bind a Unix socket or an ssh ControlPath under the temp folder):
  ssh_conn::attempt (41), ssh_conn::lifecycle (24, all time out at lifecycle_tests.rs:488 `until`),
  ssh_conn::askpass (21), ssh_conn::flow_err/flow_form/flow_tab (16/13/10), ssh_conn::secret_store (3,
  `UnixListener::bind` at secret_store_tests.rs:464/475/503 unwrap), reload_tests::ssh_guards (2),
  remote_lifecycle_tests::user_controlpath_no_o_exit, remote_forget_tests::forget_removes_every_vr_ide_record_of_the_target.
- Temp path in output / wrapping or redaction (likely): ssh_form_tests snapshot (s3c_key_public_en_80x24, 1),
  cli::tests (2), cleanup::cat* (30), git_tests (6), remote_git_tests (1), newest_tests (1),
  links_tests (1), blame_column_tests (1) — path-length-dependent text or paths with a long prefix.
- Not product-caused as far as seen; not fixed here (outside the brief). A follow-up task can set a short
  TMPDIR in the harness or shorten the paths in those test families.

## Rule compliance
BASE-3 pass (assert on behaviour: the cwd text), BASE-16 pass (one shared `unwrapped` helper),
BASE-38 pass, BASE-51 pass (no experiments left; backup/ holds copies), REAL n-a, COST-26 pass,
USER-21 pass (no temp path in a golden), COST-5 pass.
