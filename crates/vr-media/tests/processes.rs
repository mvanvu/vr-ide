//! The cases that start real programs: this binary as the SVG child, fake tools written as
//! scripts, and the machine's own ffmpeg. They run one after the other in one process, so the
//! children left can be counted, and no fork happens while a script is still open for writing.

use std::ffi::OsStr;
use std::fs;
use std::net::TcpListener;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use vr_core::testutil::{procfs, tie_to_test};
use vr_media::{Cover, Image, MediaError, Tools, render_svg, svg_child_if_asked, video_cover_with};

const CASES: &[(&str, fn())] = &[
    ("svg_is_drawn_by_the_child", svg_is_drawn_by_the_child),
    ("hostile_svg_ends_in_time", hostile_svg_ends_in_time),
    ("svg_answers_must_be_exact", svg_answers_must_be_exact),
    (
        "a_hanging_svg_child_is_cancelled",
        a_hanging_svg_child_is_cancelled,
    ),
    (
        "tools_get_the_reviewed_arguments",
        tools_get_the_reviewed_arguments,
    ),
    (
        "an_older_build_is_asked_again",
        an_older_build_is_asked_again,
    ),
    (
        "a_failed_probe_is_not_repeated",
        a_failed_probe_is_not_repeated,
    ),
    ("nothing_starts_after_cancel", nothing_starts_after_cancel),
    (
        "cancel_ends_the_tool_and_its_child",
        cancel_ends_the_tool_and_its_child,
    ),
    (
        "one_deadline_covers_both_tools",
        one_deadline_covers_both_tools,
    ),
    ("floods_are_bounded", floods_are_bounded),
    ("cover_bytes_must_be_exact", cover_bytes_must_be_exact),
    (
        "a_left_over_grandchild_is_ended",
        a_left_over_grandchild_is_ended,
    ),
    ("tools_end_with_the_ide", tools_end_with_the_ide),
    ("real_ffmpeg_makes_covers", real_ffmpeg_makes_covers),
    ("real_ffmpeg_turns_the_cover", real_ffmpeg_turns_the_cover),
    (
        "real_ffmpeg_follows_no_playlist",
        real_ffmpeg_follows_no_playlist,
    ),
];

/// Reached only when something waits for ever.
const HANG_GUARD: Duration = Duration::from_secs(60);
const HELPER_ARG: &str = "--hang-in-a-cover";

fn main() -> ExitCode {
    if let Some(code) = svg_child_if_asked() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, dir] = &args[..]
        && mode == HELPER_ARG
    {
        let _ = cover(&tools_in(Path::new(dir)), &Path::new(dir).join("video"));
        return ExitCode::FAILURE;
    }
    run_cases(&args)
}

/// The part of the usual test arguments that chooses cases.
fn run_cases(args: &[String]) -> ExitCode {
    let (mut wanted, mut skipped) = (Vec::new(), Vec::new());
    let (mut exact, mut list, mut ignored) = (false, false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--exact" => exact = true,
            "--list" => list = true,
            "--ignored" => ignored = true,
            "--skip" => skipped.extend(args.next()),
            "--test-threads" | "--format" | "--color" | "--logfile" | "-Z" => {
                args.next();
            }
            _ if arg.starts_with('-') => {}
            _ => wanted.push(arg),
        }
    }
    let names = |name: &str, given: &String| {
        if exact {
            name == given
        } else {
            name.contains(given.as_str())
        }
    };
    let chosen = CASES.iter().filter(|(name, _)| {
        !ignored
            && (wanted.is_empty() || wanted.iter().any(|w| names(name, w)))
            && !skipped.iter().any(|s| names(name, s))
    });
    let (mut passed, mut failed) = (0, 0);
    for (name, case) in chosen {
        if list {
            println!("{name}: test");
            continue;
        }
        let ok = catch_unwind(|| {
            case();
            no_child_left();
        });
        println!(
            "test {name} ... {}",
            if ok.is_ok() { "ok" } else { "FAILED" }
        );
        if ok.is_ok() {
            passed += 1;
        } else {
            failed += 1;
        }
    }
    if !list {
        println!("test result: {passed} passed; {failed} failed");
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(101)
    }
}

fn no_child_left() {
    let tasks = Path::new("/proc/self/task");
    let left = procfs::settled_listing(tasks, true, HANG_GUARD)
        .unwrap()
        .pids;
    assert!(left.is_empty(), "child processes left: {left:?}");
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + HANG_GUARD;
    while !done() {
        assert!(Instant::now() < until, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A pid that a fake left behind as the target of a link; it may not write files.
fn recorded_pid(dir: &Path, name: &str) -> Option<String> {
    let target = fs::read_link(dir.join(name)).ok()?;
    Some(target.to_str().unwrap().to_owned())
}

fn wait_for_end(pid: &str) {
    wait_until("the process ends", || {
        // Its new parent may take a while to reap it.
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        stat.rsplit_once(')')
            .is_none_or(|(_, rest)| rest.trim_start().starts_with(['Z', 'X']))
    });
}

const PROBE_ANSWER: &str =
    r#"echo '{"streams":[{"width":4,"height":4}],"format":{"duration":"2.5"}}'"#;
/// 4 x 4 pixels.
const COVER_LEN: usize = 64;

/// Two scripts and a video whose bytes are the pixels of a 4 x 4 picture.
struct Fakes {
    dir: TempDir,
    tools: Tools,
    video: PathBuf,
}

fn tools_in(dir: &Path) -> Tools {
    Tools {
        ffprobe: dir.join("ffprobe"),
        ffmpeg: dir.join("ffmpeg"),
    }
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let file = dir.join(name);
    let body = tie_to_test(&body.replace("@DIR@", dir.to_str().unwrap()));
    fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    file
}

/// Every start leaves its arguments, joined with `|`, as the target of `<name>.<n>`.
fn fakes(ffprobe: &str, ffmpeg: &str) -> Fakes {
    let dir = tempfile::tempdir().unwrap();
    for (name, body) in [("ffprobe", ffprobe), ("ffmpeg", ffmpeg)] {
        let record = format!(
            "n=1; while [ -h @DIR@/{name}.$n ]; do n=$((n+1)); done\n\
             (IFS='|'; ln -s -- \"$*\" @DIR@/{name}.$n)\n"
        );
        script(dir.path(), name, &(record + body));
    }
    let video = dir.path().join("video");
    fs::write(&video, video_bytes()).unwrap();
    Fakes {
        tools: tools_in(dir.path()),
        dir,
        video,
    }
}

fn video_bytes() -> Vec<u8> {
    (0..COVER_LEN as u8).collect()
}

impl Fakes {
    fn cover(&self) -> Result<Cover, MediaError> {
        cover(&self.tools, &self.video)
    }

    /// The arguments of every start of the tool.
    fn starts(&self, tool: &str) -> Vec<String> {
        (1..)
            .map_while(|n| fs::read_link(self.dir.path().join(format!("{tool}.{n}"))).ok())
            .map(|args| args.to_str().unwrap().replace('|', " "))
            .collect()
    }
}

fn cover(tools: &Tools, video: &Path) -> Result<Cover, MediaError> {
    video_cover_with(tools, video, (100, 100), &AtomicBool::new(false))
}

/// Runs `work` and sets its flag once the fake has left the link `started`.
fn cancelled_once_started<T: Send>(
    dir: &Path,
    started: &str,
    work: impl FnOnce(&AtomicBool) -> T,
) -> T {
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            wait_until("the fake starts", || recorded_pid(dir, started).is_some());
            cancel.store(true, Ordering::Relaxed);
        });
        work(&cancel)
    })
}

fn draw(svg: &str, max: (u32, u32)) -> Result<Image, MediaError> {
    let program = Path::new("/proc/self/exe");
    render_svg(svg.as_bytes(), max, program, &AtomicBool::new(false))
}

fn svg(attributes: &str, content: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {attributes}>{content}</svg>"#
    )
}

fn svg_is_drawn_by_the_child() {
    let text = svg(
        r#"width="20" height="10""#,
        r#"<rect width="10" height="10" fill="red"/>"#,
    );
    let image = draw(&text, (100, 100)).unwrap();
    assert_eq!((image.format, image.width, image.height), ("SVG", 20, 10));
    let [frame] = &image.frames[..] else {
        panic!("one frame")
    };
    assert_eq!((frame.width, frame.height), (100, 50));
    assert_eq!(frame.rgba[..4], [255, 0, 0, 255]);
    assert_eq!(frame.rgba[99 * 4..100 * 4], [0; 4]);
    assert!(matches!(draw("<svg", (100, 100)), Err(MediaError::Broken)));
}

fn hostile_svg_ends_in_time() {
    let ten = r#"width="10" height="10""#;
    let mut laughs = String::from("<!DOCTYPE svg [<!ENTITY a0 \"ha\">");
    let mut uses = String::from(r#"<g id="u0"><path d="M0 0h1v1z"/></g>"#);
    for n in 1..40 {
        let one = format!("&a{};", n - 1);
        laughs += &format!("<!ENTITY a{n} \"{}\">", one.repeat(10));
        let one = format!(r##"<use xlink:href="#u{}"/>"##, n - 1);
        uses += &format!(r#"<g id="u{n}">{one}{one}</g>"#);
    }
    let laughs = format!("{laughs}]>{}", svg(ten, "<text>&a39;</text>"));
    let blurs = format!(
        r#"<filter id="b" filterUnits="userSpaceOnUse" x="0" y="0" width="10" height="10"><feGaussianBlur stdDeviation="3"/></filter>{}"#,
        r#"<rect width="10" height="10" filter="url(#b)"/>"#.repeat(1000)
    );
    // The start of a PNG that claims 50 000 x 50 000 pixels.
    let png = "%89PNG%0D%0A%1A%0A%00%00%00%0DIHDR%00%00%C3%50%00%00%C3%50%08%06%00%00%00";
    let bomb = format!(r#"<image width="10" height="10" xlink:href="data:image/png,{png}"/>"#);
    let nested = "<g>".repeat(100_000) + &"</g>".repeat(100_000);
    for (name, text) in [
        ("billion laughs", laughs),
        ("exponential use", svg(ten, &uses)),
        ("nested groups", svg(ten, &nested)),
        ("blurs", svg(ten, &blurs)),
        ("embedded picture", svg(ten, &bomb)),
        ("huge", svg(r#"width="1e30" height="10""#, "")),
        ("empty view box", svg(r#"viewBox="0 0 0 0""#, "")),
    ] {
        let start = Instant::now();
        let r = draw(&text, (4096, 4096));
        let took = start.elapsed();
        match r {
            Err(MediaError::Broken | MediaError::TooLarge | MediaError::TimedOut) => {}
            other => panic!("{name}: {:?}", other.map(|i| (i.width, i.height))),
        }
        // The limit is 10 s; the rest is room for a busy machine.
        assert!(took < Duration::from_secs(15), "{name}: {took:?}");
        no_child_left();
    }
}

fn svg_answers_must_be_exact() {
    let dir = tempfile::tempdir().unwrap();
    // 2 x 2 pixels, own size 40 x 40.
    let header = r"printf '\002\000\000\000\002\000\000\000\050\000\000\000\050\000\000\000'";
    let answer = |name: &str, body: String| {
        let program = script(dir.path(), name, &body);
        render_svg(b"<svg/>", (2, 2), &program, &AtomicBool::new(false))
    };
    let pixels = |n: usize| format!("{header}; head -c {n} /dev/zero");
    let image = answer("exact", pixels(16)).unwrap();
    assert_eq!((image.width, image.height), (40, 40));
    for (name, body) in [
        ("short", pixels(15)),
        ("long", pixels(17)),
        ("empty", "exit 0".into()),
        ("failed", pixels(16) + "; exit 1"),
        ("killed", pixels(16) + "; kill -9 $$"),
        ("endless", "exec cat /dev/zero".into()),
    ] {
        assert!(
            matches!(answer(name, body), Err(MediaError::Broken)),
            "{name}"
        );
    }
}

fn a_hanging_svg_child_is_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let hang = "ln -s $$ @DIR@/pid; exec @TEST_WAIT@";
    let program = script(dir.path(), "hang", hang);
    let r = cancelled_once_started(dir.path(), "pid", |cancel| {
        render_svg(b"<svg/>", (2, 2), &program, cancel)
    });
    assert!(matches!(r, Err(MediaError::Cancelled)));
}

fn probe_line(protocol: &str, input: &str) -> String {
    format!(
        "-v error -protocol_whitelist {protocol} -format_whitelist mov,matroska,avi \
         -max_streams 32 -max_pixels 37748736 -threads 2 -select_streams V:0 -show_entries \
         stream=width,height:stream_side_data=rotation:format=duration -of json -i {input}"
    )
}

fn cover_line(protocol: &str, input: &str) -> String {
    format!(
        "-hide_banner -nostdin -v error -protocol_whitelist {protocol} -format_whitelist \
         mov,matroska,avi -max_streams 32 -max_pixels 37748736 -threads 2 -i {input} \
         -map 0:V:0 -an -sn -dn -frames:v 1 -filter_threads 1 -vf scale=4:4 -pix_fmt rgba \
         -f rawvideo pipe:1"
    )
}

/// The probe reads the video to its end; the cover is the video's own bytes, so a shared
/// offset would leave it empty.
fn assert_whole_cover(cover: &Cover) {
    assert_eq!((cover.width, cover.height), (4, 4));
    assert_eq!(cover.duration, Some(Duration::from_millis(2500)));
    let frame = cover.frame.as_ref().expect("a cover");
    assert_eq!((frame.width, frame.height), (4, 4));
    assert_eq!(frame.rgba[..], video_bytes());
}

fn tools_get_the_reviewed_arguments() {
    let fakes = fakes(&format!("cat >/dev/null; {PROBE_ANSWER}"), "cat");
    assert_whole_cover(&fakes.cover().unwrap());
    assert_eq!(fakes.starts("ffprobe"), [probe_line("fd", "fd:")]);
    assert_eq!(fakes.starts("ffmpeg"), [cover_line("fd", "fd:")]);
}

fn an_older_build_is_asked_again() {
    let old = r#"case "$*" in *"-i fd:"*) cat >/dev/null; echo "fd:: Protocol not found" >&2; exit 1;; esac"#;
    let fakes = fakes(
        &format!("{old}\ncat >/dev/null; {PROBE_ANSWER}"),
        &format!("{old}\ncat"),
    );
    assert_whole_cover(&fakes.cover().unwrap());
    let file = ("file", "file:/proc/self/fd/0");
    assert_eq!(
        fakes.starts("ffprobe"),
        [probe_line("fd", "fd:"), probe_line(file.0, file.1)]
    );
    assert_eq!(
        fakes.starts("ffmpeg"),
        [cover_line("fd", "fd:"), cover_line(file.0, file.1)]
    );
}

fn a_failed_probe_is_not_repeated() {
    let fakes = fakes("echo 'Invalid data found' >&2; exit 1", "cat");
    assert!(matches!(fakes.cover(), Err(MediaError::Broken)));
    assert_eq!(fakes.starts("ffprobe").len(), 1);
    assert_eq!(fakes.starts("ffmpeg").len(), 0);
}

fn nothing_starts_after_cancel() {
    let fakes = fakes(PROBE_ANSWER, "cat");
    let r = video_cover_with(&fakes.tools, &fakes.video, (9, 9), &AtomicBool::new(true));
    assert!(matches!(r, Err(MediaError::Cancelled)));
    assert_eq!(fakes.starts("ffprobe").len(), 0);
}

fn cancel_ends_the_tool_and_its_child() {
    let hang = "@TEST_WAIT@ & ln -s $! @DIR@/pid; wait";
    for (ffprobe, ffmpeg) in [(hang, "cat"), (PROBE_ANSWER, hang)] {
        let fakes = fakes(ffprobe, ffmpeg);
        let r = cancelled_once_started(fakes.dir.path(), "pid", |cancel| {
            video_cover_with(&fakes.tools, &fakes.video, (9, 9), cancel)
        });
        assert!(matches!(r, Err(MediaError::Cancelled)));
        wait_for_end(&recorded_pid(fakes.dir.path(), "pid").unwrap());
        no_child_left();
    }
}

fn one_deadline_covers_both_tools() {
    let fakes = fakes(&format!("sleep 6; {PROBE_ANSWER}"), "exec @TEST_WAIT@");
    let start = Instant::now();
    assert!(matches!(fakes.cover(), Err(MediaError::TimedOut)));
    let took = start.elapsed();
    // A deadline of its own for each tool would make it at least 16 s.
    let expected = Duration::from_secs(10)..Duration::from_secs(16);
    assert!(expected.contains(&took), "{took:?}");
    assert_eq!(fakes.starts("ffmpeg").len(), 1);
}

/// The most memory this process ever held, in KiB.
fn peak_memory() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn floods_are_bounded() {
    let before = peak_memory();
    let noise = "head -c 268435456 /dev/zero >&2";
    let noisy = fakes(PROBE_ANSWER, &format!("{noise}; cat"));
    assert_whole_cover(&noisy.cover().unwrap());
    let endless = fakes("exec cat /dev/zero", "cat");
    assert!(matches!(endless.cover(), Err(MediaError::Broken)));
    assert_eq!(endless.starts("ffmpeg").len(), 0);
    let endless = fakes(PROBE_ANSWER, "exec cat /dev/zero");
    assert!(matches!(endless.cover(), Err(MediaError::Broken)));
    let grown = peak_memory() - before;
    assert!(grown < 64 * 1024, "{grown} KiB");
}

fn cover_bytes_must_be_exact() {
    let made = |ffmpeg: &str| fakes(PROBE_ANSWER, ffmpeg).cover();
    for n in [COVER_LEN - 1, COVER_LEN + 1] {
        let r = made(&format!("head -c {n} /dev/zero"));
        assert!(matches!(r, Err(MediaError::Broken)), "{n}");
    }
    // A video this ffmpeg cannot decode keeps its size and length.
    let cover = made("exit 1").unwrap();
    assert!(cover.frame.is_none());
    assert_eq!((cover.width, cover.height), (4, 4));
    assert_eq!(cover.duration, Some(Duration::from_millis(2500)));
}

fn a_left_over_grandchild_is_ended() {
    // It holds both pipes open after ffmpeg itself is gone.
    let fakes = fakes(PROBE_ANSWER, "@TEST_WAIT@ & ln -s $! @DIR@/pid; cat");
    assert_whole_cover(&fakes.cover().unwrap());
    wait_for_end(&recorded_pid(fakes.dir.path(), "pid").unwrap());
}

fn tools_end_with_the_ide() {
    // The fake lives as long as this process, not as long as the helper.
    let fakes = fakes("ln -s $$ @DIR@/pid; exec @TEST_WAIT@", "cat");
    let dir = fakes.dir.path();
    let mut helper = Command::new(std::env::current_exe().unwrap())
        .arg(HELPER_ARG)
        .arg(dir)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let started = catch_unwind(|| {
        wait_until("the fake starts", || recorded_pid(dir, "pid").is_some());
    });
    helper.kill().unwrap();
    helper.wait().unwrap();
    started.unwrap();
    wait_for_end(&recorded_pid(dir, "pid").unwrap());
}

/// The machine's own tools, or a printed line and `None`.
fn real_tools() -> Option<Tools> {
    let tools = Tools::find();
    if let Err(e) = &tools {
        println!("skipped: {e}");
    }
    tools.ok()
}

/// Runs the real ffmpeg to make a sample; false when this build cannot.
fn make(tools: &Tools, args: &[&str], file: &Path) -> bool {
    let made = Command::new(&tools.ffmpeg)
        .args(["-nostdin", "-v", "error", "-y"])
        .args(args)
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    if !made.status.success() {
        let why = String::from_utf8_lossy(&made.stderr).into_owned();
        println!("skipped {}: {why}", file.display());
    }
    made.status.success()
}

/// Two seconds of red, 64 x 48.
fn make_red(tools: &Tools, file: &Path) -> bool {
    let source = "color=c=red:size=64x48:rate=5:duration=2";
    make(tools, &["-f", "lavfi", "-i", source, "-c:v", "mpeg4"], file)
}

fn assert_red(cover: &Cover, size: (u32, u32)) {
    assert_eq!((cover.width, cover.height), size);
    let frame = cover.frame.as_ref().expect("a cover");
    assert_eq!((frame.width, frame.height), size);
    let middle = (size.1 / 2 * size.0 + size.0 / 2) as usize * 4;
    let [r, g, b, a] = frame.rgba[middle..middle + 4] else {
        unreachable!()
    };
    assert!(r > 200 && g < 50 && b < 50 && a == 255, "{r} {g} {b} {a}");
}

fn real_ffmpeg_makes_covers() {
    let Some(tools) = real_tools() else { return };
    let dir = tempfile::tempdir().unwrap();
    for ext in ["mp4", "mov", "mkv", "avi"] {
        let file = dir.path().join(format!("red.{ext}"));
        if !make_red(&tools, &file) {
            continue;
        }
        let seen = cover(&tools, &file).unwrap();
        assert_red(&seen, (64, 48));
        let length = seen.duration.expect("a length").as_secs_f64();
        assert!((1.5..2.5).contains(&length), "{ext}: {length}");
        if ext != "mp4" {
            continue;
        }
        let names: [&[u8]; 4] = [b"-i.mp4", b"http:x.mp4", b"a\xff.mp4", b"a\nb %d.mp4"];
        for name in names {
            let odd = dir.path().join(OsStr::from_bytes(name));
            fs::copy(&file, &odd).unwrap();
            assert_red(&cover(&tools, &odd).unwrap(), (64, 48));
        }
        let shrunk = video_cover_with(&tools, &file, (32, 32), &AtomicBool::new(false)).unwrap();
        let frame = shrunk.frame.unwrap();
        assert_eq!((frame.width, frame.height), (32, 24));
        assert_eq!((shrunk.width, shrunk.height), (64, 48));
    }
}

fn real_ffmpeg_turns_the_cover() {
    let Some(tools) = real_tools() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (flat, turned) = (dir.path().join("flat.mp4"), dir.path().join("turned.mp4"));
    if !make_red(&tools, &flat) {
        return;
    }
    let flat = flat.to_str().unwrap();
    let turn = ["-display_rotation", "90", "-i", flat, "-c", "copy"];
    if make(&tools, &turn, &turned) {
        assert_red(&cover(&tools, &turned).unwrap(), (48, 64));
    }
}

fn real_ffmpeg_follows_no_playlist() {
    let Some(tools) = real_tools() else { return };
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("red.mp4");
    if !make_red(&tools, &video) {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    for target in [
        video.display().to_string(),
        format!("file://{}", video.display()),
        format!("http://{address}/red.mp4"),
    ] {
        let hls =
            format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n{target}\n#EXT-X-ENDLIST\n");
        let concat = format!("ffconcat version 1.0\nfile '{target}'\n");
        let dash = format!(
            r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011"><Period><AdaptationSet mimeType="video/mp4"><Representation id="1" bandwidth="1000" width="64" height="48"><BaseURL>{target}</BaseURL></Representation></AdaptationSet></Period></MPD>"#
        );
        for (kind, text) in [("hls", hls), ("concat", concat), ("dash", dash)] {
            for ext in ["mp4", "mkv", "webm"] {
                let file = dir.path().join(format!("list.{ext}"));
                fs::write(&file, &text).unwrap();
                let shown = cover(&tools, &file).is_ok_and(|c| c.frame.is_some());
                assert!(!shown, "{kind} {ext} {target}");
            }
        }
    }
    let asked = listener.accept().map(|_| ()).map_err(|e| e.kind());
    assert_eq!(asked, Err(std::io::ErrorKind::WouldBlock));
}
