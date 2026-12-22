# Review MP-2 (commit 79b84b6b)

APPROVED MP-2 (round 2)

First review (commit 79b84b6b): changes requested, F1-F4. Round 1 (commit 0b6172fe): changes requested, F5 and F6. Round 2 (commit 833aec22): see the end of this file.

Tools used: Skill, Bash, SubagentHandback. No cargo command and no test run: results are a code reading of the crate and of the locked library sources. Two standalone `rustc` probes ran through `run-heavy.sh` (`qa-artifacts/MP-2-review/`, output in `probe.log`): the locked `gif` and `fdeflate` crates, not vr-media itself.

## Findings

### F1 [fixed in round 1, was major / high] crates/vr-media/src/raster.rs:58 — CWE-409, SEC-2 (SEC-MP-2): a PNG inside an ICO is decoded without any memory limit
Data path: `x.ico` -> `IcoDecoder::new` -> `PngDecoder::new` = `with_limits(Limits::no_limits())` (image 0.25.10 `codecs/ico/decoder.rs`, `codecs/png.rs:43`) -> `parse_iccp_raw` -> `fdeflate::decompress_to_vec_bounded(buf, usize::MAX)` (png 0.18.1 `decoder/stream.rs:1726`).
Scenario: a small ICO holds a valid 16 x 16 PNG with an `iCCP` chunk of packed zeros. Measured: 1.0 MB of iCCP data from a plain compressor unpacks to 200 MiB with the limit png gets here (206 to 1; the deflate format allows about 1000 to 1). So a file of 64 MiB asks for 13 GiB or more, inside `IcoDecoder::new` and before `check_output`. The memory is written, so the IDE is killed for lack of memory or aborts. `catch_unwind` catches neither. `claimed_size` looks only at IHDR, which is harmless here.
Fix: pick the entry in raster.rs with the decoder's own rule (highest bit depth, then area). When it is a PNG, decode that slice through `PngDecoder::with_limits(.., limits())` and keep the format name "ICO"; leave only bitmap entries to `IcoDecoder`. Checking the entry with a limited decoder first does not help: png ignores the error of an oversized iCCP.
Test: extend `a_header_that_claims_too_much_*` with an ICO whose PNG entry has an iCCP chunk that unpacks to more than 512 MiB; the largest allocation must stay under the limit.

### F2 [fixed in round 2, was major / medium] crates/vr-media/src/raster.rs:120, 199-213 — CWE-789, SEC-2 (SEC-MP-2): sizes inside a WebP container are trusted
Scenario A: a WebP of under 100 bytes has a VP8X header, a small picture chunk and an `EXIF` chunk header that claims 4 GiB. `decoder.orientation()` runs `vec![0; claimed]` (image-webp 0.2.5 `decoder.rs` `read_chunk`; its memory limit is `usize::MAX` and `image` does not expose it). Where the kernel refuses 4 GiB (strict overcommit, an address-space limit, or a machine with less memory and swap than that), the allocation failure aborts the IDE and is not catchable. Elsewhere the memory is reserved but not touched.
Scenario B: VP8X claims 1 x 1, the inner `VP8 ` chunk (still or first ANMF frame) claims 16 383 x 16 383. `claimed_size` sees only the canvas. The lossy decoder reserves about 400 MB and decodes 268 million pixels before it compares the sizes: four times the pixel limit, over the 256 MiB limit.
Fix: walk the RIFF chunks in `claimed_size`. Run `check_size` on every inner VP8 / VP8L header, also inside ANMF, and read the orientation only when the EXIF chunk ends inside the file.
Test: both files in the header test (`largest < 4 << 20`).

### F3 [fixed in round 1, was major / medium] crates/vr-media/src/raster.rs:139-158 — CWE-400, AC-8, SEC-2: GIF frames larger than the canvas are not counted, and nothing ends the decode
Scenario: a GIF with a 1 x 1 canvas and frames of 11 500 x 11 500 pixels. `image` accepts each frame (its check is 512 MiB per frame) and decodes it whole, but `bytes` grows by only 4 per frame. Measured with the locked `gif` crate: such a frame packs into 51 KB and takes 0.49 s, and 1 308 of them fit in 64 MiB, so one file takes over 10 minutes of a full core (extrapolated from 5 frames) and holds over 600 MB. `decode_image` has no cancel, so closing the tab does not stop it. Two such files take both decode places (SEC-MP-3), and no other picture loads meanwhile.
Fix: a wall-clock limit in the `animation` loop (for example `RUN_TIME`), ending as `truncated` with the first frame like the other limits. Checking between frames is enough.
Test: the loop with an injected deadline that has passed after the first frame.

### F4 [fixed in round 1, was minor] crates/vr-media/src/video.rs:54-66 — BASE-16: third copy of the safe PATH lookup
Scenario: `vr_git::find_git`, `vr_remote::fetch::find_curl` and `Tools::find_in` each hold the rule "absolute entries, regular, executable". The notes list only the first, and MP-4 needs the same for `xdg-open`. A later fix to the rule can miss a copy.
Fix: one `find_in_path(path, name)` in vr-core, used here and by MP-4; the two older callers can follow in their own task.

## Checked, no defect
- `prepare`: only plain system calls between fork and exec, no allocation; the exec error pipe survives (`CLOSE_RANGE_CLOEXEC`); the fallback loop is bounded; hard limits are never raised.
- `Group`: the exited leader is seen with `WNOWAIT`, the group is killed before the leader is reaped, and every error path goes through `Drop`. No code in the IDE reaps foreign children or ignores SIGCHLD.
- `Pipes`: bounded reads, at most one chunk per pipe and turn; end of file is not awaited.
- Arguments equal the reviewed lists plus rotation (contract change 8); a fresh descriptor per start; the fallback changes only protocol and input.
- `fit` stays in 1..=4096 and inside the box; rawvideo rgba has no padding, so `W*H*4` is exact; the quarter-turn rule matches ffmpeg's.
- SVG: `from_xmltree` equals `from_str` in usvg 0.45.1; `feImage` uses the same resolver; no gzip route; an embedded JPEG without a size check stays inside the child's 2 GiB. The parent checks the header before using it.
- GIF and WebP compositing, delays, EXIF orientation.
- tests/processes.rs: about 20-25 s by design (one full 10 s limit, one CPU-bound drawing), cases run one by one, ffmpeg cases are skipped without ffmpeg.

## Notes, no change asked
- `Group::end` waits without a limit: a tool stuck in an uninterruptible read (dead network mount) holds its worker past the 10 s.
- A cover that times out or has a wrong length loses the size and length the probe already found; the contract allows it.
- `deny2.log` also lists serde, serde_core and serde_derive as yanked; the notes name only two yanked crates. All were in the lock before this task.

## Files read
| File | State |
|---|---|
| Cargo.lock | read (changed packages) |
| Cargo.toml | read (diff) |
| crates/vr-ide/Cargo.toml | read (diff) |
| crates/vr-media/Cargo.toml | read |
| crates/vr-media/src/error.rs | read |
| crates/vr-media/src/kind.rs | read |
| crates/vr-media/src/launch.rs | read |
| crates/vr-media/src/lib.rs | read |
| crates/vr-media/src/raster.rs | read |
| crates/vr-media/src/raster/tests.rs | read |
| crates/vr-media/src/svg.rs | read |
| crates/vr-media/src/svg/tests.rs | read |
| crates/vr-media/src/video.rs | read |
| crates/vr-media/tests/processes.rs | read |

## Rule check MP-2
SEC-n is SEC-MP-n. Tests were not run (batch mode).

| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the commit touches the new crate, the manifests, the lock and one line of vr-ide's manifest |
| BASE-2 | pass | lib.rs exports match the plan with contract changes 1, 2, 3, 7, 8 |
| BASE-3 | pass | no red run (batch mode); reasoned proof per test in the notes; gaps named in F1-F3 |
| BASE-6 | pass | `rule-checks.sh comments MP-2`: vr-media hits seen are all class other; comments read in the files are English, short, no history |
| BASE-8 | pass | reasons in the notes; publish dates taken from the notes, not checked again; deny2.log: two unmaintained crates, no vulnerability |
| BASE-9 | fail | sizes inside ICO and WebP containers are not checked, F1, F2 |
| BASE-16 | fail | third copy of the PATH lookup, F4 |
| BASE-32 | pass | D-MP-2 first frame only, no packaging change; D-MP-3 and D-MP-6 `render_svg` in a child; D-MP-8 rotation in `probe_args` |
| BASE-56 | pass | no option beyond the contract; `video_cover_with` is contract change 7 |
| AC-5 | pass | crate half: composed frames, delays under 20 ms become 100 ms, raster.rs:151-157 |
| AC-7 | pass | crate half: `ToolMissing`; no packaging file in the commit |
| AC-8 | fail | F1 and F2 can end the IDE, F3 decodes for minutes |
| AC-12 | pass | crate half: cancel seen every 20 ms, group killed and reaped, launch.rs:81-85, 198-210 |
| AC-14 | pass | crate half: `Kind::Svg` and `render_svg`; the text route belongs to MP-3 / MP-4 |
| SEC-1 | pass | video.rs:92-97 uses `vr_core::open_regular`; InvalidInput becomes Unsupported |
| SEC-2 | fail | F1, F2, F3 |
| SEC-3 | pass | crate half: `contain`, raster.rs:41; no `panic = "abort"` in Cargo.toml |
| SEC-4 | pass | svg.rs:241-272 closed resolvers, UTF-8 check, fonts only for text; no HTTP client among the added packages |
| SEC-5 | pass | svg.rs:47-118: child, 2 GiB, CPU 10 s, exact answer |
| SEC-6 | pass | video.rs:156-221 compared with the list |
| SEC-7 | pass | launch.rs:57-167, video.rs:54-71 |
| SEC-8 | pass | one deadline, `Turns`, bounded output, `fit`, `try_from_secs_f64` |

## Re-check round 1

Commit 0b6172fe. Tools used: Skill, Bash, SubagentHandback. No cargo command and no test run: results come from reading the commit and the locked library sources. One standalone probe ran through `run-heavy.sh`: the commit's `container.rs` together with the locked image-webp 0.2.5 (`qa-artifacts/MP-2-review/webp_probe.rs`, output in `webp_probe.log`).

| Finding | State | Evidence |
|---|---|---|
| F1 | fixed | container.rs:79-95 makes the same choice as `best_entry` (last entry first, then only a strictly higher score); an entry with the PNG signature goes to `png()` with limits, raster.rs:62-66. `png_picture` drops iCCP before the decoder sees it. When `shown_icon` gives None, `IcoDecoder` fails as well |
| F2 | **not fully fixed** | canvas, still, first frame, unpadded next frame and the EXIF size are fixed. One path is left, see F5 |
| F3 | fixed | deadline of 10 s after each frame, raster.rs:177-186; the GIF limit is canvas + 256 MiB, and the iterator takes the canvas first, so one frame has at most 67 108 864 pixels |
| F4 | fixed | `vr_core::find_program`; video.rs, cmd.rs and fetch.rs keep signature and result; `split_paths` splits exactly like the removed code |

### New findings

#### F5 [fixed in round 2, was major / medium] crates/vr-media/src/raster/container.rs:178-180 — CWE-789, BASE-9, SEC-2 (SEC-MP-2): the picture after an alpha chunk is checked only when it is named "VP8 "
This is the rest of F2, scenario B.
Data path: frame with `ALPH` -> `image_webp::WebPDecoder::read_frame` (decoder.rs:825-832) reads the next chunk header and gives the content to `Vp8Decoder` without looking at its name. `second.check()` goes by the name: any other name has no size, and "VP8L" is read with the wrong layout.
Scenario: animated WebP, canvas 1 x 1, one frame with a small `ALPH` and then a chunk `JUNK` that holds a lossy picture of 16 383 x 16 383. Measured with a file of 4.7 MB: `check_webp` = Ok, the decoder reaches a peak of 420 MiB before it fails after 0.8 s. The same file with the name "VP8 " is refused. As in F2, where such an allocation is refused the IDE aborts, and `catch_unwind` does not help.
Fix: when `first.name` is `ALPH`, check the second chunk as "VP8 " whatever its name. Only then: `data` runs to the end of the file, so after a plain picture the "second chunk" is the next frame, and reading that as a picture would refuse good files.
Test: one more case in `a_header_that_claims_too_much_*`: `animated(&[anmf(&[(b"ALPH", vec![0; 3]), (b"JUNK", huge_lossy().1)])])`. Without the fix it is Broken with an allocation far over 4 MiB.

#### F6 [fixed in round 2, was minor] crates/vr-media/src/raster/container.rs:42-45 — the JPEG walk takes a marker where the decoder does not
Scenario: stray bytes `FF 00 41 42 43` between two segments. zune-jpeg 0.5.15 (decoder.rs:444-462) accepts a marker only when the last filling byte is FF, so it goes on searching and shows the picture. The walk takes 41 as a marker and skips 16 963 bytes, tables included: such a damaged file was shown before this round and is Broken now. No limit is affected, the decoder's own sizes are still checked. The comment in line 42 is wrong for a zero.
Fix: after the inner loop, `continue` when `bytes[at - 1] != 0xff`, and correct the comment. Add those bytes to the `noisy` sample.

### D-MP-10: agreed, with a corrected number
Accept it as a known limit, but the ceiling is about 1.25 GiB for one decode, not 650 MiB. The estimate counts only the first table of each code; the second tables and the colour cache symbols double it. Measured: 4 096 groups from a 1.2 MB file need 79 MiB and decode without an error; the format allows 65 536 groups, so 16 times that (extrapolated), from a file of about 19 MB. A picture of 1 x 1 is enough, so the pixel limit does not help.
Reason to accept: it is a fixed ceiling, freed after the picture, and near what a good picture of the largest size may use. Two such pictures at once need about 2.5 GiB; that ends the IDE only on a machine already almost out of memory, and the user must open both. The text of D-MP-10 and the notes should name 1.25 GiB, since the user still confirms it.

### Checked, no defect
- container.rs arithmetic: lengths are u32 in usize, every slice is cut or `get`; each walk moves on by at least 8 bytes (PNG, WebP) or 1 byte (JPEG); all are linear.
- WebP walk against the decoder: same start, same rounding, a superset of its chunks; ANMF steps without padding as the decoder does; the first EXIF chunk is the same one.
- PNG: every critical chunk, tRNS and eXIf stay in order. gAMA, sRGB, cHRM, cICP and iCCP were never applied to the pixels by image 0.25.10. APNG: the IDAT picture is shown as before.
- JPEG: ICC never changed the pixels; JFIF / AVI1, Adobe (CMYK, YCCK), Exif, DRI and all scans stay. DHT, DQT, SOF and APP14 are used up to their exact length or refused, so no XMP part can hide in one.
- Animated WebP with alpha: a good file passes the walk.
- svg.rs uses the same check; F5 there stays inside the child's 2 GiB.

### Files read
| File | State |
|---|---|
| .ai-dev-team/capabilities.md | read (diff) |
| .ai-dev-team/workspace/04_dev_MP-2.md | read (Fix round 1, rule table) |
| Cargo.lock | read (diff) |
| crates/vr-core/src/lib.rs | read (diff) |
| crates/vr-core/src/program.rs | read |
| crates/vr-git/Cargo.toml | read (diff) |
| crates/vr-git/src/cmd.rs | read (diff) |
| crates/vr-media/src/raster.rs | read |
| crates/vr-media/src/raster/container.rs | read |
| crates/vr-media/src/raster/tests.rs | read |
| crates/vr-media/src/video.rs | read (diff) |
| crates/vr-remote/src/fetch.rs | read (diff) |

### Rule check MP-2, round 1
SEC-n is SEC-MP-n. Tests were not run (batch mode).

| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the four findings and siblings of the same class (PNG text, JPEG XMP); nothing else |
| BASE-2 | pass | no public item of vr-media changed; `check_claimed_size` keeps its signature |
| BASE-3 | pass | each fixed path has a test that fails without it (reasoned); the open path has none, F5 |
| BASE-6 | pass | `rule-checks.sh comments MP-2`: hits of the commit are class other; English, at most 3 lines, no history. One wrong statement, F6 |
| BASE-8 | pass | Cargo.lock: only vr-core for vr-git |
| BASE-9 | fail | F5 |
| BASE-16 | pass | three copies replaced; the open ones are listed in the notes |
| BASE-32 | pass | D-MP-9: `decode_image` keeps its signature, no cancel |
| BASE-47 | pass | cmd.rs:246, fetch.rs:51, video.rs:54 keep their results |
| BASE-56 | pass | one small walk per format, no option; the fixes of F5 and F6 are one condition each |
| AC-8 | pass | crate half: F1 and F3 closed; the F5 file answers Broken in 0.8 s where memory allows |
| SEC-2 | fail | F5 |
| SEC-3 | pass | `contain` unchanged around the whole decode, raster.rs:39-46 |
| SEC-7 | pass | program.rs:10-18: absolute entries, regular and executable |

## Re-check round 2

Commit 833aec22. Tools used: Skill, Bash, SubagentHandback. No cargo command, no test run and no new probe: results come from reading the commit, image-webp 0.2.5 and zune-jpeg 0.5.15, and from the source and log of the developer's probe.

| Finding | State | Evidence |
|---|---|---|
| F5 (rest of F2) | fixed | container.rs `check_webp`: after `ALPH` the next chunk is read as "VP8 " whatever its name. `next + 8 <= frame.size` is `chunk_size_rounded + 32 <= anmf_size`, exactly the opposite of the decoder's error in decoder.rs:815. The decoder's second test (line 828) only refuses more. Probe log: 825 of 300 000 files passed the check and allocated over 4 MiB before, 0 after |
| F6 | fixed | container.rs `jpeg_picture`: a marker counts only when the last filling byte is FF, the same as `last_byte` in decoder.rs:444-462; the comment is right now. `at` is at least 3 there and always moves on. Probe log: 1 832 of 19 053 files lost before, 0 after, no pixel differs |

### The developer's table against image-webp 0.2.5
Every read of a chunk header and every use of the chunk map in decoder.rs was compared. The table is complete and right for what F5 was about: line 827 is the only place where content is decoded by position alone.
- The second chunk after a first one that is not `ALPH` is no longer checked. That is safe: `read_frame` reads nothing more there. In a still file with an `ANMF`, only a `VP8L` from there can become the picture, and `LosslessDecoder::decode_frame` compares its size with the canvas before it reserves tables.
- Good files still open: the walk refuses only a size of 0 or over the limits, at places where a valid file holds a real picture or canvas. A frame with alpha only no longer makes the next frame count as a picture. The new test covers both.
- The 545 files the probe reports as refused although a picture shows carry such a size in a damaged part. Accepted, same as in round 1.

### New findings
None.

### Tests (by reading)
- `short_frame[48]` is the low byte of the frame size (12 + 18 + 14 + 4). With 45 bytes the decoder still decodes the picture, so the case tests what its name says.
- All three new header cases answer Broken without the fix. The frame with alpha only (32 bytes) ends the animation in the decoder with one frame, `truncated` false.
- The bytes added to `noisy` fail without the F6 fix.

### Files read
| File | State |
|---|---|
| .ai-dev-team/workspace/04_dev_MP-2.md | read (Fix round 2) |
| .ai-dev-team/workspace/review_MP-2.md | read (own report) |
| .ai-dev-team/workspace/review_MP-3.md | not read, report of another task |
| .ai-dev-team/workspace/review_MP-4A.md | not read, report of another task |
| crates/vr-media/src/raster/container.rs | read |
| crates/vr-media/src/raster/tests.rs | read (diff) |

### Rule check MP-2, round 2
SEC-n is SEC-MP-n. Tests were not run (batch mode).

| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | two conditions in container.rs and their tests, no other code |
| BASE-3 | pass | each fix has a case that fails without it (reasoned) |
| BASE-6 | pass | new comments: English, at most 2 lines, each names a trap, no history |
| BASE-9 | pass | every picture size image-webp decodes by is checked first; F5 closed |
| BASE-56 | pass | one condition for each finding, no new helper or option |
| AC-8 | pass | crate half: the F5 files answer TooLarge at once; the damaged JPEG of F6 is shown again |
| SEC-2 | pass | F1, F2 with F5, and F3 closed; the lossless tables stay as the known limit D-MP-10, which names 1.25 GiB now |

APPROVED MP-2 (round 2)
