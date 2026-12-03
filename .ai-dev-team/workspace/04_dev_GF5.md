# GF5 notes
1. ai_switch_tests.rs: idle_notice takes `gave_up: bool`, literal keys at both tf calls.
2. app_workspace.rs: `// place: local` on the is_dir line; place_audit_tests.rs MARKED local 6 -> 7.
3. ime_paste_tests.rs: terminal test types `echo R$((1+1))DY; cat` and waits for R2DY (output only) so the paste reaches cat, not the shell still reading.
4. ssh-agent: no Rust code starts it; ~/.bashrc:119 `eval ssh-agent -s` runs in every interactive bash. Tests starting a server login shell with the real HOME (remote_terminal_tests.rs, 9 unguarded tests) now use in_clean_home. Predates batch (in_clean_home from a069de9, the 9 tests unguarded since 36914ee).
No cargo run (USER-20); rustfmt --check clean.
## Rule compliance
BASE-1..55, COST-1..39, USER-13, USER-20: pass (no cargo, rustfmt only, no processes left).
