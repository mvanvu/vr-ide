# P5-UI notes

Worktree /home/rainy/DEV/vr-ide/.worktrees/p5-ui (base fda9864e); changes are uncommitted (the guard denies `git add`, BASE-24). Logs: qa-artifacts/P5-UI/{red.log,t3.log}.

## Findings
- U1: ui/tabs.rs `term_ordinal`/`term_text` (shared with `term_label`); ssh_conn/actions.rs `leave_facts` uses `term_text` for editor tabs. Test flow_tab_tests `the_disconnect_question_names_running_tabs_as_the_strip_does` (fake running editor tabs via cfg(test) `TermTab::fake_editor`). Red on old actions.rs (red.log).
- U2: commands/explorer.rs: a live section of a connection's place is always owned; the tree draws only when `lists_tree`. explorer_tests s1_e asserts `server-only.txt` absent for offline (red on old code); s1e_offline goldens re-taken.
- U3: remote/lifecycle.rs `segment` shows the saved connection name (cut to TAG_WIDTH), target only without a saved entry; en/vi `st_reconnecting*` use `({n}/{max})`. Test `the_status_bar_names_the_connection_not_its_target` (red on old code); remote_lifecycle test updated to `(1/3)`.
- U4: ssh_dialogs.rs fixed Details bodies per class (new `b_*` keys, en+vi); HostKeyUnknown title uses `row_hk_unknown`. Test `a_details_body_is_never_its_title_reason_again` (red on old code); s5_details_* goldens re-taken. rconnect.err_* texts need os/arch/path facts that Fail does not carry; the attempt's own `detail` (those texts) is still appended after the body, and helper failed / not supported get a generic fix line.
- m5: vi "Cây thư mục" in not_connected_row, hkc_notice, last_tab_closed, nt_not_connected.
- m6: HostKeyCheckFailed mid form `short · Details`; `detail_class(long, short)` with st_unsupported/st_helper_failed long forms; vi `st_hk_check_failed` equals the row wording. s1i goldens re-taken.
- m7: `auth_notice_passphrase` (en/vi) for Rejected::Passphrase.
- l8: hkd_notice tail "(Details in its explorer menu)" en/vi; shorter so it keeps the 3-row fit at 60 columns (the DNS advice stays in Details hk_dns_body).
- l9: docs/remote.md: no `!` in status-line examples; Remove deletes the helper only when connected in this window.

## Tests
`cargo test -p vr-ide --lib -- ssh explorer status_bar remote_lifecycle i18n terminal_tests terminal_full`: 860 passed, 0 failed. clippy -D warnings clean; rustfmt on changed files only; no .snap.new left.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| REAL-7 / EASE-4 | pass | Details bodies state what happened and the fix |
| REAL-8 | pass | offline row has no tree; mid forms render |
| REAL-12 | pass | S1-a, S1-e, A10, S8, S5 per ui-spec v2 |
| GOLDEN-1 | pass | U1 flow test builds real tabs; goldens from code |
| BASE-3 | pass | red.log: U1-U4 tests fail on old code |
| BASE-16 | pass | term_text shared with strip; existing keys reused |
| BASE-51 | pass | originals in qa-artifacts/P5-UI/orig, restored, cmp clean |
| BASE-7/24 | n-a | commit not made: guard denies `git add` |
| COST-26 | pass | filtered tests only |
| USER-5/13/20/21 | pass | run-heavy for cargo; neutral names |

Merge: actions.rs touched only in `leave_facts`; remote/lifecycle.rs only in `segment`/`segment_for`.

## Round 1 (worktree .worktrees/p5-ui-r1, uncommitted)
- hkd_notice carries a remedy hint again, en `...; not connected. Check DNS (see Details)`, vi `...; chưa kết nối. Hãy kiểm tra DNS (xem Chi tiết)`; a longer "(Details in its explorer menu)" form failed the 60-column fit test, so the short original wording was kept. Test `the_sshfp_notice_carries_a_remedy_hint` (red on 9f15a9a7: no hint in either language); the_notices_read_as_the_spec_says updated; s10_notices en/vi re-taken.
- Reconnect maximum from `vr_remote::supervisor::MAX_TRIES` in remote/lifecycle.rs segment_for and explorer_ssh.rs; b_offline uses `{max}` (en/vi), filled in ssh_dialogs.rs.
- docs/remote.md: the three remaining `! ` status examples (lines 73, 88, 138) written without `!`.
- Tests: `cargo test -p vr-ide --lib -- ssh explorer status_bar remote_lifecycle i18n`: 762 passed, 0 failed; no .snap.new.
