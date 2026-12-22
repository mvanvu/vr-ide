# Review MP-2 (commit 79b84b6b)

CHANGES_REQUESTED MP-2

Tools used: Skill, Bash, SubagentHandback. No cargo command and no test run: results are a code reading of the crate and of the locked library sources. Two standalone `rustc` probes ran through `run-heavy.sh` (`qa-artifacts/MP-2-review/`, output in `probe.log`): the locked `gif` and `fdeflate` crates, not vr-media itself.

## Findings

### F1 [major / high] crates/vr-media/src/raster.rs:58 — CWE-409, SEC-2 (SEC-MP-2): a PNG inside an ICO is decoded without any memory limit
Data path: `x.ico` -> `IcoDecoder::new` -> `PngDecoder::new` = `with_limits(Limits::no_limits())` (image 0.25.10 `codecs/ico/decoder.rs`, `codecs/png.rs:43`) -> `parse_iccp_raw` -> `fdeflate::decompress_to_vec_bounded(buf, usize::MAX)` (png 0.18.1 `decoder/stream.rs:1726`).
Scenario: a small ICO holds a valid 16 x 16 PNG with an `iCCP` chunk of packed zeros. Measured: 1.0 MB of iCCP data from a plain compressor unpacks to 200 MiB with the limit png gets here (206 to 1; the deflate format allows about 1000 to 1). So a file of 64 MiB asks for 13 GiB or more, inside `IcoDecoder::new` and before `check_output`. The memory is written, so the IDE is killed for lack of memory or aborts. `catch_unwind` catches neither. `claimed_size` looks only at IHDR, which is harmless here.
Fix: pick the entry in raster.rs with the decoder's own rule (highest bit depth, then area). When it is a PNG, decode that slice through `PngDecoder::with_limits(.., limits())` and keep the format name "ICO"; leave only bitmap entries to `IcoDecoder`. Checking the entry with a limited decoder first does not help: png ignores the error of an oversized iCCP.
Test: extend `a_header_that_claims_too_much_*` with an ICO whose PNG entry has an iCCP chunk that unpacks to more than 512 MiB; the largest allocation must stay under the limit.

### F2 [major / medium] crates/vr-media/src/raster.rs:120, 199-213 — CWE-789, SEC-2 (SEC-MP-2): sizes inside a WebP container are trusted
Scenario A: a WebP of under 100 bytes has a VP8X header, a small picture chunk and an `EXIF` chunk header that claims 4 GiB. `decoder.orientation()` runs `vec![0; claimed]` (image-webp 0.2.5 `decoder.rs` `read_chunk`; its memory limit is `usize::MAX` and `image` does not expose it). Where the kernel refuses 4 GiB (strict overcommit, an address-space limit, or a machine with less memory and swap than that), the allocation failure aborts the IDE and is not catchable. Elsewhere the memory is reserved but not touched.
Scenario B: VP8X claims 1 x 1, the inner `VP8 ` chunk (still or first ANMF frame) claims 16 383 x 16 383. `claimed_size` sees only the canvas. The lossy decoder reserves about 400 MB and decodes 268 million pixels before it compares the sizes: four times the pixel limit, over the 256 MiB limit.
Fix: walk the RIFF chunks in `claimed_size`. Run `check_size` on every inner VP8 / VP8L header, also inside ANMF, and read the orientation only when the EXIF chunk ends inside the file.
Test: both files in the header test (`largest < 4 << 20`).

### F3 [major / medium] crates/vr-media/src/raster.rs:139-158 — CWE-400, AC-8, SEC-2: GIF frames larger than the canvas are not counted, and nothing ends the decode
Scenario: a GIF with a 1 x 1 canvas and frames of 11 500 x 11 500 pixels. `image` accepts each frame (its check is 512 MiB per frame) and decodes it whole, but `bytes` grows by only 4 per frame. Measured with the locked `gif` crate: such a frame packs into 51 KB and takes 0.49 s, and 1 308 of them fit in 64 MiB, so one file takes over 10 minutes of a full core (extrapolated from 5 frames) and holds over 600 MB. `decode_image` has no cancel, so closing the tab does not stop it. Two such files take both decode places (SEC-MP-3), and no other picture loads meanwhile.
Fix: a wall-clock limit in the `animation` loop (for example `RUN_TIME`), ending as `truncated` with the first frame like the other limits. Checking between frames is enough.
Test: the loop with an injected deadline that has passed after the first frame.

### F4 [minor] crates/vr-media/src/video.rs:54-66 — BASE-16: third copy of the safe PATH lookup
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

CHANGES_REQUESTED MP-2
