# FIX-sec Two findings of the final security review, and the picture that keeps changing

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, TaskStop, SubagentHandback (Agent not used). Skill: `ai-dev-team:implementation`.

## Progress
- 14:23 started; read findings, decoder (zune-jpeg 0.5.15 `mcu.rs`, `mcu_prog.rs`), `media.rs` and the tests around it
- 14:34 the first measuring run timed out in the queue of heavy slots (`rc=124`), queued again
- 14:40 `media.rs` written with its tests; third finding (media.rs:723) taken in from the leader's message

- Files changed: crates/vr-media/src/raster.rs, raster/container.rs, raster/tests.rs; crates/vr-ide/src/media.rs
- Deviations: none. Public API of vr-media unchanged.

## What changed
1. (fixed) JPEG scans: `container::jpeg_picture` copies the part after the first scan marker through `append_scans`: comments and application data are left out, the copy ends at the end marker. More than 100 pairs `ff da` in what the decoder gets -> `TooLarge` before the decoder starts. Counting the decoder's own input (not the file) means that no scan is missed however a segment length lies, and that comments, profiles, stuffed bytes and a second picture after the end are not counted.
2. (fixed) `Gate::enter` takes the worker's `Signals` (`cancel`, `hidden`), looks at both every 20 ms like `Turns::take`, and gives `None` when one is set. `tick` writes `hidden` of every running job in each pass; only the wait looks at it, so a decode or cover that began may finish (D-MP-9). The answer is `Cancelled`, which sets `load` (or `rendered`) again, so the tab loads when shown. Covers wait in a second `Gate` before `video_cover`.
   - Memory: the read stays outside the turn, because a read from a hung folder or link never ends and would keep the turn for good. Hidden and closed tabs leave the wait with their bytes, so only the shown tab's file waits in memory.
3. (fixed) A picture or SVG whose read is overtaken by a change twice in a row: the second is not cancelled, is shown, and the next read waits `RETRY` (2 s), also through later changes. One overtaken read is dropped and read again at once as before (`media_tests.rs::a_file_changed_while_it_loads_never_shows_the_old_picture` fixes that). A deletion during the read (`Job.gone`) always drops the answer.

## Failure cases
- a wait that never ends (closed tab) - test media.rs::a_waiting_worker_of_a_closed_tab_ends_without_a_turn (picture, SVG, video)
- a turn never given back - test media.rs::a_turn_is_given_only_for_a_tab_that_is_open_and_shown (counter back to 0; also after every `without_turns`); after a panic: media_tests.rs::a_decoder_that_panics_leaves_the_other_tabs_working (existing)
- a tab stuck at "Loading" after hide and show - test media.rs::a_tab_hidden_before_its_turn_starts_nothing_and_loads_when_shown_again; a zoomed SVG: a_hidden_svg_is_drawn_for_its_new_zoom_only_when_shown_again
- shown again before its worker saw `hidden` - by reading: `tick` clears the signal, the worker goes on; if it had ended, `Cancelled` sets `load` and `dirty`, the next frame reads
- a decode running when its tab is hidden finishes - media_tests.rs::typing_in_another_tab_goes_on_while_a_picture_loads (existing)
- many scans; ordinary files; false markers - test raster/tests.rs::a_jpeg_with_very_many_scans_is_refused (100 decode, 101 refused), a_jpeg_with_a_scan_for_each_component_decodes_whatever_its_comments_hold (baseline and progressive)
- cut or damaged JPEG - raster/tests.rs::damaged_files_of_every_format_only_answer (existing)
- a file that keeps changing; its last content - test media.rs::a_picture_that_keeps_changing_is_shown_with_pauses_and_ends_with_its_last_content
- deleted (and back) during the read - test media.rs::a_picture_deleted_while_it_is_read_is_not_shown_although_the_file_is_back
- a test bound to a short real time - n-a: waits end on a state; the only limits are 20 s for a failure; the pause is moved an hour ahead
- sign-out, network, double submit: n-a, no such state here

## New states
- waiting for a turn: quit and close -> `cancel`; hide -> `hidden`; file changed -> `cancel` (first time); second worker of a tab: none, one job per tab; a panic -> `Turn` is dropped by unwinding
- pause after an overtaken read: hide and show keep it (at most 2 s); Reload File from Disk ends it; deletion -> the read after it says Gone and keeps the picture

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| wait for a turn that can be cancelled | `Turns::take` (vr-media video.rs), `Gate` (media.rs) | `Gate` kept, with the timed wait of `Turns::take`; `Turns` is private and knows one signal only |
| pause before the next read | `Tab.retry_at`, `RETRY` (videos, lost link) | reused |
| JPEG segments in tests | `jpeg_segment`, `pixel`, `close` (raster/tests.rs) | reused |

## Readers
| Place | Now |
|---|---|
| `Gate::enter`: `run` (picture, SVG, SVG drawn again), `run_video` (local and server cover) | all pass `Signals`; the look at `cancel` after `children.upgrade()` stays, so `shutdown` still waits for a program just started |
| `Job.cancel` -> `signals.cancel`: `Job::drop`, `read_again`, `shutdown`, `ensure` (other size), `testing::cancelled` | same meaning; `read_again` leaves a second overtaken read running unless the file is gone |
| `load` / `retry_at`: `ensure`, `tick`, `svg_box`, `give_back`, `checked`, `apply`, `reload` | `checked` keeps the pause only while `overtaken`; `reload` and a yes to the outside question still end it |
| `jpeg_picture`: `raster::decode` only | error passed on with `?`; other formats and pictures inside an SVG (child process, D-MP-6) untouched |

## Progress, continued
- 14:41 first measuring run was fast for a wrong reason: its coded byte (0x3f) held a code the table lacks, so the decoder gave up after the first scan. Byte changed to 0 (ordinary blocks), measured again; the final test uses that byte too
- 14:59 named test after the fix, clippy, fmt check: done

## Measurement (finding 1, limit switched off; baseline 32767 x 8, scans of 11 bytes; qa-artifacts/FIX-sec/measure.log)
```
1000 scans, 11138 bytes: 82.589943ms Ok(32767)
10000 scans, 110138 bytes: 670.438ms Ok(32767)
100000 scans, 1100138 bytes: 6.968253039s Ok(32767)
200000 scans, 2200138 bytes: 14.230341885s Ok(32767)
400000 scans, 4400138 bytes: 27.029943481s Ok(32767)
rc=124        (1500000 scans, 16.5 MB: stopped by the 60 s limit of the whole test)
```
About 68 us a scan. Calculated from it, not measured: 16.5 MB about 100 s, 64 MiB about 7 min; the 100 scans still allowed at the largest size (1 M blocks each, one component) about 2 s.

## Commands (final code)
```
cargo test -p vr-media --lib -- --exact raster::tests::a_jpeg_with_very_many_scans_is_refused
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 47 filtered out; finished in 0.00s      rc=0
cargo clippy -p vr-media -p vr-ide --all-targets --locked ... -- -D warnings
    Checking vr-media v0.3.1 / Checking vr-ide v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 13.68s      rc=0
rustfmt --edition 2024 --check media.rs raster.rs (with their modules)      clean
cargo fmt --all --check      rc=1, only crates/vr-ide/src/lib.rs (order of the `mod` lines), not mine
```
Experiment undone: `cmp` of container.rs and raster/tests.rs with the copies in qa-artifacts/FIX-sec/next: equal.

## Tests for the gate (not run here)
- raster/tests.rs: a_jpeg_with_very_many_scans_is_refused (run, green; without the limit 101 scans decode, as the measurement shows), a_jpeg_with_a_scan_for_each_component_decodes_whatever_its_comments_hold, jpeg_orientation_is_applied (adapted to the `Result`)
- media.rs: a_turn_is_given_only_for_a_tab_that_is_open_and_shown, a_tab_hidden_before_its_turn_starts_nothing_and_loads_when_shown_again, a_hidden_svg_is_drawn_for_its_new_zoom_only_when_shown_again, a_waiting_worker_of_a_closed_tab_ends_without_a_turn, a_picture_that_keeps_changing_is_shown_with_pauses_and_ends_with_its_last_content, a_picture_deleted_while_it_is_read_is_not_shown_although_the_file_is_back
- media_tests.rs::at_most_two_pictures_are_decoded_at_once (not my file) can fail now and then: tabs 1 and 2 are hidden when `settle` ticks, so if one of them, and not tab 3, is the worker that waits, it rightly starts no decode and has no picture. Its last loop should show each tab: `fx.app.set_active(i); show(&mut fx.app);` before `has_picture`.

## Self-review
- Red without the guard, by reading: the closed-tab and hidden tests end only when the worker leaves a full gate (they fail after 20 s otherwise); the false-marker test holds 200 pairs in each comment and after the end marker; the changing-picture test fails at `Some(2)` when stale answers are dropped, at `a read in the pause` without the pause.
- A hidden tab's read that is under way goes on to its end (a read cannot be stopped); its bytes go right after it. Not a wait for a turn, but memory for that time.
- A picture hidden before its decode is read again when shown, over SSH too: the price of D-MP-9.
- During the pause a zoomed SVG that keeps changing is drawn enlarged from its last drawing, at most 2 s, as after a lost link.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | the two findings and media.rs:723 only |
| BASE-2 | pass | `pub` items of vr-media unchanged (`jpeg_picture` is `pub(super)`) |
| BASE-3 | pass | `## Tests for the gate`, `## Self-review`; round 1: both tests seen red through the real decoder, `### Red run` |
| BASE-4 | pass | `## Measurement`, `## Commands`; round 1: `### Commands (round 1)` |
| BASE-5 | pass | run-heavy.sh for every build; all background tasks ended |
| BASE-6 | pass | comments of at most 3 lines in English, no history |
| BASE-8 | pass | no manifest or lock change |
| BASE-9 | pass | scans counted over all bytes the decoder gets, before `JpegDecoder::new` (round 1) |
| BASE-11 | pass | none used |
| BASE-14 | pass | background tasks with notification |
| BASE-15 | pass | stopped only my own tasks bmtxjw4bs and bvhrdqkbb |
| BASE-16 | pass | `## Reuse` |
| BASE-18 | pass | no sub-agent |
| BASE-19 | pass | notes from 14:23 |
| BASE-23 | pass | picture, SVG, SVG drawn again, local and server cover go through `Gate::enter`; `## Readers` |
| BASE-24 | pass | no git write |
| BASE-25 | not-run | round 1: rustfmt clean on both files; clippy on the round 1 code is left to the combined run of the leader |
| BASE-32 | pass | D-MP-9 (`hidden` is read only in the wait), D-MP-10, D-MP-13 and D-MP-6 untouched |
| BASE-38 | pass | rustfmt on my four files |
| BASE-42 | pass | no assertion on elapsed time; the pause is moved an hour ahead |
| BASE-47 | pass | `## Readers` |
| BASE-51 | pass | mutations and the measuring test undone by `cp`; round 1: `cmp` of both files with r1/*.final.rs equal |
| BASE-54 | pass | qa-artifacts/FIX-sec and the named target dir |
| BASE-56 | pass | one count, two signals, one flag for the pause |
| COST-1 | pass | wrapped, one at a time |
| COST-3 | pass | no polling |
| COST-5 | pass | nothing left running |
| COST-8 | pass | commands grouped |
| COST-16 | pass | logs in qa-artifacts/FIX-sec |
| COST-26 | pass | only the named test ran |
| COST-31 | pass | `## Failure cases`, `## Self-review` |
| AC-5 | pass | `tick` sets `hidden`; test a_tab_hidden_before_its_turn_starts_nothing_and_loads_when_shown_again (gate) |
| AC-8 | pass | more than 100 scans, hidden ones too -> `TooLarge` -> `media.too_large`; 98.6 s -> 7.3 ms |
| AC-11 | pass | the two tests of a changing and a deleted picture (gate) |
| SEC-MP-2 | pass | scan limit before the decoder allocates anything; size checks unchanged |
| SEC-MP-3 | pass | round 1: no hidden scan or XMP packet holds a decode turn; two turns, given back on drop; waiting workers leave on close and hide |
| USER-21 | pass | no names in code, tests or notes |
| USER-28 | not-run | tests ran on the code before a last comment-only edit; the check after it is the combined run |

## Round 1
- started: read finding 1, the decoder's header, scan and bit-stream walks, `image` 0.25.10 around it
- red run, fix, green run with times: done; one mutation run done; the other mutation, the final run and clippy stopped on the message of the leader, who runs one combined check

Finding 1: fixed. Finding 2: left as it is (D-MP-13). Finding 3: another task. Files: crates/vr-media/src/raster/container.rs, raster/tests.rs.

### What changed (round 1)
1. `jpeg_picture` counts the pairs `ff da` once, in all bytes the decoder will get, on every way out of its loop (first scan, end marker, cut file, end of file). The former count began at the first scan our own walk found.
2. An APP0 of length 6 is left out. It is the only place where the decoder's header walk differs from ours, and it also let extended XMP packets past the filter: each hidden packet makes the decoder go through all earlier ones again. The count of scans does not cover that.

### Why no more than 100 scans can reach the decoder
Read in zune-jpeg 0.5.15; `image` 0.25.10 gives it exactly our output (`JpegDecoder::new` reads all bytes, `read_image` decodes them once).
- A scan starts only after `parse_sos`. Its marker comes from `decode_headers_internal`, `BitStream::refill` or `get_marker`. All three take `da` as a marker only when the byte before it is `ff` (fill bytes are `ff`; after a zero the header walk sees no marker, and the other two take it as coded data).
- The position never goes back over a marker: `rewind(4)` in `refill` runs before any of the four bytes is used, `peek_at` returns to where it was, `skip` only adds. So every scan uses up its own pair, wherever the decoder looks.

### Other places where the two walks could differ
| Form | Decoder | Closed by |
|---|---|---|
| APP0 of length 6 | takes 5 bytes of 4 | left out; test a_short_application_segment_does_not_hide_the_next_one |
| APP0 of other lengths | 3 to 5: skips length - 2; from 7: 5 + (length - 7) | same end as ours |
| length 0 or 1 | error for every segment we keep | decode ends; pairs counted anyway |
| cut segment | kept to the end of the file, nothing stands behind it | read error or end of data |
| fill bytes, zeros between markers | same rule | our output holds plain `ff xx` markers only |
| DNL, arithmetic coding, lossless frames, second frame header | error | decode ends |
| frame header, DRI, DHT, DQT whose length does not fit the content | error | decode ends |
| APP14, Exif | end exactly at their length, or error | same end as ours |
| 0x01, RST, start marker, unknown markers and APPn before the scans | skipped by length | left out by the same length |
| end marker before the scans | error | loop ends, the count is still made |
| between scans | may take other bytes as coded data or markers than `append_scans` | the count does not depend on the walk; XMP packets there are only stored, not gone through again |

### Failure cases (round 1)
- scans hidden in header segments - test raster/tests.rs::scans_hidden_in_a_header_segment_count_as_well
- a segment that hides the next one - test raster/tests.rs::a_short_application_segment_does_not_hide_the_next_one
- ordinary baseline and progressive files with Exif thumbnail, orientation and restart markers - test raster/tests.rs::a_jpeg_with_a_thumbnail_and_restart_markers_decodes (green before and after: guards against refusing too much)
- a test that cannot fail - the first two were red in the run without the fix; the first one also with the count switched off
- network, sign-out, writers, jobs: n-a, pure function over bytes

### New states (round 1)
None.

### Red run, real decoder (container.rs of e4d2448b; r1/red.log)
```
a_short_application_segment_does_not_hide_the_next_one: called `Result::unwrap()` on an `Err` value: Broken
scans_hidden_in_a_header_segment_count_as_well: Ok(Image { format: "JPEG", width: 64, height: 8, ...
test result: FAILED. 23 passed; 2 failed   (one of the 23 is the measuring test, removed again)
```

### Time of one bypass file (baseline 32767 x 8, dev build; r1/red.log, r1/green.log)
| File | Before | After |
|---|---|---|
| 5 900 hidden scans, 65 KB | 414 ms, decoded | 24 us, TooLarge |
| 147 500 hidden scans, 1.6 MB | 10.3 s, decoded | 0.6 ms, TooLarge |
| 1 498 600 hidden scans, 16.5 MB | 98.6 s, decoded | 7.3 ms, TooLarge |
| 4 000 / 8 000 / 16 000 / 32 000 hidden XMP packets, 0.3 to 2.5 MB | 0.07 / 0.30 / 1.13 / 5.07 s, decoded | at most 2 ms, Broken |

XMP time grows with the square; calculated, not measured: 64 MB about one hour. A header full of Huffman tables (900 000, 16 MB) takes 0.54 s and grows evenly: no limit needed.

### Commands (round 1)
```
run-heavy.sh cargo test -p vr-media --locked --no-fail-fast -- raster --nocapture
with the fix (r1/green.log): test result: ok. 25 passed; 0 failed   rc=0   (24 without the measuring test)
count switched off (r1/mut-count.log): FAILED. 22 passed; 2 failed   (a_jpeg_with_very_many_scans_is_refused, scans_hidden_in_a_header_segment_count_as_well)
rustfmt --edition 2024 --check container.rs tests.rs: clean
cmp of container.rs and raster/tests.rs with r1/container.final.rs and r1/tests.final.rs: equal
```
After the green run only the wording of two comments in container.rs changed and the measuring test was taken out.

### Not run, for the combined run
- clippy and the raster tests on the final text of both files
- the mutation "keep the APP0 of length 6, count on"; its test was red in the run without the fix

### Self-review (round 1)
- A picture whose Exif blocks and scans hold more than 100 pairs together is refused; an Exif thumbnail adds 1 to about 10.
- The measured times are of the dev build; two such files at once held both decode turns.

### Addition: a damaged header is not "too large" (raster.rs, raster/container.rs, raster/tests.rs)
- `claimed_size`: a PNG (alone or in an ICO) has a size only if its first chunk is IHDR; a Windows bitmap (BMP, ICO) only if its header length is one BmpDecoder knows (12, 40, 52, 56, 108, 124). GIF and WebP already read a fixed place behind a checked name.
- `png_picture` keeps the first chunk whatever its name, so that the decoder refuses a file whose IHDR comes later instead of opening it.
- Limits: real headers are checked as before; without a claimed size `check_output` and the limits of `PngDecoder` still stand before the pixels are reserved.
- Not run (no cargo, by order): test raster/tests.rs::a_damaged_header_is_not_called_too_large, media_tests::the_real_decoder_draws_a_bitmap_and_reports_damaged_files, clippy. rustfmt clean. The copies in r1/*.final.rs are older than this addition.

DONE FIX-sec
