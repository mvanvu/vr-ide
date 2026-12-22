# Threat model: media preview (images, SVG, video cover + player link)

Scope: 01_spec-media.md AC-1..14, 02_plan-media.md. A desktop IDE on Linux; the attacker is whoever wrote a file in the opened folder (a cloned repo, a download) or runs the SSH server.
"Measured" = run on this machine with ffmpeg 8.0.1. "Read" = read in the source or man page. Everything else is a design choice.

## Assets
- A1 the user's files (the media file itself, unsaved text in other tabs). A crash or out-of-memory kill of the IDE costs A1.
- A2 local files and network position of the user (reads or requests caused by a file).
- A3 code execution as the user (decoders in C, desktop opener).
- A4 content of server files copied to this machine.

## Entry points
| Flow | Threat | Impact | Requirement |
|---|---|---|---|
| file bytes → raster decoder (in the IDE process) | pixel bomb, frame bomb, panic, zero-delay loop | A1 | SEC-MP-1, 2, 3 |
| SVG → usvg / resvg | `<image href="/any/path">` reads local files (default resolver, read); gzip bomb; `use` / filter / nested-image blow-up; render time cannot be cancelled | A1, A2 | SEC-MP-4, 5 |
| video → ffprobe / ffmpeg | playlist (HLS, concat, DASH) in a `.mp4` reads other files or the network; file name taken as option or URL; exhaustion; left-over process | A1, A2, A3 | SEC-MP-1, 6, 7, 8 |
| click → xdg-open → desktop player | file named `.mp4` with other content (playlist, desktop entry, script); name altered on the way | A2, A3 | SEC-MP-9, 10 |
| server file → private copy | readable by others, link planted, left behind, fills the disk | A4 | SEC-MP-11, 12 |
| media tab → save / reload / replace | empty placeholder text written over the file | A1 | SEC-MP-13, 14 |
| names, tool messages → screen | control and direction characters | display spoofing | SEC-MP-15 |

## Requirements

### Reading
- **SEC-MP-1 Only a regular file, opened once, size-checked first** (MP-2 helper, MP-3 images/SVG, MP-4 video). Open with `O_NONBLOCK | O_CLOEXEC`, links followed as for text files, then `fstat` on the descriptor: not a regular file → `Unsupported`; size over the limit → `TooLarge` before any byte is read or hashed; the read is still capped at limit + 1. Limits: local raster 64 MiB, SVG 8 MiB, any remote file 16 MiB (existing). A local video has no size limit (never read whole).
  Check: FIFO, `/dev/zero` link, folder, socket named `x.png` / `x.svg` / `x.mp4` answer within 1 s; a 10 GiB sparse `x.png` answers `TooLarge` within 1 s; a link to a good picture opens.

### Raster images (in process)
- **SEC-MP-2 Hard limits before allocation** (MP-2). Each side 1..=32 767; at most 67 108 864 pixels; `total_bytes()` of the decoder ≤ 256 MiB, computed with checked u64 math before the output buffer exists; `Limits.max_alloc` 512 MiB. PNG must be built with `PngDecoder::with_limits` (its `set_limits` does not reach the inner decoder); WebP, BMP and ICO ignore `max_alloc`, so the own check is the real one (read, image 0.25.10). Animation: frames taken one at a time, never `collect_frames()`; stop at 2 000 frames or 256 MiB of decoded frames, then show the first frame as a still picture. A frame delay under 20 ms becomes 100 ms.
  Check: header-only PNG/BMP/WebP/GIF/ICO claiming 32 768 px, 65 535×65 535 and w×h overflowing u32 → `TooLarge` with no large allocation; GIF with 100 000 frames ends inside the limits; zero-delay GIF wakes the loop at most 10 times per second.
- **SEC-MP-3 A decoder failure stays in its tab** (MP-2 catch, MP-3 workers and budget). Decode on a named worker inside `catch_unwind` → `Broken`; never on the UI thread, never through `place_jobs::run_on` for LOCAL (it runs on the UI thread). `panic = "abort"` stays out of the profiles. At most 2 decodes at once; an answer for a closed or changed tab is dropped. Decoded pixels of all tabs ≤ 512 MiB: hidden tabs are dropped oldest first and decoded again when shown. Session restore decodes only the visible tab.
  Check: injected panicking decoder → message in the tab, other tabs intact; truncated and bit-flipped samples of every format never panic out; 30 restored picture tabs → one decode.

### SVG
- **SEC-MP-4 An SVG reaches nothing outside its own bytes** (MP-2). Own `ImageHrefResolver`: `resolve_string` always `None` (the default opens any local path, FIFO included); `resolve_data` accepts only PNG, JPEG, GIF and WebP by MIME *and* magic, never `image/svg+xml` or `text/plain`. `resources_dir: None`. Parse with `Tree::from_str` after a UTF-8 check, never `from_data` (it unpacks gzip without a limit). Fonts: the system font database only, loaded only when the drawing has text; no font named by the file is opened. No HTTP client enters the dependency tree.
  Check: SVG with `href` to a readable local PNG (absolute, relative, `file://`), to a FIFO and to `http://127.0.0.1:<port>`: nothing drawn, no hang, no connection to the listener; file starting with `1f 8b` → `Broken`; `<!ENTITY x SYSTEM "file:///etc/passwd">` → no content shown; a plain `<!DOCTYPE svg PUBLIC …>` still renders.
- **SEC-MP-5 SVG is rendered in a child process that can be killed** (MP-2 worker and runner, MP-3 dispatch in main.rs). usvg caps nodes (1 000 000) and nesting (1024) but nothing caps filter work, embedded picture size or time, and a thread cannot be stopped; deep recursion or a failed allocation aborts the whole IDE, which `catch_unwind` cannot catch. So `/proc/self/exe` is started with one hidden argument, handled in `main` before settings, logging and `newest::start_target` (like the askpass child): SVG on stdin, size header + RGBA on stdout. Same launch and limits as SEC-MP-7 and 8, address space 2 GiB, CPU 10 s. Output box ≤ 4096×4096 and ≤ 16 777 216 pixels, each side ≥ 1; the parent accepts only a header inside the asked box followed by exactly `w*h*4` bytes. The SVG's own size is shown only when finite and between 1 and 1 000 000.
  Check: billion-laughs, exponential `use`, 100 000 nested `<g>`, 1000 stacked large blurs, embedded 50 000×50 000 PNG, `width="1e30"`, `viewBox="0 0 0 0"`: each ends in `Broken` / `TooLarge` / `TimedOut` within 11 s, no child left, the IDE keeps answering keys.

### ffmpeg / ffprobe
- **SEC-MP-6 The tools get a descriptor, never a name, and only three demuxers** (MP-2). The file opened under SEC-MP-1 is the child's stdin; the only input argument is `fd:`. No path, name or tag from the file reaches argv, which removes leading `-`, `http:x.mp4` (measured: ffprobe did try to resolve that host) and non-UTF-8 names. Exact calls (measured on mp4, mov, mkv, webm, avi; playlists refused):
  - `ffprobe -v error -protocol_whitelist fd -format_whitelist mov,matroska,avi -max_streams 32 -max_pixels 37748736 -threads 2 -select_streams V:0 -show_entries stream=width,height:stream_side_data=rotation:format=duration -of json -i fd:`
  - `ffmpeg -hide_banner -nostdin -v error -protocol_whitelist fd -format_whitelist mov,matroska,avi -max_streams 32 -max_pixels 37748736 -threads 2 -i fd: -map 0:V:0 -an -sn -dn -frames:v 1 -filter_threads 1 -vf scale=W:H -pix_fmt rgba -f rawvideo pipe:1`

  `matroska` also covers webm; `V` skips cover art; `-nostdin` is required because stdin is the video. Never pass `enable_drefs` or `use_absolute_path` (both off by default: external tracks of mov). Each child gets its own fresh descriptor (reopen `/proc/self/fd/N`): a shared offset breaks the second tool (measured). An older build that answers `Protocol not found` for `fd:` is run again with `-protocol_whitelist file -i file:/proc/self/fd/0`, everything else unchanged (measured on 8.0.1); no other fallback.
  Check: a fake tool records argv: equal to the lists above, no path in it; HLS, ffconcat and DASH text named `.mp4`, `.mkv`, `.webm` pointing at a local video and a local listener → no cover, no connection; files named `-i.mp4`, `http:x.mp4`, `a\xff.mp4` → cover.
- **SEC-MP-7 Clean launch** (MP-2; shared by ffmpeg, ffprobe and the SVG child). Tools are looked up in absolute `PATH` entries only, as `vr-git::find_git` does, and started by absolute path with `cwd=/`. `env_clear`, then only `PATH`, `LD_LIBRARY_PATH`, `HOME`, `XDG_DATA_HOME`, `XDG_DATA_DIRS` when set, and `LC_ALL=C` (`FFREPORT` would write a file; measured). Only descriptors 0–2 are open in the child. `pre_exec`: `setsid`, `PR_SET_PDEATHSIG(KILL)` with the parent check of `vr-remote::spawn_session` (the starting thread must outlive the child), `RLIMIT_CORE 0`, `RLIMIT_FSIZE 0`, `RLIMIT_AS` 3 GiB for the tools (8K H.264 and HEVC worked at 2 GiB with 2 threads; 1 GiB failed even for a small file; measured).
  Check: fake tool prints its environment, cwd, limits, session id and `/proc/self/fd`; `PATH=.:rel:` with an executable `ffmpeg` in the workspace → `ToolMissing`; after `kill -9` of the parent process no child is left within 1 s.
- **SEC-MP-8 Bounded and always ended** (MP-2; MP-4 sets `cancel`). One 10 s wall deadline for probe + cover; at most 2 covers at once. ffprobe stdout ≤ 64 KiB; ffmpeg stdout exactly `W*H*4`, one byte more or less → `Broken`; stderr drained all the time, last 8 KiB kept. `W`,`H` are computed here in u64, each 1..=4096 (`scale=0` means "source size", measured) with `W*H` ≤ 16 777 216; probe sizes of 0 or above 37 748 736 pixels → no cover. Duration through `Duration::try_from_secs_f64`; NaN, infinite, negative or over 1000 h → unknown (`from_secs_f64` panics). On cancel, tab close, workspace switch, quit, deadline or bad output: SIGKILL to the group within 200 ms, then `wait`. The desktop player is never in that group.
  Check: fake tools that hang, flood stdout, flood stderr with 1 GiB, start a grandchild, or print `1e999` / `N/A`: result inside the deadline, no process or zombie left, memory stays flat.

### Opening in the desktop's player
- **SEC-MP-9 Only a real video, only on a user's click** (MP-4). Right before each launch the file is opened under SEC-MP-1 and its first 12 bytes must be a container of the list: bytes 4–8 one of `ftyp moov mdat free skip wide pnot`, or `1A 45 DF A3`, or `RIFF????AVI `. Otherwise nothing is started and the tab says it is not a video file. The desktop picks the program by name and/or content, and players follow playlists whatever the name, so an extension check alone hands `.m3u` text, a `[Desktop Entry]` or a script to a program that acts on it. Nothing launches by opening the tab, session restore, reload, hover or key repeat; one launch per click with a 1 s pause.
  Check: `.mp4` files holding `#EXTM3U`, `ffconcat`, `[Desktop Entry]`, `#!/bin/sh`, `<?xml`, ELF, and an empty file → opener not called; restoring a session with a video tab → opener not called.
- **SEC-MP-10 The opener gets exactly that file** (MP-4). One argument, no shell: `file://` + the absolute path with every byte except `A-Z a-z 0-9 / - _ . ~` percent-encoded, built from the raw bytes (never lossy text). Not a bare path: the URL form is safe for every byte. For an SSH tab it is always the private copy, never the server path. `xdg-open` is looked up in absolute `PATH` entries and started with `cwd=/`; the user's environment stays (minus `BROWSER`, as today), stdio `/dev/null`, own process group, reaped on its thread.
  Check: names with space, `%20`, `#`, `?`, `;`, `$(id)`, quotes, backslash, newline inside, leading `-`, `\xff` decode back to the same bytes; `xdg-open` in the workspace with `PATH=.` is not started; closing the tab and quitting leave a fake player running.

### Private copy of a remote video
- **SEC-MP-11 Private from the first byte** (MP-4). Folder `$XDG_RUNTIME_DIR/vr-ide/media-<random>/`, falling back to `$XDG_CACHE_HOME` or `~/.cache`; checked with `session::private_dir` (0700, own, not a link). File `video-<n>.<ext>`: extension from the fixed video list, nothing else from the server's name; `create_new` + `O_NOFOLLOW`, mode 0600. A failed or short write removes the file.
  Check: modes under umask 000; a link planted at the folder or the file name is refused; a server name of `../../x.mp4` or with control characters changes nothing.
- **SEC-MP-12 Removed at the end, swept after a crash, bounded** (MP-4). One copy per (place, path, version), reused on reopening; all copies ≤ 256 MiB, the oldest removed first (a player holding it open keeps reading). Removed on normal quit, on SIGTERM and on loop failure. Each run holds an exclusive lock on a file in its folder; a later start, on a worker, removes only `media-*` folders that are own, real folders and whose lock is free — never by process id, never following links.
  Check: two IDEs running: starting the second keeps the first one's copies; `kill -9`, then start → folder gone; a `media-x` link to a home folder is left alone; reopening one video 50 times → one file.

### Never writing the media file
- **SEC-MP-13 The placeholder cannot be saved, by type** (MP-3). Backing document = `Document::from_bytes(path, Vec::new(), 0)` (`Backing::External`: every local disk write returns `NotLocal`) with `read_only = true` (`to_bytes` refuses the remote route), for LOCAL too, plus a media mark on the `View`. On a marked tab `save_doc`, `save_as`, `save_as_doc`, `start_save`, `keep_mine`, `prompt_external_change`, `prompt_deleted`, format and project replace return first with the plain message or do nothing; no "keep mine / overwrite" question can open.
  Check: for LOCAL and SSH, with the file unchanged, changed and deleted on disk: every editing and saving command, slash command, paste, drop and save-on-quit leaves bytes, mtime and inode identical (or the file absent), recovery folder empty, `is_modified()` false.
- **SEC-MP-14 Reload and "open as" never turn the placeholder into an editable document** (MP-3 reload, MP-4 switch). Today `Document::reload` and `place_jobs::apply_fresh` load the text and reset `read_only`; an SVG is valid text, so a changed SVG would become an editable document hidden behind the picture. `recheck`, `after_disk_check`, `reload_doc`, `recheck_at` and `reload_remote` branch on the media mark to the media loader before touching the document. "Open as text" replaces the placeholder with a document freshly opened by the normal route and never flips flags on the old one; "Open as picture" on a modified text tab is refused with a message. One path has one tab at any time.
  Check: SVG picture tab, change the file on disk, type and save → bytes are the changed ones, tab still read-only; the same over SSH; open as text, edit, "Open as picture" → refused and the edit is kept; text → picture → text on a clean tab keeps the file identical.

### Shown text
- **SEC-MP-15 Nothing from the file or tool is printed raw** (MP-3, MP-4). File, folder and server names go through `ui::safe_text::sanitize`; the format name is a fixed string; stream tags and titles are not requested; tool stderr is never shown in the tab and is sanitized when logged.
  Check: names with `ESC ]0;`, U+202E, newline and `\xff` in the tab, info line, messages and `--tui` output hold no control character.

## Contract changes
1. **`render_svg`** (SEC-MP-5): `render_svg(bytes: &[u8], max: (u32, u32), program: &Path, cancel: &AtomicBool) -> Result<Image, MediaError>`, plus `pub fn svg_child_if_asked() -> Option<i32>` that vr-ide's `main` calls first. MP-3's files gain `crates/vr-ide/src/main.rs`. Tests inject a fake program and call the inner render function directly.
2. **`Image`** gains `pub truncated: bool` (animation over the limits, first frame only; SEC-MP-2).
3. **New `vr_media::open_regular(path: &Path) -> Result<File, MediaError>`** (SEC-MP-1), used by `video_cover`, SEC-MP-9 and local pictures. `video_cover` keeps its signature.
4. **Local pictures do not use `WorkspaceFs::read_bytes`** as it is: it refuses a link at the path (a linked picture would fail while a linked text file opens) and hashes the whole file before applying the limit. Add `WorkspaceFs::read_media(path, max, allow_outside)`: local = `open_regular` + limit; server = the existing read, with the "link leads outside" question kept. This touches `crates/vr-fs/src/place.rs` and `crates/vr-remote/src/fs.rs`, which no task lists yet.
5. **Loading does not go through `place_jobs::run_on` for LOCAL** (it runs on the UI thread); the media tab has its own worker for both places. For AC-11 over SSH compare the version returned by the read: `check_doc` has no token for a file opened this way and would always say "changed".
6. **`links.rs`**: the opener takes the target as `OsStr` and an absolute program path (SEC-MP-10).

## New dependencies (MP-2)
`image` (only png, jpeg, gif, webp, bmp, ico features, no default features) and `resvg` / `usvg`. 0.45.x fits the locked tiny-skia 0.11.4, fontdb 0.23.0 and roxmltree 0.20.0; the statements on usvg above were read in 0.45.1 — check them again if another version is taken. Run the project's dependency audit once after the lockfile changes.

## Accepted risks
- A memory-safety bug in the user's own ffmpeg or player runs as the user. Reduced (three demuxers, no names, no inherited secrets, no file writes), not sandboxed.
- The file can be swapped between the check of SEC-MP-9 and the player opening it; whoever can do that already writes in the user's folder.
- A genuine video may make the user's player do what it does for any video opened from the file manager.
- An SVG with text may look different when a font is missing.
