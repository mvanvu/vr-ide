# DC3 — cleanup category layer + docker category (developer notes)

Worktree: .claude/worktrees/dc3, branch team/dc3 (master 1bac8ec). Owner be. Changes unstaged.

## Progress
- Start: free disk 32 GB. Read plan-cleanup (DC3 row, §2, Rev 2.1), spec AC-C1'/AC-C3, D125–D129, USER-4 exc. 3.
- Wrote cleanup/cat/{mod,docker,tools,projects}.rs with inline tests; cleanup/mod.rs: pub mod cat, now_secs pub(crate). First compile next.
- Build clean. First run 20/21: one test bug (checked the read-only `ps -a` probe against the action guard); test narrowed to actions, all lines still checked for volume/system. 21/21.
- Green: cleanup::cat 21/21. Red proofs done (volumes 2 fail, sudo 2 fail, preselection 3 fail); files restored, cmp clean. Gate next.
- fmt: new files formatted via rustfmt on scratch copies (no cargo fmt write), copied back; `--check` clean. Clippy: one explicit_auto_deref fixed; clean.
- Full lib run 1: 2704 pass, 2 fail = place_audit (new files not listed). Added both files to the DC1 local-state list in place_audit_tests.rs (its comment asks later cleanup rows to add theirs). place_audit 20/20.
- Full lib run 2: 2704 pass, 2 fail = unrelated load flakes (loadavg 18); both pass alone. Guards green. Disk 31 GB at the end.

## Files changed
- `crates/vr-ide/src/cleanup/cat/mod.rs` (new): `Category` trait, `REGISTRY` (14 ids → Janitor/Docker/Tools/Projects), `owner`, `view_categories`, `category_of`, `listed`, `preselected`, `Item`/`Row`/`Listing`/`Outcome`/`Cx`, `ToolEnv` (fixed child env, absolute PATH entries), `resolve` (refuses sudo/doas/pkexec/su/run0 by name or through links, set-id files), `command`/`exec`/`probe`/`act` (prio::command + prio::run, cwd `<state>/cleanup`, stdin /dev/null, 1 MiB stdout cap for probes, 4 KiB stderr for actions, item limit inside the box), `display` (safe_text::sanitize + 200 chars), `log_listings`. 5 tests.
- `crates/vr-ide/src/cleanup/cat/docker.rs` (new): 4 ids (dangling, build cache, stopped, tagged); endpoint from DOCKER_HOST or `docker context inspect`, must be unix:// and R/W accessible (else every docker category hidden; root-only socket = "not in the docker group, sudo is never used"); strict JSON-lines / `Reclaimable:` parsing; `action_argv` (exact four shapes), `argv_safe` (no volume/volumes/--volumes/-v/system/-a/--all/-f/sudo/--privileged); `clean` rebuilds the argv from the key and refuses a differing item argv. 16 tests with a fake docker on a PATH of temp dir + symlinked utilities only.
- `crates/vr-ide/src/cleanup/cat/tools.rs`, `projects.rs` (new): stubs owning their ids for DC4/DC5.
- `crates/vr-ide/src/cleanup/mod.rs`: `pub mod cat;`, `now_secs` pub(crate).
- `crates/vr-ide/src/place_audit_tests.rs`: two list lines (cleanup/cat/mod.rs, cleanup/cat/docker.rs) in the DC1 local-state block.

## Reuse
| Need | Reused |
|---|---|
| nice 19 / idle IO, TERM→KILL, Stop, deadline | `cleanup::prio::{command, run, TERM_GRACE}` |
| time box | `cleanup::{child_wall, ITEM_PROBE, ITEM_TOOL}`, `Throttle::deadline/before_item` |
| log | `cleanup::log::{Log, quote_argv}` |
| display filter | `ui::safe_text::sanitize` |
| dates | `ai::usage::days_from_civil` |
| test fakes | `cleanup::tests::FakeProbes` |

## Commands (trimmed real output; logs in qa-artifacts/DC3/)
- `run-heavy.sh cargo test … -p vr-ide --lib cleanup::cat` → `test result: ok. 21 passed; 0 failed` (cat-tests-green.log)
- Red proofs (cp to qa-artifacts/DC3/*.orig, Edit, run, cp back, cmp empty):
  - volumes: dangling action `image` → `volume` → `FAILED. 19 passed; 2 failed` (argv_safe_refuses_volumes_system_all_and_force, confirmed_items_run_only_dockers_own_commands_and_never_touch_volumes) (red-volumes.log)
  - sudo: `refused_name` made a no-op → `FAILED. 19 passed; 2 failed` (docker_reached_through_sudo_or_set_id_is_refused, programs_come_only_from_absolute_path_entries_and_never_raise_privileges) (red-sudo.log)
  - preselection: `preselected` = `listed` (ask checked) → `FAILED. 18 passed; 3 failed` (lists_every_category…, modes_decide…, auto_starts_checked…) (red-preselection.log)
- `cargo fmt --all --check` → no output, exit 0
- `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished … exit 0` (clippy.log)
- `run-heavy.sh cargo test -p vr-ide --lib` → `FAILED. 2704 passed; 2 failed; 15 ignored` — the two failures are flakes below (lib-full.log)
- `run-heavy.sh cargo test -p vr-ide --test remote_guard --test hook_roots --test no_vr_team` → hook_roots `ok. 9 passed`, no_vr_team `ok. 2 passed`, remote_guard `ok. 15 passed` (guards.log)
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty; same grep on the four new files → empty.

## Flakes (gate 34)
| Test | Failure | Alone | Touches DC3? |
|---|---|---|---|
| orch::accounts::tests::a_recorded_limit_on_real_workers_resumes_both_on_the_next_account | unwrap NotFound at accounts.rs:1865 | ok (flake-rerun.log) | no |
| terminal_tests::shift_pageup_scrolls_back_and_a_key_returns_to_the_bottom | left 4 right 0 at terminal_tests.rs:487 | ok (flake-rerun.log) | no |
Both passed in full run 1, failed in run 2 at loadavg ~18 (other agents' builds), passed alone. Not caused by this diff.

## Rule compliance
| ID | Rule (quoted) | Status | Evidence |
|---|---|---|---|
| AC-C1' | "no system item is removed without the confirm; a confirmed docker dangling-image item is removed through `docker image prune` and tagged images, containers and volumes stay" | pass | Scan runs only read-only probes (`actions(&rig).is_empty()` after scan); `clean` runs one confirmed item; dangling → `image prune --force --filter until=168h` only; no volume path; confirmed_items_… test |
| AC-C3 | "`ask` items appear in the view with size and are removed only after the user's confirm; `off` items never appear." | pass | stopped/tagged listed with sizes, `selected=false`; off ids not listed and not probed (modes_decide_…); clean of an off category refused |
| D127 | "disk janitor in vr-ide … Until P4-5 ships, the leader keeps cleaning" | n-a | janitor is DC2; registry gives `team` to Owner::Janitor, not a view category |
| D128 | "auto/ask/off split per category and thresholds 7 d / 14 d / 30 d as proposed" | pass | `preselected` = auto; defaults: dangling/build cache checked, stopped/tagged unchecked; age filter from `docker_age_days` (7 → until=168h, 30 → 720h test) |
| D129 | "System categories: welcome-screen Disk Cleanup view, detailed list, removal only after confirm; D128 auto/ask become preselected/unselected; off never shown." | pass | no automatic call path; items carry exact argv for the view; `listed`/`preselected` tests |
| USER-4 exc. 3 | "Only through the tools' own prune/clean commands, never user data, never docker volumes, never sudo; regenerable items automatic, items that may hold data only after the user's confirm (D128)." | pass | four docker argv shapes only; `argv_safe` + FORBIDDEN_ARGS; `resolve` refuses sudo/doas/pkexec/su/run0 and set-id; root-only socket → unavailable; red proofs volumes + sudo + preselection |
| USER-13 | "Every decision that code can make deterministically … is made by vr-ide code" | pass | availability, endpoint, preselection, block reasons, argv rebuilt from key, refusals all in code; no model or user decision besides the confirm |
| D125 | "QC and reviewers never read the user's real vr-ide account, credential or state stores" | pass | tests use temp HOME/state/PATH; docker config never read (endpoint only via `docker context inspect`/DOCKER_HOST, m3); real docker never run (PATH = temp bin + symlinked utils) |

Counts: pass 7, n-a 1.

## Deviations / notes for the leader
- Brief named "unused networks"; plan §2 and `vr_config::CLEANUP_CATEGORIES` have no network category (it would need a new settings key in vr-config, outside DC3, and networks hold no disk). Not built; `docker_tagged` (plan row) built instead. Needs a leader/plan decision if wanted.
- `docker_stopped` probe adds `--size` (plan argv lacks it) so rows carry sizes as the brief asks; still bounded by the 10 s probe limit.
- `preselected` follows the mode (`auto` checked); a user who sets `docker_stopped = "auto"` gets them checked, still removed only after the confirm.
- `place_audit_tests.rs` edited (two list lines) — outside the DC3 file list but required by the audit; DC4/DC5 add their files the same way.
- Freed size for docker items is not measured (data root is the daemon's); the result line logs the exit.
- Nothing left running: every background task finished; no server, watcher or browser started.

## Fix round 1

Findings: review_DC3.md (1 major, 6 minor). Disk 30 GB at start.

- Read review_DC3.md, docker.rs, cat/mod.rs. Plan: Endpoint {prog, host, builder}; every docker child gets DOCKER_HOST=<checked> + BUILDX_BUILDER=<context name|default>, DOCKER_CONTEXT dropped; `buildx inspect` gates build cache; multi-repo images blocked; reader joined with a deadline; display() on reasons; ps without --size on timeout; parse_created bounds. Tests first.
- Wrote fix code + tests (pin env, buildx gate, multi-repo block, bounded reader, display, unsized fallback, date bounds). First run next.
- Run 2: 25/27; pin test counted the clean-time context probes (test fixed), linger test did not reproduce (grandchild stayed in the group; now setsid). QC D1 (saturating sum, parse_size cap 1 EiB) fixed; 7 QC tests adopted. Run 3 next.
- Green: cleanup::cat 34/34 (cat-green.log). Red proofs next (copies *.green).
- Red major: pin removed + builder_check removed -> FAILED 32/2 (every_command_is_pinned..., a_remote_or_stopped_builder...) (red-major.log); docker.rs restored, cmp clean. Red reader bound next.
- Red reader: unbounded wait -> linger test FAILED at 30.8 s (red-reader.log); mod.rs restored, cmp clean. Gate next.
- fmt: rustfmt on scratch copies, copied back; --check clean. Clippy next.
- Clippy: 2 lints in new tests fixed (useless copied, collapsible if); fmt + clippy clean. Full lib run next.
- Full lib: ok. 2719 passed; 0 failed; 15 ignored (lib-full.log). Guards next.
- Guards: hook_roots ok 9, no_vr_team ok 2, remote_guard ok 15 (guards.log). grep `git diff -U0 | grep -nE` on the working diff and on `diff master`: both empty. Disk 30 GB.

### Fix round 1: findings -> changes
| Finding | Change | Test |
|---|---|---|
| major: buildx builder unchecked | `ready` reads `{{.Name}} {{.Endpoints.docker.Host}}` (`parse_context`, name checked); `Endpoint::env` pins `BUILDX_BUILDER=<context>` (`default` under the user DOCKER_HOST) on every docker child; `buildx inspect` + `builder_local` gate build cache in scan and again in clean (remote/kubernetes/other builder/endpoint elsewhere/not running/no buildx -> hidden or refused) | every_command_is_pinned_to_the_checked_endpoint_and_its_own_builder, a_remote_or_stopped_builder_hides_the_build_cache_and_nothing_starts_it |
| minor: endpoint re-resolved | every child after the check gets `DOCKER_HOST=<checked host>`, `DOCKER_CONTEXT` dropped (`ToolEnv::pin`) | same pin test; pinned_values_replace_the_users_and_unset_ones_are_never_passed |
| minor: multi-repo image | row blocked with `MULTI_REPO`, no argv, unchecked (no -f, ever) | lists_every_category… (image 555555555555) |
| minor: rd.join unbounded | reader result via channel, waited at most min(child wall end, now+TERM_GRACE); `Ran.open`; probe with open pipe -> hidden (or Cut if the box is gone) | a_process_left_holding_the_output_pipe_does_not_hold_the_scan (setsid grandchild) |
| minor: raw text in reasons | `display()` on bad size / bad CreatedAt / context / buildx text | a_reason_built_from_tool_text_is_display_safe |
| minor: ps --size timeout | `ProbeErr::TimedOut`; stopped re-lists without --size, bytes 0, label "(size not measured)"; `Docker { probe_limit }` + `DOCKER` const as test seam | sizing_stopped_containers_past_the_limit_lists_them_without_sizes |
| minor: parse_created bounds | year 1970..=9999, seconds <= 60 | sizes_dates_ids_and_builder_totals_parse_strictly |
| QC D1: u64 sum overflow | `listing_line` saturating fold; `parse_size` > 1 EiB (`SIZE_MAX`) -> None | hostile_and_malformed_output_is_handled_safely + parse test |

Adopted QC tests (no #[ignore], no qc_dc3_ prefix, assertions kept): detection_matrix (context fixture now `<name> <host>`, silent-context text "no single context"), hostile_and_malformed_output_is_handled_safely (5000-row box 5 s -> 20 s), preselection_follows_mode_for_all_81_combinations, tampered_item_commands_are_refused_and_nothing_runs, privilege_tools_refused_by_name_link_and_set_id, children_run_low_priority_fixed_env_stdin_null_capped_output_in_the_box (box 8 s -> 15 s, reap wait 3 s -> 10 s, `rig.docker.clean`), user4_nothing_outside_dockers_own_commands_is_touched (verb list + `buildx`); helpers snap, hidden_all, Rig::fixtures_tagged_item. QC version bump not copied.

Red proofs: major (pin + gate removed) -> FAILED 32/2 (red-major.log); reader bound removed -> linger test FAILED at 30.8 s (red-reader.log). Files restored from *.green, cmp clean.

Notes for the leader / QC: (1) verify once on a real docker that `BUILDX_BUILDER=<context>` with `DOCKER_HOST` set resolves the context builder (alternative: always `default`, which follows DOCKER_HOST exactly). (2) a stopped container without size has bytes 0 and a label note; DC6 may want an explicit "size unknown" field. Nothing left running (setsid sleep killed by the test).

## Merge check

Merge of master (DC2 janitor, FL7) into team/dc3, on disk, nothing staged.
- Conflict resolved: crates/vr-ide/src/place_audit_tests.rs (local-state list keeps cleanup/janitor.rs and cleanup/cat/mod.rs + cleanup/cat/docker.rs; cat/tools.rs and cat/projects.rs touch no state, not listed, audit test passes without them).
- Round-2 minors: cat/mod.rs `collect` helper (reader gets TERM_GRACE from the child's exit, bounded only by the pass deadline) with test `a_reader_gets_the_grace_from_the_exit_bounded_only_by_the_pass_deadline`; cat/docker.rs box test now NoTime only and < 9 s, reap wait unchanged.
- cargo fmt --all --check: clean. clippy --workspace --all-targets -D warnings: exit 0. cargo test -p vr-ide --lib: exit 0. --test remote_guard, hook_roots, no_vr_team: exit 0. diff grep for `|| true` / `&& false`: empty.
- Gate 34 flakes: each suite ran once and passed; no repeat runs done.
