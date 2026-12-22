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
| program lookup in PATH | vr-git, vr-remote, vr-ide, vr-server | round 1: new shared `vr_core::find_program`, used by vr-media, vr-git and vr-remote |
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
- Round 1: the new walks were compared with the decoder source; two places were missed, see Fix round 2. Every slice is cut to the file. Not measured: the XMP cost.
- Round 2: read again step by step against image-webp 0.2.5 and the header loop of zune-jpeg 0.5.15; the table in Fix round 2 has one row per place where the decoder takes a size or a position. The diff holds only the two conditions, their comments and the tests. The byte size of the frame is only compared, the data is not cut to it: the last byte of a picture header may stand one byte past its frame.

## Out-of-scope issues noticed
- Round 1: `find_ssh` in crates/vr-remote/src/ssh/argv.rs is one more copy of the PATH lookup; the WebP lossless table memory, see Siblings.
- rustybuzz (new here through usvg 0.45.1) and ttf-parser (there before) are marked unmaintained, without a fixed version; the audit lists no vulnerability for either. Another resvg version would need the threat model's usvg statements checked again.
- cargo deny also warns about yanked owned_ttf_parser and pin-project-lite, both from earlier dependencies.

## Files
- crates/vr-media/Cargo.toml
- crates/vr-media/src/lib.rs, error.rs, kind.rs, launch.rs, raster.rs, raster/tests.rs, svg.rs, svg/tests.rs, video.rs
- crates/vr-media/tests/processes.rs
- Cargo.toml, Cargo.lock
- crates/vr-ide/Cargo.toml (the vr-media line)
- Round 1: crates/vr-media/src/raster.rs, raster/container.rs (new), raster/tests.rs, video.rs; crates/vr-core/src/program.rs (new), lib.rs; crates/vr-git/src/cmd.rs, Cargo.toml; crates/vr-remote/src/fetch.rs; Cargo.lock
- Round 2: crates/vr-media/src/raster/container.rs, raster/tests.rs

## Fix round 1
Code complete and checked at 12:40 (2026-12-22). No test was run (batch mode); the reasons below say what makes each test fail. R = crates/vr-media/src/raster/tests.rs, C = crates/vr-media/src/raster/container.rs.

### F1 fixed: PNG inside an ICO
- C `shown_icon` picks the entry with IcoDecoder's own rule. A PNG entry goes through `raster.rs::png`, the same limited route as a PNG file, and keeps the name "ICO". IcoDecoder now sees only bitmap entries.
- C `png_picture` copies only critical chunks, tRNS and eXIf, so no colour profile is unpacked at all, in an ICO or in a plain PNG (which could unpack up to 512 MiB before).
- Side effect: a PNG entry whose size differs from the ICO directory, or that is not RGBA, is now shown; IcoDecoder refused it.
- R::a_packed_colour_profile_is_never_unpacked: 600 MiB profile from a file of about 4 MB, largest allocation under 8 MiB; the sample stream is proven valid on a small one. Fails when either route hands the iCCP chunk to the decoder.
- R::an_ico_shows_the_entry_its_decoder_would_choose: compares with IcoDecoder, both orders and ties. Fails for any other choice rule.
- R::png_chunks_the_picture_needs_are_kept: fails when a needed chunk is dropped or another one is kept.

### F2 fixed: sizes inside a WebP
- C `check_webp` checks every VP8X, VP8 and VP8L size in the file and in each frame, also after an alpha chunk. It follows the decoder's own step between frames, which leaves out the padding byte.
- C `webp_exif` hands out the Exif block only when the file holds all of it; the decoder's `orientation()` is not called for WebP any more.
- R::a_header_that_claims_too_much_*: 6 new WebP cases (still, frame, after alpha, second frame, unpadded frame). Each fails without the matching check: TooLarge is not the answer, or the allocation is over 4 MiB.
- R::an_exif_size_beyond_the_file_reserves_nothing: fails when the decoder reads the block (4 GiB allocation). R::webp_orientation_is_applied: fails without webp_exif.

### F3 fixed: GIF frames
- `animation` takes a deadline (10 s, `launch::RUN_TIME`), checked after each frame; past it the answer is the first frame, `truncated`. The decode ends at most one frame later. WebP uses the same loop.
- The GIF allocation limit is canvas + 256 MiB, so one frame has at most 67 108 864 pixels. A later frame over it ends as `truncated`; as the first frame it is TooLarge.
- R::an_animation_past_its_deadline_is_its_first_frame: injected deadline, no waiting; fails (3 frames) without the check.
- R::a_gif_frame_larger_than_the_limits_is_not_decoded: 11 500 x 11 500 on a canvas of one; fails with the old 512 MiB limit (529 MB allocated).

### F4 fixed: one PATH lookup
- New `vr_core::find_program(name: &str, path_var: &OsStr) -> Option<PathBuf>` in crates/vr-core/src/program.rs, with two tests (executable regular files only, first wins; relative and empty entries skipped).

| Copy | State |
|---|---|
| vr-media video.rs `Tools::find_in` (used by `Tools::find`, `video_cover`) | fixed, still ToolMissing with the name |
| vr-git cmd.rs `find_git` (used by the git runner's setup) | fixed, still None = GitNotFound |
| vr-remote fetch.rs `find_curl` (used by `FetchOptions::release`, tests/fetch.rs) | fixed, same signature |
| vr-remote ssh/argv.rs `find_ssh` | unchanged: not in this round's files; same rule, signature fits |
| vr-ide links.rs `find_program` | unchanged: other task; same rule, same signature |
| vr-ide desktop.rs `find_in` | unchanged: other task; it does NOT ask for the executable bit, so moving it changes that |
| vr-server hello.rs `find_git` | unchanged: other task; bytes in, UTF-8 text with a length limit out |

vr-git gains the workspace line for vr-core (Cargo.toml, Cargo.lock); every program that uses vr-git already had vr-core.

### Siblings checked (by reading the locked sources, nothing measured)
| Format | Checked | Result |
|---|---|---|
| PNG / APNG | iCCP, zTXt, iTXt, extra IDAT, fdAT | iCCP fixed with F1; text is unpacked only on request and is dropped too; extra image data is skipped unpacked; only the first picture is decoded |
| JPEG | extended XMP | fixed: the decoder walks all parts again after every further segment (quadratic; about 800 000 parts fit in 64 MiB). C `jpeg_picture` keeps frame headers, tables, APP0, APP14 and Exif. R::jpeg_orientation_is_applied fails when one of them passes |
| JPEG | number of scans | progressive: 100 at most in the decoder; baseline work grows with the file only |
| JPEG | working memory | 16-bit coefficients, at most about 512 MiB for four full components; bounded by the pixel limit, left |
| BMP, ICO bitmap | palette, RLE, mask | bounded by 256 colours, pixels and file size |
| GIF | rest of a frame's data, extensions | skipped without unpacking |
| WebP | VP8 partitions | at most 16 MiB each, left |
| WebP lossless | code tables | NOT fixed, accepted as a known limit (D-MP-10): the format allows 65 536 groups of 5 codes, each with a first and a second table, plus the colour cache symbols. Up to about 1.25 GiB for one decode (79 MiB measured by the reviewer for 4 096 groups from a 1.2 MB file, times 16), from a file of about 19 MB. A fixed ceiling of the format, freed after the picture; stopping it needs a parser of the bit stream or a decoder change |

### New states (round 1)
- Deadline reached: first frame, `truncated`. Error halfway: a limit ends as `truncated`, damage plays the frames so far. No thread, job or cached value was added.

### Check
```
run-heavy.sh cargo check -p vr-core -p vr-media -p vr-git -p vr-remote --all-targets
    Checking vr-media v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 9.41s
exit 0, 0 warnings   (qa-artifacts/MP-2/check-r1.log, after the last edit)
```

## Fix round 2
Started 12:49, code complete 12:52, checked 12:59 (2026-12-22). No test was run (batch mode). R and C as in Fix round 1. C is crates/vr-media/src/raster/container.rs.

### F5 fixed: the chunk after alpha
- C `check_webp`: after a first chunk named `ALPH` the next one is checked with the layout of a lossy picture, whatever its name, when its 8-byte header lies inside the frame. That is the decoder's own condition (`chunk_size_rounded + 32 > anmf_size` is its error).
- After any other first chunk nothing more is checked in that frame: the decoder reads nothing more there. So the next frame is never read as a picture, neither after a plain picture nor after a frame with alpha only.
- R::a_header_that_claims_too_much_*: three new cases, an unknown name, `VP8L`, and a frame that ends one byte before the end of the picture's size. The first two fail without the change (answer Broken, 268 MB allocated); the third fails too, and also when the data is cut to the frame.
- R::webp_frames_with_alpha_play_until_one_without_a_picture: two good frames with alpha both play; a later frame with alpha only ends the animation after the frames before it. Fails when the condition on the frame size is missing (the next frame is read as a picture of 0 x 0, Broken).
- R::webp_frames_are_composed (there before): fails when a plain picture's next frame is read as a picture.

### F6 fixed: stray bytes after FF 00
- C `jpeg_picture`: a marker is taken only when the last filling byte is FF, as in the decoder; the comment says so.
- R::jpeg_orientation_is_applied: `FF 00 41 42 43` added to the stray bytes, and `FF 00 FF` as filling before a real marker. The first fails without the change: 41 is taken as a marker and the rest of the file is skipped. The second fails when a zero ends the filling.

### Every place where the decoder takes a size or a position (image-webp 0.2.5)
| Decoder | It decides by | The walk | Result |
|---|---|---|---|
| first chunk, `VP8 ` / `VP8L` / `VP8X` | position 12, name | same position, same bits | equal |
| VP8X with a wrong own size | always reads 10 bytes, then steps by the size | the same | equal |
| still file: picture | the first `VP8 ` or `VP8L` by name, also after `ALPH` | checks all of them | more than the decoder uses |
| still file: `ALPH` | name; size of the canvas, not of the chunk | canvas checked | equal; an unknown name after `ALPH` is never decoded here |
| still file with an `ANMF` | first two chunks inside it are entered by name; only a `VP8L` or `ALPH` from there can be used | not checked by name after the first | harmless: lossless compares its size with the canvas before it reserves anything, alpha takes the canvas |
| end of the walk | the RIFF size | goes on to the end of the file | more than the decoder uses |
| frame, first chunk | name: lossy, lossless, alpha, else an error | by name | equal; sizes of lossless and alpha come from the frame header, which must fit the canvas |
| frame, chunk after `ALPH` | position only, always lossy | F5 | fixed |
| step to the next frame | size without padding | the same | equal |
| `ANIM` | name, at most 6 bytes | not checked | bounded |
| ICCP, XMP, EXIF | read only when asked | `webp_exif`, the others are never asked for | equal, except below |

Left as they are, no memory limit is touched:
- An `EXIF` chunk after the RIFF end, or in a file without VP8X, turns the picture here; the decoder would ignore it.
- A damaged later frame that claims 0 x 0 or too much refuses the whole file, as in round 1; the decoder may stop before it reaches that size and play the frames before.

### Probe
qa-artifacts/MP-2/probe-r2/ (probe.rs, build.sh, probe.log): container.rs before and after this round against the locked image-webp and zune-jpeg, on random small files with odd sizes, missing padding, wrong names and flipped bits. The walks only, not vr-media itself.
```
webp before: 300000 files, 192833 passed the check, 825 of them allocate over 4 MiB
webp after:  300000 files, 189181 passed the check, 0 of them allocate over 4 MiB
             refused though the decoder shows a picture without a large allocation: 567 before, 545 after (damaged files)
jpeg before: 30000 files, the decoder opens 19053; lost by the walk: 1832, other pixels: 0
jpeg after:  30000 files, the decoder opens 19053; lost by the walk: 0, other pixels: 0
```

### New states (round 2)
None: two conditions, no thread, job or cached value.

### Check
```
run-heavy.sh cargo check -p vr-media --all-targets      (12:59, after the last edit at 12:52)
    Checking vr-core v0.3.1
    Checking vr-media v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 1.51s
exit 0, 0 warnings   (qa-artifacts/MP-2/check-r2.log)
rustfmt --edition 2024 --check on container.rs and tests.rs: clean
```

## Rule compliance
Tests named here compile; they run at the batch gate.

| Rule | Status | Evidence |
|---|---|---|
| AC-5 | pass | crate half: frames with delays, zero delay slowed, R::gif_frames_are_composed_and_a_zero_delay_is_slowed_down; looping and hidden tabs are MP-3 |
| AC-7 | pass | video.rs `Tools::find` answers ToolMissing, frame None keeps size and length; P::cover_bytes_must_be_exact; no packaging file touched |
| AC-8 | pass | crate half: MediaError for damaged, unsupported, too large; R::damaged_files_of_every_format_only_answer, R::an_animation_past_its_deadline_is_its_first_frame, P::hostile_svg_ends_in_time |
| AC-12 | pass | crate half: P::cancel_ends_the_tool_and_its_child, P::tools_end_with_the_ide |
| AC-14 | pass | crate half: P::svg_is_drawn_by_the_child; open as text is MP-3 / MP-4 |
| SEC-1 | pass | SEC-MP-1: video.rs `open` uses vr_core::open_regular, InvalidInput = Unsupported; V::only_regular_files_are_opened |
| SEC-2 | pass | SEC-MP-2: sizes checked before a decoder runs, also inside ICO, WebP and GIF frames; container.rs, raster.rs `limits`; the round 1 and round 2 tests; probe-r2: 0 of 189 181 passed files allocate over 4 MiB. Known limit: WebP code tables, up to about 1.25 GiB per decode (D-MP-10) |
| SEC-3 | pass | SEC-MP-3, this crate's part: raster.rs `contain`; R::a_panicking_decoder_means_a_damaged_file; no panic=abort in Cargo.toml |
| SEC-4 | pass | SEC-MP-4: svg.rs `closed_options`, `parse`; S::an_image_that_names_a_file_or_an_address_is_not_drawn, S::fonts_are_loaded_only_for_text; no HTTP client in cargo tree |
| SEC-5 | pass | SEC-MP-5: svg.rs `render_svg`, `read_answer`, 2 GiB and 10 s; P::hostile_svg_ends_in_time, P::svg_answers_must_be_exact; the call in vr-ide's main is MP-3 |
| SEC-6 | pass | SEC-MP-6: V::the_arguments_are_exactly_the_reviewed_ones, P::tools_get_the_reviewed_arguments, P::an_older_build_is_asked_again, P::real_ffmpeg_follows_no_playlist, P::real_ffmpeg_makes_covers |
| SEC-7 | pass | SEC-MP-7: launch.rs `run`, `prepare`; the three L::the_program_* tests, vr_core::find_program, V::tools_come_only_from_absolute_path_entries, P::tools_end_with_the_ide |
| SEC-8 | pass | SEC-MP-8: launch.rs `Pipes`, `Group`, video.rs `fit`, `read_probe`, `Turns`; P::one_deadline_covers_both_tools, P::floods_are_bounded, P::cover_bytes_must_be_exact |
| BASE-1 | pass | round 2 changed only F5 and F6 in container.rs and their tests; round 1 the four findings and their siblings |
| BASE-2 | pass | lib.rs exports the plan's contract with contract changes 1, 2, 3, 7 and 8 |
| BASE-3 | pass | a test for each finding with the reason that makes it fail, Fix round 1 and 2 (batch mode, no red run); the walks alone were run before and after in probe-r2 |
| BASE-4 | pass | qa-artifacts/MP-2/check-r2.log exit 0 on the final code; tests and clippy wait for the gate |
| BASE-5 | pass | every compile check ran through run-heavy.sh |
| BASE-6 | pass | `rule-checks.sh comments MP-2`: every hit in crates/vr-media is of the class other, none is history, a repeated name or a long block |
| BASE-8 | pass | round 1: no new package, only the workspace line of vr-core in vr-git; section Dependencies for the rest |
| BASE-9 | pass | every size inside a container is checked as the decoder will read it or cut to the file, container.rs; table of decoder steps in Fix round 2 |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | round 2: probe and check ran as background tasks, their output read once at the end; no waiting loop ran |
| BASE-16 | pass | vr_core::find_program replaces three copies; Reuse table; capabilities.md entry |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section |
| BASE-20 | pass | the removed copies were private bodies; each function and its callers stay, table in F4 |
| BASE-21 | pass | logs hold only compiler and audit output |
| BASE-23 | pass | video_cover and video_cover_with share `cover`; first start and retry both tested |
| BASE-24 | pass | only git diff, show and status used |
| BASE-32 | pass | D-MP-2: a still first frame, ffmpeg not packaged; D-MP-3: SVG drawn as a picture; D-MP-6: svg.rs `render_svg` draws in a child that is killed; D-MP-8: video.rs `probe_args` asks for the rotation, `read_probe` takes only a number |
| BASE-34 | pass | crates.io API 403 recorded under Dependencies; the official index used, no User-Agent changed |
| BASE-38 | pass | rustfmt only on the files changed |
| BASE-47 | pass | table of all copies with fixed or unchanged in F4 |
| BASE-54 | pass | target, logs and copies only in qa-artifacts/MP-2/ |
| BASE-56 | pass | no option beyond the contract; video_cover_with is confirmed by the leader |
| COST-1 | pass | compile checks ran through run-heavy.sh |
| COST-3 | pass | no poll loop ran; a download loop with a short sleep was refused by the guard and rewritten without it |
| COST-5 | pass | nothing left running; every command ended |
| COST-6 | pass | one audit asked for by the brief, repeated once after the serde_json bump |
| COST-8 | pass | files written whole; small fixes with perl |
| COST-13 | pass | the round 2 probe and its build script stand in qa-artifacts/MP-2/probe-r2/ |
| COST-16 | pass | logs in qa-artifacts/MP-2/, read by their last lines |
| COST-31 | pass | Failure cases and Self-review sections |
| COST-37 | pass | RUSTC_WRAPPER=sccache, CARGO_INCREMENTAL=0 in the check command |
| COST-38 | pass | cargo check only, the last one after the final edit; no test, build or clippy. The probe is one small program built with rustc through run-heavy.sh |
| COST-39 | pass | fakes are tied to the test process (`tie_to_test`); P checks after every case that no child is left |

n-a: BASE-7 (no commit) · BASE-10 (merged into COST-26) · BASE-12, BASE-13, BASE-27, BASE-30, BASE-31, BASE-39, BASE-40, BASE-41 (no other repository, shared data, container, schema, outside write or sign-in) · BASE-15 (nothing had to be stopped) · BASE-17 (no toolchain change) · BASE-22 (no key, route or variable name added) · BASE-25 (batch mode: fmt and clippy run at the gate) · BASE-26 (no rewrite) · BASE-28 (no third-party code changed) · BASE-29, BASE-36, BASE-44, BASE-55 (no screen in this task) · BASE-33, BASE-48 (no other system's state relied on) · BASE-35, BASE-45, BASE-52 (leader's files) · BASE-37, BASE-46 (no fix of a running defect) · BASE-42 (no runner setting changed) · BASE-43 (no access rule) · BASE-49 (no unknown program run) · BASE-50 (verifiers' rule) · BASE-51 (no experiment on a project file) · BASE-53 (no stored value) · COST-2, COST-12, COST-14, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader, qc, CI or worktree rules) · COST-4, COST-9 (merged into COST-26 and COST-5) · COST-7, COST-11, COST-15 (no page, e2e or golden) · COST-10, COST-26 (tests run at the gate)

DONE MP-2
