# Review FIX-sec (commit e4d2448b)

Verdict: CHANGES_REQUESTED

Method: reading of the diff, of zune-jpeg 0.5.15 and image 0.25.10, and a Python model of both marker walks (`qa-artifacts/FIX-sec-review/model.py`). No cargo was run, so finding 1 was not run through the real decoder.

## Findings

[major] crates/vr-media/src/raster/container.rs:57-67 - SEC-MP-3 / CWE-407: the scan limit is passed by scans hidden in the header segments
Data path: file bytes -> `jpeg_picture` (kept header segments are copied unread) -> `JpegDecoder` -> `decode_mcu_ycbcr_baseline`, which has no scan limit.
Scenario: only pairs from the first scan marker that our walk finds are counted (`out[start..]`). The decoder's walk can differ. For an APP0 segment of length 6 it reads 5 content bytes although there are 4 (zune-jpeg `decoder.rs:571-590`), so it swallows the `ff` of the next segment. It then searches that segment's content for markers and finds scans there.
A baseline JPEG of repeated `ff e0 00 06 <4 bytes>` + `ff db <length> <5 900 scans of 11 bytes>` has no scan marker for our walk. All segments are kept, the loop ends without a count, and `Ok` is returned.
Model result: 65 KB file -> 5 900 scans; 16.5 MB file -> 1 498 600 scans; the same scans in the normal place are counted.
At the developer's measured 68 us a scan, 16.5 MB is about 100 s (calculated). Two such files stop every other picture and SVG for that time, and closing the tabs does not help. This is the original finding again; the comment "no scan the decoder may find is missed" is not true.
Fix: count the pairs in the whole `out`, after the loop and on every way out of it (also when no scan marker or an end marker was found). Exif blocks and tables of ordinary files do not hold 100 such pairs. Optionally also drop an APP0 of length 6.
Test (fails now by the model), in raster/tests.rs:
```rust
#[test]
fn scans_inside_header_segments_count_as_well() {
    // The decoder takes a byte too much from this APP0 and so looks into the next segment.
    let short = jpeg_segment(0xe0, &[0; 4]);
    let hidden = jpeg_segment(0xdb, &scan(1, 63, &[0]).repeat(101));
    let body = [&short[..], &hidden, b"\xff\xd9"].concat();
    let decoded = decode_image(&plain_jpeg(0xc0, 64, &body));
    assert!(matches!(decoded, Err(MediaError::TooLarge)));
}
```

[minor] crates/vr-ide/src/media.rs:949, 1020 - a server file whose tab is hidden when its read ends is downloaded again
Scenario: open a 16 MB picture or a video over a slow SSH link, go to another tab while it loads, come back after the read ended. `Gate::enter` gives `None` for a hidden tab even with a free turn, so the bytes are dropped and the whole transfer starts again; before, it was ready. Nothing is stuck or lost. The notes call it the price of D-MP-9, but that decision forbids only the decode.
Options: (a) keep as is, no cost in code; (b) hand the bytes of a server file back with the answer and decode them when shown, which costs up to 64 MiB for each such tab and needs a cap. For the leader or user to decide; not needed for approval.

[minor] crates/vr-ide/src/media_tests.rs:1180 - at this commit `at_most_two_pictures_are_decoded_at_once` can fail now and then
Scenario: if tab 1 or 2 is the one that waits, the first `settle` hides it and it has no picture. The working tree already holds an uncommitted change that shows each tab again, which is right.
Fix: commit that change with this task's fix.

## Points the brief asked for
- Ordinary JPEGs: stuffed zeros, restart markers, comments, APP data and a second picture after the end marker are not counted. Progressive files keep the decoder's own limit of 100.
- Other containers: ICO holds PNG or BMP only; JPEG inside an SVG is decoded in the killable child (D-MP-6).
- Gate: a wake-up taken by a worker that leaves costs the others at most 20 ms; `Turn` is given back on return, early return and panic. `hidden` uses the same `active()` conditions as drawing, so a drawn tab is never marked hidden for good; `Cancelled` sets `load` and `dirty`.
- Covers: their gate stands in front of the private `Turns` of vr-media with the same number, so no cover waits twice.
- Overtaken reads: one job for each tab and a match by job id, so no older answer lands over a newer one. A deletion drops the answer; the pause ends in `tick` or `ensure`.
- Read outside the turn: acceptable. Only reads under way hold bytes (at most 64 MiB a file, for the time of the read), and hidden or closed tabs drop them within about 20 ms after the next tick. A turn held during a read from a hung folder would block all pictures, which is worse.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/media.rs | read |
| crates/vr-media/src/raster.rs | read |
| crates/vr-media/src/raster/container.rs | read |
| crates/vr-media/src/raster/tests.rs | read (diff) |
| .ai-dev-team/workspace/04_dev_FIX-sec.md | read |

## Rule check FIX-sec
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the three findings; the type aliases belong to FIX-lint |
| BASE-2 | pass | `jpeg_picture` is `pub(super)`; no public item of vr-media changed |
| BASE-3 | pass | by reading, each new test fails without its guard; finding 1 needs one more test |
| BASE-6 | pass | English, at most 3 lines, no history; the untrue claim is part of finding 1 |
| BASE-7 | pass | imperative message, no AI attribution |
| BASE-8 | pass | no manifest or lock file in the commit |
| BASE-9 | fail | finding 1: untrusted input passes the limit |
| BASE-16 | pass | `Gate`, `RETRY`, `retry_at` and test helpers reused |
| BASE-23 | pass | picture, SVG, SVG drawn again, local and server cover all use `Gate::enter` |
| BASE-32 | pass | D-MP-6 and D-MP-10 untouched; D-MP-9: `hidden` is read only in `Gate::enter`, a running decode finishes |
| BASE-42 | pass | new tests wait on a state, 20 s is a hang limit; for the older test see finding 3 |
| BASE-47 | pass | own search for `cancel`, `load`, `retry_at` and `stale` in media.rs found no reader left out |
| BASE-56 | pass | one gate type, two signals, one flag |
| USER-21 | pass | no name of another project, customer or host in the diff |
| AC-5 | pass | a hidden tab starts no decode; test with png, svg and mp4 |
| AC-8 | fail | finding 1: other picture tabs stay at "Loading" for minutes |
| AC-11 | pass | a changing file is shown with pauses and ends with its last content; a deletion drops the answer |
| SEC-MP-2 | pass | size, pixel and allocation checks unchanged |
| SEC-MP-3 | fail | finding 1; the waiting and memory part is fixed |

CHANGES_REQUESTED

## Re-check round 1 (commit 9e5cc130)

Verdict: APPROVED

Method: reading of the diff, of zune-jpeg 0.5.15, `image` 0.25.10 and both locked `png` versions, and a new Python model of the two header walks (`qa-artifacts/FIX-sec-review/model_r1.py`). No cargo was run; the green run of the final text is the leader's gate.

Finding 1: fixed. Findings 2 and 3: not part of this commit (finding 2: D-MP-13).

- Scans: every `parse_sos` needs a `da` read directly after an `ff` (`decode_headers_internal`, `refill`, `get_marker`), a found marker is taken once, and the position never goes back over one (`rewind(4)` runs before any of the four bytes is used). So each scan uses its own pair, and the count over the whole output, on every way out of the loop, limits them to 100. The former bypass file gives 5 900 pairs in the model.
- Header work: for every kept segment the decoder ends exactly where our walk ends, or stops with an error; only the APP0 of length 6 differed, and it is dropped. 300 000 random files in the model: none brings an XMP packet into the header walk, the only quadratic part. With that APP0 kept, the same model finds such files, so it can fail.
- `claimed_size` = None: PNG without IHDR first is refused by both `png` versions when they read the chunk name (`ChunkBeforeIhdr`), before the content, so a kept first iCCP is not unpacked; this holds for a PNG in an ICO (`png()` with limits) and in an SVG. The six bitmap header lengths are exactly those of `BmpDecoder`; any other length is an error there. `BmpDecoder::new` reserves only a palette of 256 colours, and `check_output` stands before the pixels, also for RLE and ICO.
- Ordinary files: JFIF (length 16), Adobe, Exif, restart markers, PNG with IHDR first, and BMP / ICO with known header lengths take the same path as before.

### Findings
[minor] crates/vr-media/src/raster/container.rs:89 - pairs inside Exif blocks count as well: a picture with close to 100 scans of its own and a thumbnail with several scans would be refused as too large. Very rare, the safe side; no change needed.

### Files read
| File | State |
|---|---|
| crates/vr-media/src/raster.rs | read |
| crates/vr-media/src/raster/container.rs | read |
| crates/vr-media/src/raster/tests.rs | read (diff and helpers) |
| .ai-dev-team/workspace/04_dev_FIX-sec.md | read (round 1) |

### Rule check FIX-sec, round 1
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | finding 1 and the damaged header named in the brief only |
| BASE-2 | pass | no public item changed |
| BASE-3 | pass | both bypass tests red in the notes; by reading, the damaged-header test fails on the former code; its first run is the gate |
| BASE-6 | pass | English, at most 3 lines, no history; the claim about the count is now true |
| BASE-8 | pass | no manifest or lock file |
| BASE-9 | pass | count and sizes checked before the decoder; see above |
| BASE-16 | pass | `PNG_SIGNATURE` and the test helpers reused |
| BASE-32 | pass | D-MP-9, 10, 13, 14 compared; none contradicted |
| BASE-56 | pass | one count instead of a second one; no new option or type |
| USER-21 | pass | no foreign name in the diff |
| AC-1 | pass | by reading, ordinary JPEG, PNG, BMP and ICO still open |
| AC-8 | pass | hidden scans give `TooLarge`; a damaged header gives `Broken` or `Unsupported` |
| SEC-MP-2 | pass | None never reaches a pixel buffer unchecked |
| SEC-MP-3 | pass | at most 100 scans, no quadratic header work |

APPROVED
