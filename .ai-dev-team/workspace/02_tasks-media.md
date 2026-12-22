# Task board — media preview (images and videos)

| ID | Title | Owner | Depends | Files | Tags | Rules | Verify | Status | Rounds | QP |
|---|---|---|---|---|---|---|---|---|---|---|
| MP-1 | Picture layer in the pixel backend | fe | — | crates/vr-window/src/{picture.rs,backend.rs,canvas.rs,lib.rs} + tests | ui | BASE, COST, AC-2 (window half) | cargo check -p vr-window --all-targets; gate | review (approved; gate + qc open) | 1 | 0 |
| MP-2 | vr-media crate: image + SVG decoding, video cover, child launch | be | threat model; MP-5 (only vr_core::open_regular, landed first) | crates/vr-media/**, Cargo.toml, Cargo.lock, crates/vr-ide/Cargo.toml (dependency line) | security | BASE, COST, AC-5, AC-7, AC-8, AC-12, AC-14 (render), SEC-MP-1..8 | cargo check -p vr-media --all-targets; gate | fix | 1 | 0 |
| MP-5 | open_regular + WorkspaceFs::read_media (local and SSH) | be | threat model | crates/vr-core/src/{regular.rs,lib.rs}, crates/vr-fs/src/{place.rs,conformance.rs}, crates/vr-remote/src/fs.rs, vr-core document.rs + vr-search project.rs (shared open) + tests | security | BASE, COST, AC-8, AC-10, SEC-MP-1 | cargo check -p vr-core -p vr-fs -p vr-remote --all-targets; gate | review (approved; gate + qc open) | 1 | 0 |
| MP-3 | Media tab: open routes, images, SVG picture, keys, mouse, save guards, --tui | fe | MP-1, MP-2, MP-5 (relaxed: writes code against the contracts; no edits to vr-media, Cargo files, vr-core, vr-fs, vr-remote; check only after both are DONE) | crates/vr-ide/src/** (main.rs, media.rs, ui/media_view.rs, app.rs, place_jobs.rs, session.rs, recovery.rs, window_frontend.rs, i18n) + tests | ui, security | BASE, COST, AC-1..AC-5, AC-8, AC-9, AC-10 (images), AC-11, AC-13, SEC-MP-1, 3, 5, 13..15 | cargo check --workspace --all-targets; gate | review | 0 | 0 |
| MP-3T | Tests of the media tab | fe | MP-3 | crates/vr-ide/src/media_tests.rs (+ lib.rs mod line) | ui, security | BASE, COST, AC-1..5, 8..11, SEC-MP-1, 3, 13..15 | cargo check -p vr-ide --all-targets; gate | todo | 0 | 0 |
| MP-4A | Private copy store for remote videos + safe player opener | be | threat model | crates/vr-ide/src/{media_copy.rs,media_player.rs (new),links.rs} + tests | security | BASE, COST, AC-6 (opener), AC-10 (copy), SEC-MP-1, 9..12, 15 | cargo check -p vr-ide --all-targets; gate | waiting (code written, not compiled) | 0 | 0 |
| MP-4B | Video cover + player link in the tab, SVG as text / as picture, docs | fe | MP-3, MP-4A | crates/vr-ide/src/{media.rs,ui/media_view.rs,ui/explorer_menu.rs,session.rs,i18n}, README.md, docs/ + tests | ui, security | BASE, COST, AC-3, 6, 7, 10, 12, 13, 14, SEC-MP-8, 9, 12, 14, 15 | cargo check --workspace --all-targets; gate | todo | 0 | 0 |

## Notes
- REQ-1 (11:45): goal — the explorer previews media files. 1. images; 2. videos: first-frame cover + link to the computer's player, ffmpeg not packaged (changed by the user at the hand-off); 3. SVG opens as a picture.
- phase0: paths ✓ TEAM_BIN 1.0.98 · upstream ✓ (fast-forwarded to 2ef8e945) · heavy slots 2 (one held by another project) · commit identity ✓ mvanvu = push account · plugin ✓ up to date · build mode batch, sccache · pre-run changes none · stack n-a (no service) · CI on master green
- caps for this sitting: max_agents 7, max_verifiers 6 (nproc 16, 13G RAM available, 177G disk free)
- fable-policy: auto (user, hand-off)
- commits: approved by the user — one commit per task on master, push master when all is green, then wait for CI and fix a red one
- MP-1 runs beside the threat model; MP-2 starts when its SEC-MP-n are here (files disjoint, separate crates)
- presence: away (/hangs-up, 11:51)
- hand-off: ready (11:51)
- 11:55 threat model in (SEC-MP-1..15). MP-2 kept whole although it covers three media kinds: one new crate, one shared child-launch module.
- 11:55 spawn MP-2 (opus/high, high-risk: untrusted input, processes), MP-5 (opus/medium, file access over SSH) — dev 3/7, disk 176 G; parallel: MP-1 ∥ MP-2 ∥ MP-5 — files disjoint, separate crates
- 11:55 DONE gate MP-1: ✓ (verdict-gate, notes-table ok; developer context 173k). Committed d74a30c5.
- 11:55 spawn review MP-1 (sonnet/medium: rendering, not high-risk) — ver 1/6; spawn MP-3 (opus/high: save routes, data overwrite) — dev 3/7, disk 176 G
- qc of MP-1..MP-5 runs in one walk on the batch build after the gate (COST-32: one costly Rust build)
- 11:58 verdict gate MP-1 review: ✓ CHANGES_REQUESTED (1 major: repeated scaling on repaint; 3 minor) → fix round 1/3 to the same developer (opus)
- 11:59 DONE gate MP-5: ✓; committed 0c8a2131. spawn review MP-5 (opus/high: file access over SSH) — ver 1/6, dev 3/7
- 12:02 verdict gate MP-5 review: ✓ CHANGES_REQUESTED (1 major: unbounded version hash; 3 minor) → fix round 1/3, same developer (opus); scope widened to reuse open_regular in document.rs and vr-search
- 12:03 DONE gate MP-1 r1: ✓; committed c1923492; re-check by its reviewer (sonnet)
- 12:04 verdict gate MP-1 r1: ✓ APPROVED (review_MP-1.md, Re-check round 1); done after the batch gate and its qc
- 12:05 MP-5 HANDOVER (context 250k) → fresh opus developer finishes round 1 (count unchanged); read_bytes joins the bounded read
- 12:07 MP-2 HANDOVER (context 250k; count unchanged) → fresh opus developer; sizing signal: whole crate was one task
- 12:07 DONE gate MP-5 r1: ✓; committed c8115862; re-check by its reviewer (opus)
- 12:08 verdict gate MP-5 r1: ✓ APPROVED; done after the batch gate and its qc. Polish later: rustix of vr-search to dev-dependencies
- 12:09 MP-3 HANDOVER (330k; count unchanged). Sizing signal → split: MP-3 (wiring), MP-3T (tests), MP-4 → MP-4A (copy store + opener, starts now) and MP-4B. parallel: MP-2 ∥ MP-3 ∥ MP-4A — files disjoint; vr-ide compile unit shared: MP-4A adds its mod lines and checks only after MP-3 is DONE. dev 3/7, disk 175 G, opus because save routes / process launch
- 12:19 DONE gate MP-2: ✓; committed 79b84b6b; serde_json 1.0.154 → 1.0.157 (advisories). Spawn review MP-2 (opus/high: untrusted input, processes) — ver 1/6, dev 2/7
- 12:20 MP-4A WAITING: code written, not compiled; resume at MP-3 DONE (lib.rs mod lines, place_audit rows, check, table; umask test must skip when unshare is refused)
- 12:26 DONE gate MP-3: ✓ (check clean; self-review of the final diff missing → named to the reviewer); committed 40529c5f. Spawns refused by the guard (leader context 322k): left to the next session, see resume. MP-4B waits for the MP-3 verdict (shares media.rs)
- resume: (leader hand-off, media preview run) Boards: this file; spec 01_spec-media.md, plan 02_plan-media.md (its "Contract changes" win), threat model 02_threat-model-media.md, decisions D-MP-1..9. presence: away; commits per task on master + push master at the end + CI wait are approved by the user.
  State: MP-1 and MP-5 approved, MP-2 and MP-3 committed (79b84b6b, 40529c5f) and waiting for review. Uncommitted: MP-4A files (links.rs, links_tests.rs, media_copy.rs, media_player.rs), team files.
  Start at once, in parallel:
  1. review MP-3 (opus/high): commit "Open pictures in a preview tab"; start with open_at_then, recheck_media, set_pictures (the developer did not re-read the final diff of place_jobs.rs, commands/file.rs, app.rs, window_frontend.rs); search independently for every writer and `read_only = false` route, LOCAL and SSH (SEC-MP-13, 14); stale answers; replace claim released on every path; wake-ups while hidden; D7 touches every tab name. Rules: BASE-1, 2, 3, 6, 9, 16, 23, 32, 47, 56, AC-1..5, 8..11, 13, SEC-MP-1, 3, 5, 13, 14, 15, USER-5, USER-25.
  2. MP-3T (opus/medium): crates/vr-ide/src/media_tests.rs + its mod line only; test list in 04_dev_MP-3.md; order: save guards and reload, open routes, loading, keys / GIF, screens; no production edits, defects reported; one cargo check -p vr-ide. task-base recorded.
  3. MP-4A finish (sonnet/medium): two mod lines in lib.rs, place_audit_tests.rs rows (media_copy.rs in LOCAL_STATE, links.rs local-state 1 → 2), umask test skips when unshare is refused, one cargo check -p vr-ide, compliance table; then commit, review (opus/high).
  Then MP-4B (opus/high) after the MP-3 verdict and MP-4A: cover + player link (Kind::Video seam in media.rs `ensure`, media_view::video, Enter free in handle_key; xdg-open failure seen only in the exit status → plain message; Store::get before copy; remove_all only at process end), SVG "Open as text" / "Open as picture" (skip media::open), session, i18n, README and docs.
  Then: batch gate (build + full tests, ci (fast), ci (tests) with COLORTERM unset, --no-fail-fast; scripts/build-server.sh first when needed), snapshots, one qc walk on the built window and --tui for all tasks, sign-off, Phase 5 with reviewers through the Agent tool (correctness, security, ui), polish (rustix of vr-search to dev-dependencies), push, CI, end-clean, 🏁 report in Vietnamese.
  Watch: agents fill their context fast here (developers reached 230-330k): keep tasks small, point to file:line. Batch rule: one cargo check per task, no tests before the gate.
- 12:26 hand-off pending: waiting only for the MP-2 review
- verdict gate MP-2 review: ✓ CHANGES_REQUESTED (review_MP-2.md: F1 PNG-in-ICO profile unpacked without limit, F2 WebP inner sizes trusted, F3 no time limit on oversized GIF frames, F4 minor third copy of the PATH lookup).
- resume, also start at once: 4. MP-2 fix round 1/3 — fresh developer (opus/high) from 04_dev_MP-2.md + review_MP-2.md, all four findings; F4 = one shared absolute-PATH lookup in vr-core used by vr-media, vr-git find_git, the find_curl copy and, after MP-4A is compiled, links.rs (behaviour and errors unchanged); one cargo check; re-check by a fresh opus reviewer on the findings and the round's diff. Files disjoint from MP-3T; F4 touches links.rs only after MP-4A is DONE.
- hand-off: no agent runs; presence stays away; next session continues from the resume note
