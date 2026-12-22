# MP-2 vr-media: raster decoding, SVG in a child, video cover, clean child launch

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback (Agent not used).

## Progress
- 11:50 first agent: read brief, spec, plan, threat model, find_git, spawn_session, askpass child, testutil procfs; wrote every module except video.rs, svg/tests.rs and tests/processes.rs; HANDOVER
- second agent: read notes, plan, threat model and the written files; wrote video.rs, svg/tests.rs, tests/processes.rs; manifests and lock landed
- first compile check: 2 borrow errors in one test of video.rs, fixed; second check clean
- audit: serde_json 1.0.154 has three advisories, moved to 1.0.157; third check clean at 12:16
- 12:17 comment check read, notes written

- Files changed: see Files
- Tests added: see Tests for the gate
- Deviations from the plan: none in the contract. serde_json is pinned to 1.0.157 instead of the 1.0.154 noted before (advisories).

Commands run (final code):
```
$TEAM_BIN/run-heavy.sh cargo check --manifest-path /home/vu-dev/DEV/vr-ide/Cargo.toml -p vr-media --all-targets
   Compiling serde_json v1.0.157
    Checking vr-media v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 0.87s
exit 0, 0 warnings   (qa-artifacts/MP-2/check3.log)

rustfmt --edition 2024 --check crates/vr-media/src/lib.rs crates/vr-media/tests/processes.rs     clean

cargo deny check advisories     (no deny.toml, so defaults; deny.log, after the serde_json bump deny2.log)
error[unmaintained]: rustybuzz    RUSTSEC-2026-0206   new, through usvg 0.45.1
error[unmaintained]: ttf-parser   RUSTSEC-2026-0192   was there before through vr-window (fontdb, sctk-adwaita)
```
Tests, build and clippy: not run (batch gate).

## Dependencies
- Direct: image =0.25.10, resvg =0.45.1 (both named in the threat model), serde_json =1.0.157 (was in the lock through tree-sitter; the ffprobe answer is JSON).
- Publish dates from the crates.io index (index.crates.io, field `pubtime`); today is 2026-12-22. Youngest of the 23 packages the lock gains: image-webp 0.2.5 of 2026-12-02 (20 days), then unicode-properties 0.1.5 of 2026-10-31. serde_json 1.0.157 is of 2026-12-07 (15 days). None is yanked.
- zune-jpeg stays at 0.5.15 for image (in the lock already); resvg adds 0.4.21 of 2025-09-05.
- Why serde_json moved: RUSTSEC-2026-0649, 0650 and 0659 are fixed in 1.0.156 / 1.0.157. 0650 is about parsing untrusted text into `Value`, which video.rs does with ffprobe's answer.
- No HTTP client and no new system library: a search of `cargo tree -p vr-media` for HTTP, TLS, cc and `-sys` packages finds only inotify-sys and linux-raw-sys, both in use before.
- BLOCKED-STEP: the crates.io web API answered 403 to curl; the index that cargo itself reads was used instead.

## Decisions taken while the user is away
Confirmed by the leader: MAX_IMAGE_FILE, MAX_SVG_FILE, Tools, video_cover_with, the 0 x 0 rule, the rotation argument.
- D? (MP-2) ffmpeg that prints nothing = Ok(Cover) with frame None, so the known size and length stay visible (AC-3, AC-7); any other wrong length = Broken (SEC-MP-8).
- D? (MP-2) A probe that fails = Err(Broken); a file without a video stream = Ok with frame None and 0 x 0.
- D? (MP-2) An SVG's own size over 1 000 000 = TooLarge.
- D? (MP-2) A root viewBox without an area = Broken: usvg would make up a size, while SEC-MP-5 asks for an error. The XML is parsed with usvg's own roxmltree and given to Tree::from_xmltree, which is what Tree::from_str does.
- D? (MP-2) An animation that breaks off after its first frame plays the frames it has.
- D? (MP-2) The cover's side swap follows ffmpeg's own rule: within one degree of 90 or 270; any other angle keeps the sides.
- D? (MP-2) Waiting for one of the two cover turns is outside the 10 s limit; it ends on cancel.

## Notes for MP-3 and MP-4
- `svg_child_if_asked()` must be the first call in `main`; pass `/proc/self/exe` as program.
- Call `render_svg` and `video_cover` on a thread that lives until they return: the child is killed when the starting thread ends.
- The panic hook in vr-ide's recovery.rs leaves the terminal alone for a panic on a worker thread, so the catch in decode_image is safe there.
- A test in vr-ide that writes a fake tool and starts it beside parallel tests can hit "text file busy" (another thread forks while the script is open for writing); vr-media's own tests run such cases in one process of their own.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| open only a regular file | capabilities.md | reused `vr_core::open_regular` (MP-5) |
| program lookup in PATH | vr-git cmd.rs `find_git` | new `Tools::find_in`, same rule: find_git is private and fixed to git |
| start a child bound to its parent | vr-remote `spawn_session` | new launch.rs with the same parent check: spawn_session keeps a long session, without limits or bounded output |
| fakes that end with the test, child counting | vr_core::testutil | reused `tie_to_test`, `procfs::settled_listing` |

## Failure cases
Short names: L = src/launch.rs, V = src/video.rs, S = src/svg/tests.rs, R = src/raster/tests.rs, P = tests/processes.rs.
- a child that starts a grandchild: test P::a_left_over_grandchild_is_ended, P::cancel_ends_the_tool_and_its_child, L::a_process_that_left_the_group_does_not_hold_the_call
- output one byte short or long: test P::cover_bytes_must_be_exact, P::svg_answers_must_be_exact, S::only_an_answer_of_the_exact_form_counts
- cancel before spawn: test P::nothing_starts_after_cancel, L::nothing_starts_after_cancel_or_the_deadline
- two tools sharing one file offset: test P::tools_get_the_reviewed_arguments (the probe reads to the end, the cover is the file's own bytes)
- process counting beside parallel tests: P has its own `main` and runs its cases one by one in a process of its own
- a tool that never answers: test P::one_deadline_covers_both_tools, L::a_program_that_never_ends_meets_the_deadline
- the IDE is killed while a tool runs: test P::tools_end_with_the_ide
- endless output: test P::floods_are_bounded, L::stdout_stops_at_its_limit_and_stderr_keeps_its_tail
- a hostile answer from a tool: test V::odd_sizes_and_lengths_are_unknown
- a device or folder as the video: test V::only_regular_files_are_opened (a FIFO: vr-core's own open_regular tests)
- another writer between check and read: n-a: nothing is written, and the tools read the descriptor that was checked
- sign-in, network retry, stored data: n-a: the crate has none

## Tests for the gate
Red runs are not possible in batch mode; the last column is the reasoned red proof.
| Test | Fails without |
|---|---|
| L::the_program_sees_only_the_listed_environment | env_clear (cargo's own CARGO_* would show) |
| L::the_program_starts_in_the_root_folder_with_three_descriptors | current_dir("/"), close_the_rest_at_exec |
| L::the_program_runs_under_its_limits_in_its_own_session | setsid, each setrlimit |
| L: the other 4 | deadline, cancel check before the start, output limits, not waiting for end of file |
| R: all | size checks before allocation, frame limits, delay rule, orientation, the panic catch |
| S::a_drawing_fills_the_box_*, colours_*, the_drawn_size_* | fit_drawing, straight_alpha |
| S::an_image_that_names_a_file_or_an_address_is_not_drawn | resolve_string = None (the default resolver draws the PNG) |
| S::an_embedded_picture_* | the type and magic check; check_claimed_size |
| S::packed_or_damaged_*, a_document_type_*, a_size_* | the text route, allow_dtd, empty_view_box, MAX_OWN_SIDE |
| S::fonts_are_loaded_only_for_text | lazy loading; any_font |
| S::only_an_answer_*, a_file_over_the_limit_* | read_answer checks, MAX_SVG_FILE before the start |
| V::the_arguments_are_exactly_the_reviewed_ones, P::tools_get_the_reviewed_arguments | any changed argument |
| V::the_probe_answer_*, odd_sizes_*, the_cover_fits_* | rotation swap, try_from_secs_f64, fit |
| V::tools_come_only_from_absolute_path_entries | the is_absolute filter |
| V::a_third_cover_waits_for_a_turn_and_can_be_cancelled | Turns |
| P: 17 cases | see Failure cases; hostile_svg_ends_in_time for SEC-MP-5; an_older_build_is_asked_again and a_failed_probe_is_not_repeated for the retry; real_ffmpeg_* for names, rotation and playlists |
- P is slow by design: one case waits for the full 10 s limit, and the blur drawing may take as long.
- P reads `--skip`, `--exact`, `--list`, filters and `--test-threads`, so the profile's test commands pass through it.
- The real_ffmpeg_* cases print `skipped: ...` when ffmpeg or ffprobe is missing. No webm sample is made (its encoders are optional in ffmpeg builds); .webm is only used as a playlist name.
- Not covered by a test: that `cover` itself takes a turn (only Turns is tested); an 8K video.

## Self-review
- Written files read again against SEC-MP-1..8. Changed: usvg's node and nesting limit arrives as roxmltree's NodesLimitReached and is now TooLarge; an unneeded cast in launch.rs removed.
- Every way out of `launch::run` goes through `Group::end` or its Drop: kill the group, then reap. The kill comes before the wait, so the group number cannot name a stranger.
- Products of sizes are in u64; W and H are 1..=4096 before they reach ffmpeg.
- No path, name or tag reaches an argument list.
- By hand, outside the tests: the rotation argument on a turned sample with ffprobe / ffmpeg 8.0.1 (reports 90; 48 x 64 x 4 bytes come out), and the recording script of the fakes under a file size limit of 0.
- Known only from reading, for the gate to prove: all tests, how usvg ends on the hostile files, the times in a debug build.

## Out-of-scope issues noticed
- rustybuzz (new here through usvg 0.45.1) and ttf-parser (there before) are marked unmaintained, without a fixed version; the audit lists no vulnerability for either. Another resvg version would need the threat model's usvg statements checked again.
- cargo deny also warns about yanked owned_ttf_parser and pin-project-lite, both from earlier dependencies.

## Files
- crates/vr-media/Cargo.toml
- crates/vr-media/src/lib.rs, error.rs, kind.rs, launch.rs, raster.rs, raster/tests.rs, svg.rs, svg/tests.rs, video.rs
- crates/vr-media/tests/processes.rs
- Cargo.toml, Cargo.lock
- crates/vr-ide/Cargo.toml (the vr-media line)

## Rule compliance
Tests named here compile; they run at the batch gate.

| Rule | Status | Evidence |
|---|---|---|
| AC-5 | pass | crate half: frames with delays, zero delay slowed, R::gif_frames_are_composed_and_a_zero_delay_is_slowed_down; looping and hidden tabs are MP-3 |
| AC-7 | pass | video.rs `Tools::find` answers ToolMissing, frame None keeps size and length; P::cover_bytes_must_be_exact; no packaging file touched |
| AC-8 | pass | crate half: MediaError for damaged, unsupported, too large; R::damaged_files_of_every_format_only_answer, P::hostile_svg_ends_in_time |
| AC-12 | pass | crate half: P::cancel_ends_the_tool_and_its_child, P::tools_end_with_the_ide |
| AC-14 | pass | crate half: P::svg_is_drawn_by_the_child; open as text is MP-3 / MP-4 |
| SEC-1 | pass | SEC-MP-1: video.rs `open` uses vr_core::open_regular, InvalidInput = Unsupported; V::only_regular_files_are_opened |
| SEC-2 | pass | SEC-MP-2: raster.rs constants, check_claimed_size, PngDecoder::with_limits; R::a_header_that_claims_too_much_is_refused_before_any_large_allocation, R::an_animation_over_the_limits_is_its_first_frame |
| SEC-3 | pass | SEC-MP-3, this crate's part: raster.rs `contain`; R::a_panicking_decoder_means_a_damaged_file; no panic=abort in Cargo.toml |
| SEC-4 | pass | SEC-MP-4: svg.rs `closed_options`, `parse`; S::an_image_that_names_a_file_or_an_address_is_not_drawn, S::fonts_are_loaded_only_for_text; no HTTP client in cargo tree |
| SEC-5 | pass | SEC-MP-5: svg.rs `render_svg`, `read_answer`, 2 GiB and 10 s; P::hostile_svg_ends_in_time, P::svg_answers_must_be_exact; the call in vr-ide's main is MP-3 |
| SEC-6 | pass | SEC-MP-6: V::the_arguments_are_exactly_the_reviewed_ones, P::tools_get_the_reviewed_arguments, P::an_older_build_is_asked_again, P::real_ffmpeg_follows_no_playlist, P::real_ffmpeg_makes_covers |
| SEC-7 | pass | SEC-MP-7: launch.rs `run`, `prepare`; the three L::the_program_* tests, V::tools_come_only_from_absolute_path_entries, P::tools_end_with_the_ide |
| SEC-8 | pass | SEC-MP-8: launch.rs `Pipes`, `Group`, video.rs `fit`, `read_probe`, `Turns`; P::one_deadline_covers_both_tools, P::floods_are_bounded, P::cover_bytes_must_be_exact |
| BASE-1 | pass | this task changed only the files under Files |
| BASE-2 | pass | lib.rs exports the plan's contract with contract changes 1, 2, 3, 7 and 8 |
| BASE-3 | pass | tests listed under Tests for the gate with reasoned red proof (batch mode) |
| BASE-4 | pass | qa-artifacts/MP-2/check3.log exit 0 on the final code; tests and clippy wait for the gate |
| BASE-5 | pass | every compile check ran through run-heavy.sh |
| BASE-6 | pass | `rule-checks.sh comments MP-2`: every hit in crates/vr-media is of the class other, none is history, a repeated name or a long block |
| BASE-8 | pass | section Dependencies: reasons and publish dates, youngest 15 days |
| BASE-9 | pass | sizes, answers and paths checked at the boundary, see the SEC rows |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | first check as a background task, the later ones in the foreground through run-heavy.sh; no waiting loop ran |
| BASE-16 | pass | Reuse table; capabilities.md entry added |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section |
| BASE-21 | pass | logs hold only compiler and audit output |
| BASE-23 | pass | video_cover and video_cover_with share `cover`; first start and retry both tested |
| BASE-24 | pass | only git diff, show and status used |
| BASE-32 | pass | D-MP-2: a still first frame, ffmpeg not packaged; D-MP-3: SVG drawn as a picture; D-MP-6: svg.rs `render_svg` draws in a child that is killed; D-MP-8: video.rs `probe_args` asks for the rotation, `read_probe` takes only a number |
| BASE-34 | pass | crates.io API 403 recorded under Dependencies; the official index used, no User-Agent changed |
| BASE-38 | pass | rustfmt only on crates/vr-media files |
| BASE-54 | pass | target, logs and copies only in qa-artifacts/MP-2/ |
| BASE-56 | pass | no option beyond the contract; video_cover_with is confirmed by the leader |
| COST-1 | pass | compile checks ran through run-heavy.sh |
| COST-3 | pass | no poll loop ran; a download loop with a short sleep was refused by the guard and rewritten without it |
| COST-5 | pass | nothing left running; every command ended |
| COST-6 | pass | one audit asked for by the brief, repeated once after the serde_json bump |
| COST-8 | pass | files written whole; small fixes with perl |
| COST-16 | pass | logs in qa-artifacts/MP-2/, tails quoted |
| COST-31 | pass | Failure cases and Self-review sections |
| COST-37 | pass | RUSTC_WRAPPER=sccache, CARGO_INCREMENTAL=0 in the check command |
| COST-38 | pass | cargo check only; no test, build or clippy |
| COST-39 | pass | fakes are tied to the test process (`tie_to_test`); P checks after every case that no child is left |

n-a: BASE-7 (no commit) · BASE-10 (merged into COST-26) · BASE-12, BASE-13, BASE-27, BASE-30, BASE-31, BASE-39, BASE-40, BASE-41 (no other repository, shared data, container, schema, outside write or sign-in) · BASE-15 (nothing had to be stopped) · BASE-17 (no toolchain change) · BASE-20 (nothing removed) · BASE-22 (no key, route or variable name added) · BASE-25 (batch mode: fmt and clippy run at the gate) · BASE-26 (no rewrite) · BASE-28 (no third-party code changed) · BASE-29, BASE-36, BASE-44, BASE-55 (no screen in this task) · BASE-33, BASE-48 (no other system's state relied on) · BASE-35, BASE-45, BASE-52 (leader's files) · BASE-37, BASE-46, BASE-47 (no fix of a running defect) · BASE-42 (no runner setting changed) · BASE-43 (no access rule) · BASE-49 (no unknown program run) · BASE-50 (verifiers' rule) · BASE-51 (no experiment on a project file) · BASE-53 (no stored value) · COST-2, COST-12, COST-14, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader, qc, CI or worktree rules) · COST-4, COST-9 (merged into COST-26 and COST-5) · COST-7, COST-11, COST-15 (no page, e2e or golden) · COST-10, COST-26 (tests run at the gate) · COST-13 (no script written)

DONE MP-2
