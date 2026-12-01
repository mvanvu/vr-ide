//! Docker categories (02_plan-cleanup.md §2, AC-C1', AC-C3, D128, D129, USER-4 exception 3).
//!
//! Only docker's own commands run, and only these: `image prune --force --filter until=<age>`
//! (dangling images only, one category row), `builder prune --force --filter until=<age>`,
//! `container rm <id>` and `image rm <id>` (no `-f`, no `-v`; docker itself refuses a running
//! container or an image in use). Volumes, `system prune` and `-a` have no code path at all,
//! and [`argv_safe`] refuses them should one ever be built.
//!
//! Docker is used only when its endpoint is a local socket this user may open: `DOCKER_HOST`,
//! else `docker context inspect` (vr-ide never reads docker's config file, D125). A root-only
//! socket (the user is not in the docker group) hides every docker category; sudo is never
//! used. Dangling images and build cache are regenerable and preselected; stopped containers
//! and tagged images may hold data and start unchecked (D128): nothing is removed before the
//! user's confirm (D129).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::time::Instant;

use serde_json::{Map, Value};
use vr_config::CleanupSettings;

use super::{
    Category, Cx, Item, Listing, Outcome, ProbeErr, Row, act, display, listed, log_listings,
    preselected, probe, resolve,
};
use crate::cleanup::log::{Log, quote_argv};
use crate::cleanup::throttle::{Gate, Throttle};
use crate::cleanup::{ITEM_TOOL, now_secs};

pub const DANGLING: &str = "docker_dangling";
pub const BUILD_CACHE: &str = "docker_build_cache";
pub const STOPPED: &str = "docker_stopped";
pub const TAGGED: &str = "docker_tagged";

/// The ids this module owns, in the registry's order.
pub const IDS: [&str; 4] = [DANGLING, BUILD_CACHE, STOPPED, TAGGED];

/// The key of a category-wide row.
pub const WHOLE: &str = "all";

/// Arguments no docker command of vr-ide ever carries (SEC-C1, SEC-C2).
pub const FORBIDDEN_ARGS: [&str; 10] = [
    "volume",
    "volumes",
    "--volumes",
    "-v",
    "system",
    "-a",
    "--all",
    "-f",
    "sudo",
    "--privileged",
];

const JSON: &str = "{{json .}}";

/// The docker categories.
pub struct Docker;

/// `until=<days × 24>h`.
fn until(days: u32) -> String {
    format!("until={}h", u64::from(days) * 24)
}

/// A docker id as `docker` prints it (12 to 64 lowercase hex digits).
pub fn id_ok(s: &str) -> bool {
    (12..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The exact command that removes item `key` of category `id`; None for anything else.
pub fn action_argv(prog: &Path, id: &str, key: &str, days: u32) -> Option<Vec<OsString>> {
    let args: Vec<String> = match id {
        DANGLING if key == WHOLE => vec![
            "image".into(),
            "prune".into(),
            "--force".into(),
            "--filter".into(),
            until(days),
        ],
        BUILD_CACHE if key == WHOLE => vec![
            "builder".into(),
            "prune".into(),
            "--force".into(),
            "--filter".into(),
            until(days),
        ],
        STOPPED if id_ok(key) => vec!["container".into(), "rm".into(), key.into()],
        TAGGED if id_ok(key) => vec!["image".into(), "rm".into(), key.into()],
        _ => return None,
    };
    let mut v = vec![prog.as_os_str().to_owned()];
    v.extend(args.into_iter().map(OsString::from));
    Some(v)
}

/// The last check before a docker command runs: none of [`FORBIDDEN_ARGS`], every argument
/// plain text.
pub fn argv_safe(argv: &[OsString]) -> Result<(), String> {
    for a in argv.iter().skip(1) {
        let Some(s) = a.to_str() else {
            return Err("an argument is not text".into());
        };
        if FORBIDDEN_ARGS.contains(&s) {
            return Err(format!("refused argument {s}"));
        }
    }
    Ok(())
}

/// Whether the endpoint `host` is a local socket this user may open; the error says why
/// docker is unavailable.
pub fn socket_ok(host: &str) -> Result<(), String> {
    let Some(path) = host.strip_prefix("unix://").filter(|p| p.starts_with('/')) else {
        return Err("the docker endpoint is not a local socket".into());
    };
    use rustix::fs::Access;
    match rustix::fs::access(path, Access::READ_OK | Access::WRITE_OK) {
        Ok(()) => {}
        Err(rustix::io::Errno::ACCESS | rustix::io::Errno::PERM) => {
            return Err(
                "docker needs root here: the user is not in the docker group (sudo is never used)"
                    .into(),
            );
        }
        Err(rustix::io::Errno::NOENT) => return Err("the docker daemon is not running".into()),
        Err(e) => return Err(format!("the docker socket: {e}")),
    }
    match std::fs::metadata(path) {
        Ok(m) if m.file_type().is_socket() => Ok(()),
        Ok(_) => Err("the docker endpoint is not a socket".into()),
        Err(e) => Err(format!("the docker socket: {e}")),
    }
}

/// A size as docker prints it (`0B`, `12.3kB`, `1.5GB`, also binary `MiB` units) in bytes.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f64 = num.parse().ok().filter(|n: &f64| n.is_finite())?;
    let mult: f64 = match unit.trim() {
        "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "PB" => 1e15,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((n * mult).round() as u64)
}

/// `CreatedAt` as docker prints it (`2024-05-01 10:20:30 +0200 CEST`) in seconds since the
/// epoch.
pub fn parse_created(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let (date, time, zone) = (parts.next()?, parts.next()?, parts.next()?);
    let nums = |t: &str, sep: char, n: usize| -> Option<Vec<i64>> {
        let v: Vec<i64> = t
            .split(sep)
            .map(|p| {
                p.bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| p.parse().ok())
                    .flatten()
            })
            .collect::<Option<_>>()?;
        (v.len() == n).then_some(v)
    };
    let d = nums(date, '-', 3)?;
    let t = nums(time.split('.').next()?, ':', 3)?;
    if !(1..=12).contains(&d[1]) || !(1..=31).contains(&d[2]) || t[0] > 23 || t[1] > 59 {
        return None;
    }
    let (sign, hm) = match zone.as_bytes().first()? {
        b'+' => (1, &zone[1..]),
        b'-' => (-1, &zone[1..]),
        _ => return None,
    };
    if hm.len() != 4 || !hm.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let off = sign * (hm[..2].parse::<i64>().ok()? * 3600 + hm[2..].parse::<i64>().ok()? * 60);
    let days = crate::ai::usage::days_from_civil(d[0], d[1], d[2]);
    Some(days * 86_400 + t[0] * 3600 + t[1] * 60 + t[2] - off)
}

/// One JSON object per non-empty line (`--format '{{json .}}'`); anything else fails.
fn json_lines(out: &[u8]) -> Result<Vec<Map<String, Value>>, String> {
    let text = std::str::from_utf8(out).map_err(|_| "output is not UTF-8".to_string())?;
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| match serde_json::from_str::<Value>(l) {
            Ok(Value::Object(m)) => Ok(m),
            _ => Err("a line is not a JSON object".to_string()),
        })
        .collect()
}

fn field<'a>(m: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    m.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("no {key} field"))
}

/// The first size of a `Size` field (`0B (virtual 72.8MB)` → the container's own layer).
fn size_field(m: &Map<String, Value>) -> Result<u64, String> {
    let s = field(m, "Size")?;
    parse_size(s.split_whitespace().next().unwrap_or("")).ok_or_else(|| format!("bad size {s}"))
}

/// `Reclaimable:` of `docker builder du`; no output at all is an empty cache.
pub fn parse_builder_du(out: &[u8]) -> Result<u64, String> {
    let text = std::str::from_utf8(out).map_err(|_| "output is not UTF-8".to_string())?;
    if text.trim().is_empty() {
        return Ok(0);
    }
    let mut found = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Reclaimable:"))
        .map(|v| parse_size(v).ok_or_else(|| format!("bad size {}", v.trim())));
    match (found.next(), found.next()) {
        (Some(v), None) => v,
        _ => Err("no single Reclaimable line".into()),
    }
}

fn os(prog: &Path, args: &[&str]) -> Vec<OsString> {
    let mut v = vec![prog.as_os_str().to_owned()];
    v.extend(args.iter().map(OsString::from));
    v
}

fn failed(id: &str) -> impl Fn(String) -> ProbeErr + '_ {
    move |e| ProbeErr::Failed(format!("{id}: {e}"))
}

/// The docker program when docker can be used; else the row every docker category gets.
fn ready(cx: &Cx, deadline: Instant) -> Result<std::path::PathBuf, Row> {
    let prog = resolve(cx.env, "docker").map_err(Row::Unavailable)?;
    let host = match cx.env.get("DOCKER_HOST") {
        Some(h) => h.to_string_lossy().into_owned(),
        None => {
            let out = probe(
                cx,
                &os(
                    &prog,
                    &[
                        "context",
                        "inspect",
                        "--format",
                        "{{.Endpoints.docker.Host}}",
                    ],
                ),
                deadline,
            )
            .map_err(ProbeErr::row)?;
            let text = String::from_utf8_lossy(&out);
            let mut lines = text.lines().filter(|l| !l.trim().is_empty());
            match (lines.next(), lines.next()) {
                (Some(l), None) => l.trim().to_string(),
                _ => {
                    return Err(Row::Unavailable(
                        "docker context inspect: no single host".into(),
                    ));
                }
            }
        }
    };
    socket_ok(&host).map_err(Row::Unavailable)?;
    Ok(prog)
}

/// What the scan of one category needs.
struct Scan<'a> {
    cx: &'a Cx<'a>,
    prog: &'a Path,
    deadline: Instant,
    settings: &'a CleanupSettings,
    now: i64,
}

impl Scan<'_> {
    fn probe(&self, args: &[&str]) -> Result<Vec<u8>, ProbeErr> {
        probe(self.cx, &os(self.prog, args), self.deadline)
    }

    fn item(&self, id: &'static str, key: &str, label: String, count: usize, bytes: u64) -> Item {
        let argv = action_argv(self.prog, id, key, self.settings.docker_age_days);
        let blocked = argv
            .is_none()
            .then(|| "unexpected docker id: not removable".to_string());
        Item {
            category: id,
            key: key.into(),
            label,
            count,
            bytes,
            up_to: matches!(id, DANGLING | BUILD_CACHE | TAGGED),
            selected: blocked.is_none() && preselected(self.settings.mode(id)),
            argv: argv.unwrap_or_default(),
            blocked,
        }
    }

    /// Dangling images older than the age limit: one category row, size "up to" (layers may
    /// be shared).
    fn dangling(&self) -> Result<Vec<Item>, ProbeErr> {
        let out = self.probe(&["image", "ls", "--filter", "dangling=true", "--format", JSON])?;
        let f = failed(DANGLING);
        let age = i64::from(self.settings.docker_age_days) * 86_400;
        let (mut n, mut bytes) = (0usize, 0u64);
        for m in json_lines(&out).map_err(&f)? {
            let c = field(&m, "CreatedAt").map_err(&f)?;
            let created = parse_created(c).ok_or_else(|| f(format!("bad CreatedAt {c}")))?;
            let size = size_field(&m).map_err(&f)?;
            if self.now - created >= age {
                n += 1;
                bytes = bytes.saturating_add(size);
            }
        }
        Ok(if n == 0 {
            Vec::new()
        } else {
            vec![self.item(DANGLING, WHOLE, String::new(), n, bytes)]
        })
    }

    /// Build cache older than the age limit: one category row, "up to".
    fn build_cache(&self) -> Result<Vec<Item>, ProbeErr> {
        let filter = until(self.settings.docker_age_days);
        let out = self.probe(&["builder", "du", "--filter", &filter])?;
        let bytes = parse_builder_du(&out).map_err(failed(BUILD_CACHE))?;
        Ok(if bytes == 0 {
            Vec::new()
        } else {
            vec![self.item(BUILD_CACHE, WHOLE, String::new(), 1, bytes)]
        })
    }

    /// Exited and created containers, one row each with its own layer's size.
    fn stopped(&self) -> Result<Vec<Item>, ProbeErr> {
        let out = self.probe(&[
            "ps",
            "-a",
            "--filter",
            "status=exited",
            "--filter",
            "status=created",
            "--size",
            "--format",
            JSON,
        ])?;
        let f = failed(STOPPED);
        let mut items = Vec::new();
        for m in json_lines(&out).map_err(&f)? {
            let id = field(&m, "ID").map_err(&f)?;
            let label = format!(
                "{} ({}) {}",
                field(&m, "Names").unwrap_or(""),
                field(&m, "Image").unwrap_or(""),
                field(&m, "Status").unwrap_or("")
            );
            let bytes = size_field(&m).map_err(&f)?;
            items.push(self.item(STOPPED, id, display(&label), 1, bytes));
        }
        Ok(items)
    }

    /// Tagged images no container (running or not) uses, one row per image id.
    fn tagged(&self) -> Result<Vec<Item>, ProbeErr> {
        let f = failed(TAGGED);
        let images = self.probe(&[
            "image",
            "ls",
            "--filter",
            "dangling=false",
            "--format",
            JSON,
        ])?;
        let containers = self.probe(&["ps", "-a", "--format", JSON])?;
        let used: Vec<String> = json_lines(&containers)
            .map_err(&f)?
            .iter()
            .map(|m| field(m, "Image").map(str::to_string))
            .collect::<Result<_, _>>()
            .map_err(&f)?;
        // id → (tags, size, used)
        let mut by_id: BTreeMap<String, (Vec<String>, u64, bool)> = BTreeMap::new();
        for m in json_lines(&images).map_err(&f)? {
            let id = field(&m, "ID").map_err(&f)?;
            let id = id.strip_prefix("sha256:").unwrap_or(id).to_string();
            let repo = field(&m, "Repository").map_err(&f)?;
            let tag = field(&m, "Tag").map_err(&f)?;
            let size = size_field(&m).map_err(&f)?;
            let name = format!("{repo}:{tag}");
            let in_use = used.iter().any(|u| {
                *u == name
                    || (tag == "latest" && u == repo)
                    || (!id.is_empty() && u.strip_prefix("sha256:").unwrap_or(u).starts_with(&id))
            });
            let e = by_id.entry(id).or_insert((Vec::new(), size, false));
            e.0.push(name);
            e.2 |= in_use;
        }
        Ok(by_id
            .into_iter()
            .filter(|(_, (_, _, in_use))| !in_use)
            .map(|(id, (tags, size, _))| self.item(TAGGED, &id, display(&tags.join(", ")), 1, size))
            .collect())
    }
}

impl Category for Docker {
    fn ids(&self) -> &'static [&'static str] {
        &IDS
    }

    fn scan(&self, cx: &Cx, th: &mut Throttle, log: &mut Log) -> Vec<Listing> {
        let settings = &cx.ctx.settings;
        let wanted: Vec<&'static str> = IDS
            .into_iter()
            .filter(|id| listed(settings.mode(id)))
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        let all = |row: Row| -> Vec<Listing> {
            wanted
                .iter()
                .map(|id| Listing {
                    id,
                    row: row.clone(),
                })
                .collect()
        };
        let deadline = th.deadline();
        if th.before_item() == Gate::Stop {
            return all(Row::NotMeasured);
        }
        let prog = match ready(cx, deadline) {
            Ok(p) => p,
            Err(row) => {
                let out = all(row);
                log_listings(log, &out);
                return out;
            }
        };
        let scan = Scan {
            cx,
            prog: &prog,
            deadline,
            settings,
            now: now_secs(),
        };
        let mut out = Vec::new();
        for id in wanted {
            let row = if th.before_item() == Gate::Stop {
                Row::NotMeasured
            } else {
                let found = match id {
                    DANGLING => scan.dangling(),
                    BUILD_CACHE => scan.build_cache(),
                    STOPPED => scan.stopped(),
                    _ => scan.tagged(),
                };
                found.map_or_else(ProbeErr::row, Row::Items)
            };
            out.push(Listing { id, row });
        }
        log_listings(log, &out);
        out
    }

    fn clean(&self, cx: &Cx, item: &Item, th: &mut Throttle, log: &mut Log) -> Outcome {
        let refuse = |log: &mut Log, why: String| {
            log.line(now_secs(), &format!("{}: refused: {why}", item.category));
            Outcome::Refused(why)
        };
        if !IDS.contains(&item.category) {
            return refuse(log, "not a docker category".into());
        }
        if !listed(cx.ctx.settings.mode(item.category)) {
            return refuse(log, "the category is turned off".into());
        }
        if let Some(why) = &item.blocked {
            return refuse(log, why.clone());
        }
        if th.before_item() == Gate::Stop {
            return if cx.ctx.stop.load(std::sync::atomic::Ordering::Relaxed) {
                Outcome::Stopped
            } else {
                Outcome::NoTime
            };
        }
        let deadline = th.deadline();
        let prog = match ready(cx, deadline) {
            Ok(p) => p,
            Err(Row::Unavailable(why)) => return refuse(log, why),
            Err(_) => return Outcome::NoTime,
        };
        // The command is built again from the item's key, never taken from the item.
        let Some(argv) = action_argv(
            &prog,
            item.category,
            &item.key,
            cx.ctx.settings.docker_age_days,
        ) else {
            return refuse(log, "unexpected docker id".into());
        };
        if argv != item.argv {
            return refuse(log, "the command changed since the scan".into());
        }
        if let Err(why) = argv_safe(&argv) {
            return refuse(log, why);
        }
        log.line(
            now_secs(),
            &format!(
                "{}: plan: {} ({} bytes{}): {}",
                item.category,
                if item.label.is_empty() {
                    &item.key
                } else {
                    &item.label
                },
                item.bytes,
                if item.up_to { ", up to" } else { "" },
                quote_argv(&argv)
            ),
        );
        let end = act(cx, &argv, ITEM_TOOL, deadline);
        log.line(now_secs(), &format!("{}: result: {end:?}", item.category));
        end
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use vr_config::CleanupMode;

    use super::*;
    use crate::cleanup::cat::ToolEnv;
    use crate::cleanup::probe::{Psi, RealClock};
    use crate::cleanup::tests::FakeProbes;
    use crate::cleanup::{Ctx, SCAN_BOX, fsx};
    use crate::orch::watchdog::Watchdog;

    /// The fake docker: records argv, cwd, env, stdin and nice, then answers from
    /// `<rec>/<name>.{out,code,sleep}` by the command it was given.
    const FAKE: &str = r#"#!/bin/sh
R='@REC@'
printf '%s\n' "$*" >> "$R/argv.log"
pwd >> "$R/cwd.log"
env > "$R/env.last"
readlink /proc/$$/fd/0 >> "$R/stdin.log"
awk '{print $19}' /proc/$$/stat >> "$R/nice.log"
case "$*" in
  "context inspect --format {{.Endpoints.docker.Host}}") r=context ;;
  "image ls --filter dangling=true --format {{json .}}") r=dangling ;;
  "builder du --filter until=168h") r=builder_du ;;
  "ps -a --filter status=exited --filter status=created --size --format {{json .}}") r=stopped ;;
  "image ls --filter dangling=false --format {{json .}}") r=tagged ;;
  "ps -a --format {{json .}}") r=all ;;
  *) r=action ;;
esac
if [ -f "$R/$r.sleep" ]; then sleep "$(cat "$R/$r.sleep")"; fi
if [ -f "$R/$r.out" ]; then cat "$R/$r.out"; fi
if [ -f "$R/$r.code" ]; then exit "$(cat "$R/$r.code")"; fi
exit 0
"#;

    /// A fake `sudo` that only records that it ran.
    const FAKE_SUDO: &str = "#!/bin/sh\necho \"$*\" >> '@REC@/sudo.log'\nexit 0\n";

    const UTILS: [&str; 6] = ["env", "readlink", "awk", "cat", "sleep", "printf"];

    struct Rig {
        tmp: tempfile::TempDir,
        bin: PathBuf,
        rec: PathBuf,
        sock: PathBuf,
        _listener: UnixListener,
        ctx: Ctx,
        env: ToolEnv,
        probes: Arc<FakeProbes>,
    }

    fn write_exec(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn system_util(name: &str) -> PathBuf {
        ["/usr/bin", "/bin"]
            .iter()
            .map(|d| Path::new(d).join(name))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("{name} for the fake docker"))
    }

    impl Rig {
        fn new() -> Rig {
            let tmp = tempfile::tempdir().unwrap();
            let (bin, rec, utils, run) = (
                tmp.path().join("bin"),
                tmp.path().join("rec"),
                tmp.path().join("utils"),
                tmp.path().join("run"),
            );
            for d in [&bin, &rec, &utils, &run] {
                std::fs::create_dir_all(d).unwrap();
            }
            // Only these utilities are on the PATH next to the fake: the real docker can
            // never be found.
            for u in UTILS {
                symlink(system_util(u), utils.join(u)).unwrap();
            }
            let rec_s = rec.to_str().unwrap();
            write_exec(&bin.join("docker"), &FAKE.replace("@REC@", rec_s));
            let sock = run.join("docker.sock");
            let listener = UnixListener::bind(&sock).unwrap();
            std::fs::write(
                rec.join("context.out"),
                format!("unix://{}\n", sock.display()),
            )
            .unwrap();
            let dir = tmp.path().join("state").join(crate::cleanup::DIR);
            fsx::ensure_state_dir(&dir).unwrap();
            let probes = Arc::new(FakeProbes::default());
            let ctx = Ctx {
                dir,
                clock: Arc::new(RealClock),
                probes: probes.clone(),
                input: Arc::new(AtomicU64::new(0)),
                stop: Arc::new(AtomicBool::new(false)),
                last_input: None,
                settings: CleanupSettings::default(),
                floor: 20 << 30,
                roots: Vec::new(),
                dog: Watchdog::new(),
                recheck: false,
            };
            let path = format!("{}:{}", bin.display(), utils.display());
            let env = ToolEnv::from_vars([
                ("PATH", path.as_str()),
                ("HOME", tmp.path().to_str().unwrap()),
                ("GIT_DIR", "/elsewhere/.git"),
                ("CARGO_TARGET_DIR", "/elsewhere/target"),
                ("RUSTC_WRAPPER", "sccache"),
            ]);
            let rig = Rig {
                bin,
                rec,
                sock,
                _listener: listener,
                ctx,
                env,
                probes,
                tmp,
            };
            assert_eq!(
                resolve(&rig.env, "docker"),
                Ok(rig.bin.join("docker")),
                "only the fake docker is ever found"
            );
            rig
        }

        fn fixtures(&self) {
            let day_ago = now_secs() - 86_400;
            let (y, m, d) = crate::ai::usage::civil_from_days(day_ago.div_euclid(86_400));
            let t = day_ago.rem_euclid(86_400);
            let recent = format!(
                "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} +0000 UTC",
                t / 3600,
                t % 3600 / 60,
                t % 60
            );
            self.respond(
                "dangling",
                &format!(
                    "{}\n{}\n{}\n",
                    r#"{"ID":"aaaaaaaaaaaa","CreatedAt":"2020-01-02 03:04:05 +0000 UTC","Size":"1.5GB","Repository":"<none>","Tag":"<none>"}"#,
                    r#"{"ID":"bbbbbbbbbbbb","CreatedAt":"2021-06-01 00:00:00 +0200 CEST","Size":"500MB","Repository":"<none>","Tag":"<none>"}"#,
                    format_args!(
                        r#"{{"ID":"cccccccccccc","CreatedAt":"{recent}","Size":"9GB","Repository":"<none>","Tag":"<none>"}}"#
                    )
                ),
            );
            self.respond(
                "builder_du",
                "ID\tRECLAIMABLE\tSIZE\tLAST ACCESSED\nxyz\ttrue\t1.2GB\t2 weeks ago\n\
                 Shared:\t\t0B\nPrivate:\t1.2GB\nReclaimable:\t1.2GB\nTotal:\t\t1.2GB\n",
            );
            self.respond(
                "stopped",
                concat!(
                    r#"{"ID":"0123456789ab","Names":"db-old","Image":"postgres:15","Status":"Exited (0) 3 weeks ago","Size":"12.5MB (virtual 400MB)"}"#,
                    "\n",
                    r#"{"ID":"NOT-AN-ID","Names":"weird\u001b[2J","Image":"x","Status":"Created","Size":"0B (virtual 1MB)"}"#,
                    "\n"
                ),
            );
            self.respond(
                "tagged",
                concat!(
                    r#"{"ID":"111111111111","Repository":"myapp","Tag":"v1","Size":"300MB"}"#,
                    "\n",
                    r#"{"ID":"111111111111","Repository":"myapp","Tag":"v1-copy","Size":"300MB"}"#,
                    "\n",
                    r#"{"ID":"222222222222","Repository":"postgres","Tag":"15","Size":"400MB"}"#,
                    "\n",
                    r#"{"ID":"333333333333","Repository":"redis","Tag":"latest","Size":"100MB"}"#,
                    "\n",
                    r#"{"ID":"444444444444","Repository":"by-id","Tag":"x","Size":"1GB"}"#,
                    "\n"
                ),
            );
            self.respond(
                "all",
                concat!(
                    r#"{"ID":"0123456789ab","Image":"postgres:15"}"#,
                    "\n",
                    r#"{"ID":"0123456789ac","Image":"redis"}"#,
                    "\n",
                    r#"{"ID":"0123456789ad","Image":"sha256:444444444444aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
                    "\n"
                ),
            );
        }

        fn respond(&self, name: &str, text: &str) {
            std::fs::write(self.rec.join(format!("{name}.out")), text).unwrap();
        }

        fn set(&self, name: &str, what: &str, value: &str) {
            std::fs::write(self.rec.join(format!("{name}.{what}")), value).unwrap();
        }

        fn lines(&self, file: &str) -> Vec<String> {
            std::fs::read_to_string(self.rec.join(file))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }

        fn cx(&self) -> Cx<'_> {
            Cx {
                ctx: &self.ctx,
                env: &self.env,
            }
        }

        fn throttle(&self, deadline: Instant) -> Throttle {
            Throttle::with_baseline(
                Arc::new(RealClock),
                self.probes.clone(),
                Arc::clone(&self.ctx.input),
                Arc::clone(&self.ctx.stop),
                deadline,
                Psi {
                    io: Some(1.0),
                    cpu: Some(5.0),
                },
            )
        }

        fn log(&self) -> Log {
            Log::open(&self.ctx.dir, now_secs(), 0).unwrap()
        }

        fn scan_until(&self, deadline: Instant) -> Vec<Listing> {
            let mut th = self.throttle(deadline);
            Docker.scan(&self.cx(), &mut th, &mut self.log())
        }

        fn scan(&self) -> Vec<Listing> {
            self.scan_until(Instant::now() + SCAN_BOX)
        }

        fn clean(&self, item: &Item) -> Outcome {
            let mut th = self.throttle(Instant::now() + Duration::from_secs(120));
            Docker.clean(&self.cx(), item, &mut th, &mut self.log())
        }

        fn log_text(&self) -> String {
            let mut s = String::new();
            for e in std::fs::read_dir(&self.ctx.dir).unwrap().flatten() {
                if e.file_name().to_string_lossy().starts_with("log-") {
                    s += &std::fs::read_to_string(e.path()).unwrap();
                }
            }
            s
        }
    }

    fn row<'a>(l: &'a [Listing], id: &str) -> &'a Row {
        &l.iter()
            .find(|x| x.id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .row
    }

    fn items<'a>(l: &'a [Listing], id: &str) -> &'a [Item] {
        match row(l, id) {
            Row::Items(v) => v,
            other => panic!("{id}: {other:?}"),
        }
    }

    fn unavailable(l: &[Listing], id: &str) -> String {
        match row(l, id) {
            Row::Unavailable(why) => why.clone(),
            other => panic!("{id}: {other:?}"),
        }
    }

    /// Commands that are not the read-only probes of a scan.
    fn actions(rig: &Rig) -> Vec<String> {
        rig.lines("argv.log")
            .into_iter()
            .filter(|l| {
                !(l.starts_with("context inspect")
                    || l.starts_with("image ls")
                    || l.starts_with("builder du")
                    || l.starts_with("ps -a"))
            })
            .collect()
    }

    // ---- listing and preselection (AC-C3, D128, D129) -------------------------------------

    #[test]
    fn lists_every_category_with_sizes_and_preselects_only_regenerable_ones() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        assert_eq!(l.iter().map(|x| x.id).collect::<Vec<_>>(), IDS);

        let dangling = items(&l, DANGLING);
        assert_eq!(dangling.len(), 1, "one category row");
        let d = &dangling[0];
        assert_eq!((d.count, d.bytes, d.up_to), (2, 2_000_000_000, true));
        assert!(d.selected, "dangling images are preselected");

        let cache = items(&l, BUILD_CACHE);
        assert_eq!(cache.len(), 1);
        assert_eq!((cache[0].bytes, cache[0].up_to), (1_200_000_000, true));
        assert!(cache[0].selected, "build cache is preselected");

        let stopped = items(&l, STOPPED);
        assert_eq!(stopped.len(), 2);
        assert_eq!(stopped[0].key, "0123456789ab");
        assert_eq!(stopped[0].bytes, 12_500_000);
        assert!(stopped[0].label.contains("db-old"));
        assert!(!stopped[0].selected, "a container may hold data: unchecked");
        assert!(stopped[0].blocked.is_none());
        assert!(stopped[1].blocked.is_some(), "an id docker never prints");
        assert!(stopped[1].argv.is_empty() && !stopped[1].selected);
        assert!(!stopped[1].label.contains('\u{1b}'), "{}", stopped[1].label);

        let tagged = items(&l, TAGGED);
        assert_eq!(tagged.len(), 1, "images a container uses are not offered");
        assert_eq!(tagged[0].key, "111111111111");
        assert_eq!(tagged[0].label, "myapp:v1, myapp:v1-copy");
        assert_eq!(tagged[0].bytes, 300_000_000);
        assert!(
            !tagged[0].selected,
            "a tagged image may be wanted: unchecked"
        );

        // Every probe ran at low priority, from the state folder, with nothing on stdin.
        assert!(rig.lines("nice.log").iter().all(|n| n == "19"));
        assert!(rig.lines("stdin.log").iter().all(|s| s == "/dev/null"));
        let dir = rig.ctx.dir.to_str().unwrap().to_string();
        assert!(rig.lines("cwd.log").iter().all(|c| *c == dir));
        assert!(actions(&rig).is_empty(), "a scan removes nothing");
        let log = rig.log_text();
        assert!(
            log.contains("docker_dangling: scan: 1 item(s), 2000000000 bytes"),
            "{log}"
        );
    }

    #[test]
    fn modes_decide_what_is_listed_and_what_starts_checked() {
        let mut rig = Rig::new();
        rig.fixtures();
        rig.ctx.settings.docker_dangling = CleanupMode::Ask;
        rig.ctx.settings.docker_build_cache = CleanupMode::Off;
        rig.ctx.settings.docker_tagged = CleanupMode::Off;
        let l = rig.scan();
        assert_eq!(
            l.iter().map(|x| x.id).collect::<Vec<_>>(),
            [DANGLING, STOPPED],
            "off is never listed"
        );
        assert!(!items(&l, DANGLING)[0].selected, "ask starts unchecked");
        let argv = rig.lines("argv.log");
        assert!(
            !argv
                .iter()
                .any(|a| a.starts_with("builder") || a.contains("dangling=false")),
            "an off category is not even probed: {argv:?}"
        );
        rig.ctx.settings.docker_dangling = CleanupMode::Off;
        rig.ctx.settings.docker_stopped = CleanupMode::Off;
        let before = rig.lines("argv.log").len();
        assert!(rig.scan().is_empty());
        assert_eq!(rig.lines("argv.log").len(), before, "nothing runs at all");
    }

    // ---- confirmed removal (AC-C1') ------------------------------------------------------

    #[test]
    fn confirmed_items_run_only_dockers_own_commands_and_never_touch_volumes() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        let mut ran = 0;
        for lst in &l {
            for it in items(&l, lst.id) {
                if it.blocked.is_none() {
                    assert_eq!(rig.clean(it), Outcome::Done, "{it:?}");
                    ran += 1;
                }
            }
        }
        assert_eq!(ran, 4);
        assert_eq!(
            actions(&rig),
            [
                "image prune --force --filter until=168h",
                "builder prune --force --filter until=168h",
                "container rm 0123456789ab",
                "image rm 111111111111",
            ]
        );
        for a in actions(&rig) {
            for w in a.split_whitespace() {
                assert!(!FORBIDDEN_ARGS.contains(&w), "{a}");
            }
        }
        // Not even a read-only probe names volumes or the whole system.
        for a in rig.lines("argv.log") {
            for w in a.split_whitespace() {
                assert!(!w.contains("volume") && w != "system", "{a}");
            }
        }
        assert!(rig.lines("nice.log").iter().all(|n| n == "19"));
        assert!(rig.lines("stdin.log").iter().all(|s| s == "/dev/null"));
        let env = std::fs::read_to_string(rig.rec.join("env.last")).unwrap();
        for gone in ["GIT_DIR=", "CARGO_TARGET_DIR=", "RUSTC_WRAPPER="] {
            assert!(!env.lines().any(|l| l.starts_with(gone)), "{env}");
        }
        for set in ["NO_COLOR=1", "DOCKER_CLI_HINTS=false", "TERM=dumb"] {
            assert!(env.lines().any(|l| l == set), "{set} in {env}");
        }
        assert!(
            !env.lines().any(|l| l.starts_with("npm_config_offline")),
            "probe-only values stay out of actions"
        );
        let log = rig.log_text();
        assert!(
            log.contains("docker_dangling: plan: all (2000000000 bytes, up to): ")
                && log.contains("image prune --force --filter until=168h"),
            "{log}"
        );
        assert!(log.contains("docker_dangling: result: Done"), "{log}");
    }

    #[test]
    fn the_age_filter_follows_the_setting() {
        let mut rig = Rig::new();
        rig.fixtures();
        rig.ctx.settings.docker_age_days = 30;
        let prog = rig.bin.join("docker");
        let argv = action_argv(&prog, BUILD_CACHE, WHOLE, 30).unwrap();
        assert_eq!(argv.last().unwrap(), "until=720h");
        let it = Item {
            category: BUILD_CACHE,
            key: WHOLE.into(),
            label: String::new(),
            count: 1,
            bytes: 1,
            up_to: true,
            argv,
            selected: true,
            blocked: None,
        };
        assert_eq!(rig.clean(&it), Outcome::Done);
        assert_eq!(actions(&rig), ["builder prune --force --filter until=720h"]);
    }

    #[test]
    fn argv_safe_refuses_volumes_system_all_and_force() {
        let p = Path::new("/usr/bin/docker");
        for bad in [
            &["volume", "prune", "--force"][..],
            &["system", "prune", "--volumes", "--force"],
            &["container", "rm", "-v", "0123456789ab"],
            &["container", "rm", "-f", "0123456789ab"],
            &["image", "prune", "-a", "--force"],
            &["image", "prune", "--all", "--force"],
        ] {
            assert!(argv_safe(&os(p, bad)).is_err(), "{bad:?}");
        }
        for id in IDS {
            let key = if matches!(id, DANGLING | BUILD_CACHE) {
                WHOLE
            } else {
                "0123456789ab"
            };
            assert_eq!(argv_safe(&action_argv(p, id, key, 7).unwrap()), Ok(()));
        }
        assert_eq!(action_argv(p, STOPPED, "-v", 7), None);
        assert_eq!(action_argv(p, TAGGED, "0123456789AB", 7), None);
        assert_eq!(action_argv(p, DANGLING, "0123456789ab", 7), None);
        assert_eq!(action_argv(p, "docker_volumes", WHOLE, 7), None);
    }

    #[test]
    fn a_tampered_or_blocked_item_is_refused_and_nothing_runs() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        let good = items(&l, DANGLING)[0].clone();
        let prog = rig.bin.join("docker");

        let mut volumes = good.clone();
        volumes.argv = os(&prog, &["volume", "prune", "--force"]);
        let mut other_key = items(&l, STOPPED)[0].clone();
        other_key.key = "fedcba987654".into();
        let blocked = items(&l, STOPPED)[1].clone();
        let mut foreign = good.clone();
        foreign.category = "cargo_targets";
        for it in [volumes, other_key, blocked, foreign] {
            assert!(matches!(rig.clean(&it), Outcome::Refused(_)), "{it:?}");
        }
        let mut off = Rig::new();
        off.fixtures();
        off.ctx.settings.docker_dangling = CleanupMode::Off;
        assert!(matches!(off.clean(&good), Outcome::Refused(_)));
        assert!(actions(&rig).is_empty(), "{:?}", actions(&rig));
        assert!(actions(&off).is_empty());
        assert!(rig.log_text().contains("refused"));
    }

    #[test]
    fn stop_before_a_confirmed_item_runs_nothing() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        rig.ctx.stop.store(true, Ordering::Relaxed);
        assert_eq!(rig.clean(&items(&l, DANGLING)[0]), Outcome::Stopped);
        assert!(actions(&rig).is_empty());
    }

    #[test]
    fn a_failed_command_is_reported_with_its_first_error_line() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        rig.set("action", "code", "1");
        let out = rig.clean(&items(&l, TAGGED)[0]);
        assert!(
            matches!(&out, Outcome::Failed(w) if w.starts_with("exit 1")),
            "{out:?}"
        );
    }

    // ---- availability: root-only socket, sudo, remote endpoints ----------------------------

    #[test]
    fn a_root_only_socket_hides_docker_and_sudo_is_never_run() {
        if fsx::euid() == 0 {
            return;
        }
        let rig = Rig::new();
        rig.fixtures();
        write_exec(
            &rig.bin.join("sudo"),
            &FAKE_SUDO.replace("@REC@", rig.rec.to_str().unwrap()),
        );
        std::fs::set_permissions(&rig.sock, std::fs::Permissions::from_mode(0o000)).unwrap();
        let l = rig.scan();
        for id in IDS {
            assert!(unavailable(&l, id).contains("docker group"), "{id}");
        }
        assert_eq!(
            rig.lines("argv.log"),
            ["context inspect --format {{.Endpoints.docker.Host}}"],
            "nothing past the endpoint check"
        );
        assert!(rig.lines("sudo.log").is_empty(), "sudo never runs");
        assert!(
            rig.log_text()
                .contains("docker_dangling: hidden: docker needs root")
        );
    }

    #[test]
    fn docker_reached_through_sudo_or_set_id_is_refused() {
        let rig = Rig::new();
        rig.fixtures();
        let rec = rig.rec.to_str().unwrap();
        // `docker` is a link to a sudo wrapper.
        std::fs::remove_file(rig.bin.join("docker")).unwrap();
        write_exec(&rig.bin.join("sudo"), &FAKE_SUDO.replace("@REC@", rec));
        symlink(rig.bin.join("sudo"), rig.bin.join("docker")).unwrap();
        let l = rig.scan();
        for id in IDS {
            assert!(unavailable(&l, id).contains("refused"), "{id}");
        }
        assert!(rig.lines("sudo.log").is_empty() && rig.lines("argv.log").is_empty());

        // A set-id docker.
        std::fs::remove_file(rig.bin.join("docker")).unwrap();
        write_exec(&rig.bin.join("docker"), &FAKE.replace("@REC@", rec));
        std::fs::set_permissions(
            rig.bin.join("docker"),
            std::fs::Permissions::from_mode(0o4755),
        )
        .unwrap();
        if std::fs::metadata(rig.bin.join("docker"))
            .unwrap()
            .permissions()
            .mode()
            & 0o4000
            != 0
        {
            let l = rig.scan();
            assert!(unavailable(&l, DANGLING).contains("set-id"));
            assert!(rig.lines("argv.log").is_empty());
        }
    }

    #[test]
    fn a_remote_endpoint_hides_docker() {
        let mut rig = Rig::new();
        rig.fixtures();
        rig.respond("context", "ssh://me@build-box\n");
        let l = rig.scan();
        assert!(unavailable(&l, DANGLING).contains("not a local socket"));
        assert_eq!(rig.lines("argv.log").len(), 1, "only the endpoint probe");

        let path = rig.env.get("PATH").unwrap().to_owned();
        rig.env = ToolEnv::from_vars([
            ("PATH", path.as_os_str()),
            ("DOCKER_HOST", std::ffi::OsStr::new("tcp://10.0.0.5:2375")),
        ]);
        let l = rig.scan();
        assert!(unavailable(&l, TAGGED).contains("not a local socket"));
        assert_eq!(rig.lines("argv.log").len(), 1, "DOCKER_HOST needs no probe");

        let sock = format!("unix://{}", rig.sock.display());
        rig.env = ToolEnv::from_vars([
            ("PATH", path.as_os_str()),
            ("DOCKER_HOST", std::ffi::OsStr::new(&sock)),
        ]);
        let l = rig.scan();
        assert_eq!(items(&l, DANGLING).len(), 1, "a local DOCKER_HOST is used");
        let env = std::fs::read_to_string(rig.rec.join("env.last")).unwrap();
        assert!(
            env.lines().any(|l| l == format!("DOCKER_HOST={sock}")),
            "{env}"
        );
    }

    #[test]
    fn no_docker_or_no_daemon_hides_every_docker_category() {
        let mut rig = Rig::new();
        let empty = rig.tmp.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        rig.env = ToolEnv::from_vars([("PATH", empty.to_str().unwrap())]);
        let l = rig.scan();
        for id in IDS {
            assert!(unavailable(&l, id).contains("not installed"), "{id}");
        }
        let rig = Rig::new();
        std::fs::remove_file(&rig.sock).unwrap();
        assert!(unavailable(&rig.scan(), STOPPED).contains("not running"));
    }

    // ---- probes: strict, capped, boxed ---------------------------------------------------

    #[test]
    fn a_failing_or_malformed_probe_hides_only_its_category() {
        let rig = Rig::new();
        rig.fixtures();
        rig.set("stopped", "code", "1");
        rig.respond("tagged", "not json\n");
        let l = rig.scan();
        assert!(unavailable(&l, STOPPED).contains("exited with 1"));
        assert!(unavailable(&l, TAGGED).contains("JSON"));
        assert_eq!(items(&l, DANGLING).len(), 1);
        assert_eq!(items(&l, BUILD_CACHE).len(), 1);
    }

    #[test]
    fn a_probe_printing_more_than_1_mib_hides_its_category() {
        let rig = Rig::new();
        rig.fixtures();
        rig.respond("dangling", &"\n".repeat(super::super::OUT_CAP + 10));
        let l = rig.scan();
        assert!(unavailable(&l, DANGLING).contains("more than"));
    }

    #[test]
    fn a_hung_probe_is_ended_at_the_scan_box_and_leaves_the_rest_not_measured() {
        let rig = Rig::new();
        rig.fixtures();
        rig.set("dangling", "sleep", "30");
        let begun = Instant::now();
        let l = rig.scan_until(begun + Duration::from_millis(4500));
        let took = begun.elapsed();
        assert!(took < Duration::from_millis(5000), "{took:?}");
        for id in IDS {
            assert_eq!(*row(&l, id), Row::NotMeasured, "{id}");
        }
        assert!(
            rig.ctx.dog.tracked().is_empty(),
            "the probe was ended and reaped"
        );
    }

    // ---- parsing ------------------------------------------------------------------------

    #[test]
    fn sizes_dates_ids_and_builder_totals_parse_strictly() {
        for (s, b) in [
            ("0B", 0),
            ("512B", 512),
            ("12.3kB", 12_300),
            ("72.8MB", 72_800_000),
            ("1.5GB", 1_500_000_000),
            ("2TB", 2_000_000_000_000),
            ("1MiB", 1 << 20),
        ] {
            assert_eq!(parse_size(s), Some(b), "{s}");
        }
        for bad in ["", "GB", "1.5 XB", "-1GB", "1e3GB", "NaNGB"] {
            assert_eq!(parse_size(bad), None, "{bad}");
        }
        assert_eq!(parse_created("1970-01-02 00:00:00 +0000 UTC"), Some(86_400));
        assert_eq!(
            parse_created("1970-01-02 02:00:00 +0200 CEST"),
            Some(86_400)
        );
        assert_eq!(parse_created("1970-01-01 23:00:00 -0100 X"), Some(86_400));
        for bad in [
            "yesterday",
            "2024-13-01 00:00:00 +0000 UTC",
            "2024-01-01 00:00:00 UTC",
        ] {
            assert_eq!(parse_created(bad), None, "{bad}");
        }
        assert!(id_ok("0123456789ab") && id_ok(&"a".repeat(64)));
        assert!(!id_ok("0123456789a") && !id_ok(&"a".repeat(65)) && !id_ok("-v0123456789a"));
        assert_eq!(parse_builder_du(b""), Ok(0));
        assert_eq!(parse_builder_du(b"Reclaimable:\t0B\nTotal:\t0B\n"), Ok(0));
        assert!(parse_builder_du(b"something else\n").is_err());
        assert!(parse_builder_du(b"Reclaimable: 1GB\nReclaimable: 2GB\n").is_err());
    }
}
