# FIX-notice: one refusal notice per picture tab; plain "deleted" text for pictures

## Failure cases
- many refused keys/commands on one picture tab, LOCAL and server: test media_notice_tests.rs::many_refusals_leave_one_notice_that_one_esc_removes
- a refusal after Esc shows again (notice never dropped silently): same test
- other notices and other files never swallowed, front notice unchanged by a repeat: test ::a_refusal_never_swallows_another_notice
- answer after the tab changed (late save/Save As): the refusal text is built from the tab the answer names (DocRef), not the active tab: same test (file.save_doc on the other tab's index)
- deleted picture/video wording, LOCAL and server, en and vi; video without cover; SVG as text keeps the text wording: test ::a_deleted_picture_is_told_in_plain_words

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| no repeated notice | `grep -rn "notices.retain\|until_next" src` | reused the compare-by-text idea (app_workspace.rs, welcome_ws.rs); no push while the same text waits, so the front notice does not move |
| host name of a place | remote/mod.rs | reused `crate::remote::host` |

## Progress
- 15:20 read code; writing red tests
- 16:02 red run (qa-artifacts/FIX-notice/red.log): 3 failed, 1 passed (18 queued notices instead of 1; 4 instead of 2; "the buffer is kept" for a picture). The passing one pins unchanged text wording.
- 16:02 code done: media.rs (refuse, deleted_notice), i18n en/vi (4 keys each), lib.rs mod line, media_notice_tests.rs
- 16:02 green run (green.log): 4 passed, 0 failed
- 16:02 guard: fmt stopped on crates/vr-media/src/raster/tests.rs, workspace clippy on vr-media MAX_SCANS (neither is a file of this task); own clippy of vr-ide stopped on the leader's order. Batch gate run by the leader.

## Before / after (BASE-37, test level; qc replays on the built app)
| Steps | Before | After |
|---|---|---|
| picture tab: typing, paste, edit and save commands | one warning per request (18) | one; one Esc removes it; the next request shows it again |
| delete a shown picture, LOCAL / server | "... was deleted on disk; the buffer is kept" | "... was deleted on disk (on bob@devbox); the last picture stays shown" |
| delete a video with no cover | buffer wording | "... was deleted on disk" |

## Readers
- refusal text: media::refuse (deduplicated); commands/file.rs save_as_doc returns it as an error, unreachable for a media tab because every caller asks refuse first: not affected.
- deleted wording: media.rs checked (fixed); app.rs after_disk_check (text documents, SVG as text: unchanged, returns early for media); remote_lifecycle_tests on kept_notice (function unchanged).

## Out of scope
- find.replace_all with an empty box on a picture tab raises "Find: no file is open" (a different notice, not changed).
- i18n tests were not run (brief: own module only); the batch gate covers them.

## Self-review
- correctness, edge cases: ok (hidden tab without pixels and video without cover get the wording without "last picture")
- contracts: ok, kept_notice and refusal unchanged
- errors: ok, a refusal is skipped only while the same text is still waiting
- tests: ok, 4 tests, LOCAL and SSH
- maintainability, performance: ok, one scan of the notice queue per refused request

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | media.rs, i18n/en.toml, i18n/vi.toml, lib.rs mod line, media_notice_tests.rs |
| BASE-2 | pass | refusal and kept_notice signatures and wording unchanged |
| BASE-3 | pass | red.log then green.log |
| BASE-4 | pass | red.log, green.log, guard.log, clippy.log in qa-artifacts/FIX-notice |
| BASE-5 | pass | cargo test and clippy through run-heavy.sh |
| BASE-6 | pass | media.rs: one short trap comment in refuse, one doc line on deleted_notice |
| BASE-9 | pass | names pass through sanitize, host through crate::remote::host |
| BASE-14 | pass | background tasks, no polling |
| BASE-15 | pass | TaskStop byp0s0fpn only |
| BASE-16 | pass | Reuse table above |
| BASE-19 | pass | these notes |
| BASE-20 | pass | no key or function removed |
| BASE-25 | n-a | batch gate run by the leader |
| COST-1 | pass | run-heavy.sh |
| COST-31 | pass | Failure cases and Self-review sections |
| AC-9 | pass | refuse still returns true for every media tab; media.rs refuse |
| AC-11 | pass | a_deleted_picture_is_told_in_plain_words |
| AC-13 | pass | en and vi keys; same test |
| SEC-MP-13 | pass | only the notice queueing changed in refuse |
| USER-21 | pass | test names only placeholders (bob@devbox) |
| USER-25 "user texts use plain everyday language, short sentences" | pass | en.toml and vi.toml [media] deleted keys |
| USER-28 "developers run check after their last edit" | n-a | batch gate run by the leader |

n-a: BASE-7, BASE-24 (no commit or index change by this task) · BASE-8 (no dependency) · BASE-11, BASE-12, BASE-13, BASE-17, BASE-18, BASE-21, BASE-22, BASE-23 and the other BASE and COST items (not exercised: no shared-tree operation, other repository, deletion, install, sub-agent, secret, UI sweep, e2e or server environment)

DONE FIX-notice
