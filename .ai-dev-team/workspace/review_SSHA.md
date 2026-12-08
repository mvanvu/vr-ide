# Review SSHA

No blocker/major findings.

- nit (terminal.rs:531): `cfg!(test)` in production code is a hidden seam; an explicit test constructor would be cleaner. It hides no bug: `cfg!(test)` is true only when the vr-ide lib is built as its own unit-test target. The integration tests under crates/vr-ide/tests compile the lib without cfg(test), so release behaviour is unchanged.
- Check: remote_guard.rs sets SHELL to a spy (line 560) and starts a terminal with `shell: None` on purpose. That test links the non-test lib, so the spy is still used. cleanup_latency.rs, hook_roots.rs, desktop_cli.rs and no_vr_team.rs open no terminal. Other crates' tests do not use TerminalPanel.
- Check: no lib test needs None to mean $SHELL (no "SHELL" env in the *_tests.rs files). Tests that set `app.terminal.shell` explicitly still override the default. The spawn fallback (terminal.rs:1247-1260) treats /bin/sh as the final fallback, so the test spawn path is the same one used on failure. The remote_terminal_tests use the server's host_info shell, not the panel field, so they are unaffected. Tests that assert "bash" use TermTab::fake, so they are not affected.

## Rule check SSHA
| ID | Result |
|----|--------|
| BASE-16 (reuse) | pass: reuses FALLBACK_SHELL |
| BASE-19 (notes) | pass |
| BASE-24 (no staging) | pass: single commit, one file |
| BASE-50 (no stray files) | pass |
| USER-20 (no cargo by reviewer) | pass: read only |

APPROVED SSHA
