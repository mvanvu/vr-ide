//! A video's first frame, made by the ffprobe and ffmpeg already on the machine. They get the
//! open file on their stdin, never its name, and may read only that and three container formats.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::launch::{Done, Job, RUN_TIME, run};
use crate::{Frame, MediaError};

const MAX_SIDE: u32 = 4096;
/// The same number stands in the tools' own arguments.
const MAX_VIDEO_PIXELS: u64 = 37_748_736;
const MAX_DURATION: Duration = Duration::from_secs(1000 * 60 * 60);
const MAX_PROBE_ANSWER: usize = 64 * 1024;
/// 8K video fails under 1 GiB of address space.
const MEMORY: u64 = 3 << 30;
const AT_ONCE: usize = 2;

/// What is known about a video. Its frame may be missing while the rest is there.
#[derive(Clone, Debug)]
pub struct Cover {
    pub frame: Option<Frame>,
    /// The video's own size as it is shown, turned if the file says so; 0 x 0 when unknown.
    pub width: u32,
    pub height: u32,
    pub duration: Option<Duration>,
}

/// Absolute paths of the two programs.
#[derive(Clone, Debug)]
pub struct Tools {
    pub ffprobe: PathBuf,
    pub ffmpeg: PathBuf,
}

impl Tools {
    /// Looks in the absolute entries of `PATH` only: a relative one would name a file of the
    /// opened project.
    pub fn find() -> Result<Self, MediaError> {
        Self::find_in(&std::env::var_os("PATH").unwrap_or_default())
    }

    fn find_in(path: &OsStr) -> Result<Self, MediaError> {
        let tool = |name: &'static str| {
            path.as_bytes()
                .split(|&b| b == b':')
                .map(|dir| Path::new(OsStr::from_bytes(dir)))
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(name))
                .find(|file| {
                    file.metadata()
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                })
                .ok_or(MediaError::ToolMissing(name))
        };
        Ok(Self {
            ffmpeg: tool("ffmpeg")?,
            ffprobe: tool("ffprobe")?,
        })
    }
}

/// The first frame of a local video, shrunk to fit into `max` (device pixels, at most 4096 a
/// side). Blocking: waits while two other covers are being made, then takes at most 10 s.
/// Setting `cancel` ends it and its programs promptly.
pub fn video_cover(path: &Path, max: (u32, u32), cancel: &AtomicBool) -> Result<Cover, MediaError> {
    let file = open(path)?;
    cover(&Tools::find()?, &file, max, cancel)
}

/// [`video_cover`] with the given programs instead of those in `PATH`.
pub fn video_cover_with(
    tools: &Tools,
    path: &Path,
    max: (u32, u32),
    cancel: &AtomicBool,
) -> Result<Cover, MediaError> {
    cover(tools, &open(path)?, max, cancel)
}

fn open(path: &Path) -> Result<File, MediaError> {
    vr_core::open_regular(path).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidInput => MediaError::Unsupported,
        _ => MediaError::Io(e),
    })
}

fn cover(
    tools: &Tools,
    file: &File,
    max: (u32, u32),
    cancel: &AtomicBool,
) -> Result<Cover, MediaError> {
    static TURNS: Turns = Turns::new();
    let _turn = TURNS.take(cancel)?;
    let deadline = Instant::now() + RUN_TIME;

    let probed = run_tool(
        &tools.ffprobe,
        probe_args,
        file,
        MAX_PROBE_ANSWER,
        deadline,
        cancel,
    )?;
    if !probed.status.success() {
        return Err(MediaError::Broken);
    }
    let known = read_probe(&probed.stdout)?;
    let mut cover = Cover {
        frame: None,
        width: known.width,
        height: known.height,
        duration: known.duration,
    };
    let pixels = u64::from(known.width) * u64::from(known.height);
    if pixels == 0 || pixels > MAX_VIDEO_PIXELS {
        return Ok(cover);
    }
    let (width, height) = fit((known.width, known.height), max);
    let length = width as usize * height as usize * 4;
    let made = run_tool(
        &tools.ffmpeg,
        |protocol, input| cover_args(protocol, input, (width, height)),
        file,
        length,
        deadline,
        cancel,
    )?;
    // Nothing at all is a video this ffmpeg cannot decode: its size and length still count.
    if !made.stdout.is_empty() {
        if made.stdout.len() != length {
            return Err(MediaError::Broken);
        }
        cover.frame = Some(Frame {
            width,
            height,
            rgba: Arc::from(made.stdout),
            delay: Duration::ZERO,
        });
    }
    Ok(cover)
}

/// Runs a tool on the open file; `args` gets the protocol to allow and the input to name.
fn run_tool(
    program: &Path,
    args: impl Fn(&str, &str) -> Vec<String>,
    file: &File,
    max_stdout: usize,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<Done, MediaError> {
    let start = |protocol, input| {
        // Opened anew for every start: a duplicate would share its offset with the tool before,
        // which left it somewhere inside the file.
        let stdin = File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let job = Job {
            program,
            args: &args(protocol, input),
            stdin,
            memory: MEMORY,
            cpu_seconds: None,
            max_stdout,
            deadline,
        };
        run(job, cancel)
    };
    let done = start("fd", "fd:")?;
    let refused = b"Protocol not found";
    if done.status.success() || !done.stderr.windows(refused.len()).any(|w| w == refused) {
        return Ok(done);
    }
    // A build from before the fd protocol.
    start("file", "file:/proc/self/fd/0")
}

fn probe_args(protocol: &str, input: &str) -> Vec<String> {
    words(&[
        &["-v", "error", "-protocol_whitelist", protocol],
        &LIMITS,
        &["-select_streams", "V:0", "-show_entries"],
        &["stream=width,height:stream_side_data=rotation:format=duration"],
        &["-of", "json", "-i", input],
    ])
}

fn cover_args(protocol: &str, input: &str, (width, height): (u32, u32)) -> Vec<String> {
    let scale = format!("scale={width}:{height}");
    words(&[
        // Without -nostdin it would read the video as its keyboard.
        &["-hide_banner", "-nostdin", "-v", "error"],
        &["-protocol_whitelist", protocol],
        &LIMITS,
        &["-i", input, "-map", "0:V:0", "-an", "-sn", "-dn"],
        &["-frames:v", "1", "-filter_threads", "1", "-vf", &scale],
        &["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"],
    ])
}

const LIMITS: [&str; 8] = [
    "-format_whitelist",
    "mov,matroska,avi",
    "-max_streams",
    "32",
    "-max_pixels",
    "37748736",
    "-threads",
    "2",
];

fn words(parts: &[&[&str]]) -> Vec<String> {
    parts.iter().copied().flatten().map(|&s| s.into()).collect()
}

/// The size as shown and the length; 0 x 0 and `None` where ffprobe did not say.
#[derive(Debug, PartialEq)]
struct Known {
    width: u32,
    height: u32,
    duration: Option<Duration>,
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    format: Format,
}

// Loose values: ffprobe writes numbers as numbers, as strings or as "N/A".
#[derive(Deserialize)]
struct Stream {
    #[serde(default)]
    width: Value,
    #[serde(default)]
    height: Value,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Deserialize)]
struct SideData {
    #[serde(default)]
    rotation: Value,
}

#[derive(Default, Deserialize)]
struct Format {
    #[serde(default)]
    duration: Value,
}

fn read_probe(json: &[u8]) -> Result<Known, MediaError> {
    let probe: Probe = serde_json::from_slice(json).map_err(|_| MediaError::Broken)?;
    let duration = number(&probe.format.duration)
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .filter(|d| *d <= MAX_DURATION);
    let (mut width, mut height) = (0, 0);
    if let Some(stream) = probe.streams.first() {
        let side = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
        if let (Some(w), Some(h)) = (side(&stream.width), side(&stream.height))
            && w > 0
            && h > 0
        {
            (width, height) = (w, h);
        }
        let angle = stream
            .side_data_list
            .iter()
            .find_map(|s| number(&s.rotation));
        if angle.is_some_and(is_quarter_turn) {
            (width, height) = (height, width);
        }
    }
    Ok(Known {
        width,
        height,
        duration,
    })
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

/// The angles at which ffmpeg swaps the sides; it turns by any other angle inside the frame.
fn is_quarter_turn(degrees: f64) -> bool {
    let angle = degrees.rem_euclid(360.0);
    (angle - 90.0).abs() < 1.0 || (angle - 270.0).abs() < 1.0
}

/// The largest size of the same proportions inside `max`, never above the video's own and at
/// least one pixel a side.
fn fit(own: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let (width, height) = (u64::from(own.0), u64::from(own.1));
    let max_width = u64::from(max.0.clamp(1, MAX_SIDE));
    let max_height = u64::from(max.1.clamp(1, MAX_SIDE));
    let share = |side: u64, of: u64, by: u64| ((side * of + by / 2) / by).max(1);
    let (width, height) = if width <= max_width && height <= max_height {
        (width, height)
    } else if width * max_height > height * max_width {
        (max_width, share(height, max_width, width))
    } else {
        (share(width, max_height, height), max_height)
    };
    // Both are at most 4096 here.
    (width as u32, height as u32)
}

/// Lets two covers be made at once: each may take 3 GiB of address space and two threads.
struct Turns {
    taken: Mutex<usize>,
    freed: Condvar,
}

struct Turn<'a>(&'a Turns);

impl Turns {
    const fn new() -> Self {
        Self {
            taken: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    fn take(&self, cancel: &AtomicBool) -> Result<Turn<'_>, MediaError> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            if *taken < AT_ONCE {
                *taken += 1;
                return Ok(Turn(self));
            }
            // Setting `cancel` wakes nobody, so the wait looks at it now and then.
            taken = self
                .freed
                .wait_timeout(taken, Duration::from_millis(20))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.taken.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.freed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROBE: &str = "-v error -protocol_whitelist fd -format_whitelist mov,matroska,avi \
        -max_streams 32 -max_pixels 37748736 -threads 2 -select_streams V:0 -show_entries \
        stream=width,height:stream_side_data=rotation:format=duration -of json -i fd:";

    #[test]
    fn the_arguments_are_exactly_the_reviewed_ones() {
        assert_eq!(probe_args("fd", "fd:").join(" "), PROBE);
        assert_eq!(
            cover_args("fd", "fd:", (640, 360)).join(" "),
            "-hide_banner -nostdin -v error -protocol_whitelist fd -format_whitelist \
             mov,matroska,avi -max_streams 32 -max_pixels 37748736 -threads 2 -i fd: -map 0:V:0 \
             -an -sn -dn -frames:v 1 -filter_threads 1 -vf scale=640:360 -pix_fmt rgba \
             -f rawvideo pipe:1"
        );
        assert!(LIMITS.contains(&MAX_VIDEO_PIXELS.to_string().as_str()));
    }

    fn known(json: &str) -> Known {
        read_probe(json.as_bytes()).unwrap()
    }

    fn size(stream: &str) -> (u32, u32) {
        let known = known(&format!(r#"{{"streams":[{{{stream}}}]}}"#));
        (known.width, known.height)
    }

    #[test]
    fn the_probe_answer_gives_the_size_as_shown_and_the_length() {
        // As ffprobe 8.0.1 prints it.
        let seen = known(
            r#"{ "programs": [ ], "stream_groups": [ ],
                 "streams": [ { "width": 64, "height": 48 } ],
                 "format": { "duration": "2.500000" } }"#,
        );
        let expected = Known {
            width: 64,
            height: 48,
            duration: Some(Duration::from_millis(2500)),
        };
        assert_eq!(seen, expected);
        let turned = |angle: &str| {
            size(&format!(
                r#""width":64,"height":48,"side_data_list":[{{}},{{"rotation":{angle}}}]"#
            ))
        };
        for angle in ["90", "-90", "270", "\"-90.0\"", "450"] {
            assert_eq!(turned(angle), (48, 64), "{angle}");
        }
        for angle in ["0", "180", "-180", "45", "\"N/A\"", "null"] {
            assert_eq!(turned(angle), (64, 48), "{angle}");
        }
    }

    #[test]
    fn odd_sizes_and_lengths_are_unknown() {
        for stream in [
            "",
            r#""width":64"#,
            r#""width":0,"height":48"#,
            r#""width":-64,"height":48"#,
            r#""width":4294967296,"height":48"#,
            r#""width":"N/A","height":"N/A""#,
        ] {
            assert_eq!(size(stream), (0, 0), "{stream}");
        }
        for duration in [
            "\"1e999\"",
            "\"inf\"",
            "\"NaN\"",
            "\"N/A\"",
            "\"-1\"",
            "\"3600001\"",
            "null",
            "[]",
        ] {
            let seen = known(&format!(r#"{{"format":{{"duration":{duration}}}}}"#));
            assert_eq!(seen.duration, None, "{duration}");
        }
        assert_eq!(known("{}").duration, None);
        assert!(matches!(read_probe(b"garbage"), Err(MediaError::Broken)));
        assert!(matches!(read_probe(b""), Err(MediaError::Broken)));
    }

    #[test]
    fn the_cover_fits_the_box_and_is_never_enlarged() {
        assert_eq!(fit((1920, 1080), (960, 960)), (960, 540));
        assert_eq!(fit((1080, 1920), (960, 960)), (540, 960));
        assert_eq!(fit((64, 48), (960, 960)), (64, 48));
        // `scale=0` would mean the source's own size.
        assert_eq!(fit((30_000, 1), (100, 100)), (100, 1));
        assert_eq!(fit((1, 30_000), (100, 100)), (1, 100));
        assert_eq!(fit((64, 48), (0, 0)), (1, 1));
        assert_eq!(fit((8192, 4096), (u32::MAX, u32::MAX)), (4096, 2048));
        assert_eq!(fit((u32::MAX, u32::MAX), (u32::MAX, 7)), (7, 7));
    }

    #[test]
    fn tools_come_only_from_absolute_path_entries() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, mode: u32| {
            let file = dir.path().join(name);
            std::fs::write(&file, "").unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
        };
        let here = std::env::current_dir().unwrap();
        // The same folder, named from the current one.
        let up = "../".repeat(here.components().count());
        let relative = format!("{up}{}", dir.path().strip_prefix("/").unwrap().display());
        let absolute = dir.path().display().to_string();
        let find = |path: &str| Tools::find_in(OsStr::new(path));

        assert!(matches!(find(""), Err(MediaError::ToolMissing("ffmpeg"))));
        put("ffmpeg", 0o755);
        put("ffprobe", 0o644);
        assert!(matches!(
            find(&absolute),
            Err(MediaError::ToolMissing("ffprobe"))
        ));
        put("ffprobe", 0o755);
        assert!(Path::new(&relative).join("ffmpeg").is_file());
        assert!(matches!(
            find(&format!(".::{relative}")),
            Err(MediaError::ToolMissing("ffmpeg"))
        ));
        let found = find(&format!(".::{relative}:{absolute}")).unwrap();
        assert_eq!(found.ffmpeg, dir.path().join("ffmpeg"));
        assert_eq!(found.ffprobe, dir.path().join("ffprobe"));
    }

    #[test]
    fn only_regular_files_are_opened() {
        let cancel = AtomicBool::new(false);
        let cover = |path: &Path| video_cover(path, (10, 10), &cancel);
        let dir = tempfile::tempdir().unwrap();
        for path in [dir.path(), Path::new("/dev/zero")] {
            assert!(matches!(cover(path), Err(MediaError::Unsupported)));
        }
        let missing = cover(&dir.path().join("none.mp4"));
        assert!(matches!(missing, Err(MediaError::Io(_))));
    }

    #[test]
    fn a_third_cover_waits_for_a_turn_and_can_be_cancelled() {
        let go = AtomicBool::new(false);
        let turns = Turns::new();
        assert!(matches!(
            turns.take(&AtomicBool::new(true)),
            Err(MediaError::Cancelled)
        ));
        let first = turns.take(&go).unwrap();
        let _second = turns.take(&go).unwrap();
        let (cancel, released) = (AtomicBool::new(false), AtomicBool::new(false));
        std::thread::scope(|s| {
            let third = s.spawn(|| turns.take(&cancel).map(drop));
            cancel.store(true, Ordering::Relaxed);
            assert!(matches!(third.join().unwrap(), Err(MediaError::Cancelled)));

            let third = s.spawn(|| {
                let turn = turns.take(&go);
                (released.load(Ordering::SeqCst), turn.map(drop))
            });
            released.store(true, Ordering::SeqCst);
            drop(first);
            assert!(matches!(third.join().unwrap(), (true, Ok(()))));
        });
        assert_eq!(*turns.taken.lock().unwrap(), 1);
    }
}
