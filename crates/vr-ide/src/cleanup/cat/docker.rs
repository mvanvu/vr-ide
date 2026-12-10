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
//! used. Every docker child after that check is pinned to what was checked: `DOCKER_HOST` is
//! the checked host and `BUILDX_BUILDER` the checked context's own builder (`default` under
//! `DOCKER_HOST`), so neither a context switch nor `docker buildx use` can move a command
//! elsewhere. The build cache is offered only when `buildx inspect` shows that builder running
//! on the checked daemon: a remote builder, or one that would have to be started (and might
//! download buildkit), hides it.
//!
//! Dangling images and build cache are regenerable and preselected; stopped containers
//! and tagged images may hold data and start unchecked (D128): nothing is removed before the
//! user's confirm (D129).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use vr_config::CleanupSettings;

use super::{
    Category, Cx, Item, Listing, Moment, Outcome, ProbeErr, Reading, Row, ToolEnv, act, display,
    listed, log_listings, preselected, probe_for, resolve,
};
use crate::cleanup::log::{Log, quote_argv};
use crate::cleanup::throttle::{Gate, Throttle};
use crate::cleanup::{ITEM_PROBE, ITEM_TOOL, now_secs};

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

/// The `docker context inspect` format: the context's name and its docker endpoint.
pub const CONTEXT_FORMAT: &str = "{{.Name}} {{.Endpoints.docker.Host}}";

/// The buildx builder of the endpoint `DOCKER_HOST` names.
pub const DEFAULT_BUILDER: &str = "default";

/// The docker categories.
pub struct Docker {
    /// The wall limit of one read-only probe.
    pub probe_limit: Duration,
}

/// The docker categories of the view.
pub const DOCKER: Docker = Docker {
    probe_limit: ITEM_PROBE,
};

/// Why a multi-repository image is never offered.
pub const MULTI_REPO: &str =
    "tagged in more than one repository: docker removes it only by force, which is never used";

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
    // No disk holds more than an exbibyte: a larger size is not a size docker measured.
    let bytes = (n * mult).round();
    (bytes <= SIZE_MAX as f64).then_some(bytes as u64)
}

/// The largest size [`parse_size`] accepts (1 EiB).
pub const SIZE_MAX: u64 = 1 << 60;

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
    // A bounded year keeps the arithmetic below far from overflow; 60 allows a leap second.
    if !(1970..=9999).contains(&d[0])
        || !(1..=12).contains(&d[1])
        || !(1..=31).contains(&d[2])
        || t[0] > 23
        || t[1] > 59
        || t[2] > 60
    {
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
    parse_size(s.split_whitespace().next().unwrap_or(""))
        .ok_or_else(|| format!("bad size {}", display(s)))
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
        .map(|v| parse_size(v).ok_or_else(|| format!("bad size {}", display(v))));
    match (found.next(), found.next()) {
        (Some(v), None) => v,
        _ => Err("no single Reclaimable line".into()),
    }
}

/// The `Type` of `docker system df` whose size a category's removal shrinks.
pub fn df_type(id: &str) -> Option<&'static str> {
    match id {
        DANGLING | TAGGED => Some("Images"),
        BUILD_CACHE => Some("Build Cache"),
        STOPPED => Some("Containers"),
        _ => None,
    }
}

/// The `Size` of the one `docker system df --format '{{json .}}'` line of type `kind`. Docker
/// counts a layer shared by several images once, so the difference of two readings is what a
/// removal really freed.
pub fn parse_system_df(out: &[u8], kind: &str) -> Result<u64, String> {
    let mut found = None;
    for m in json_lines(out)? {
        if field(&m, "Type")? == kind {
            if found.is_some() {
                return Err(format!("system df: {kind} twice"));
            }
            found = Some(size_field(&m)?);
        }
    }
    found.ok_or_else(|| format!("system df: no {kind} line"))
}

fn os(prog: &Path, args: &[&str]) -> Vec<OsString> {
    let mut v = vec![prog.as_os_str().to_owned()];
    v.extend(args.iter().map(OsString::from));
    v
}

fn failed(id: &str) -> impl Fn(String) -> ProbeErr + '_ {
    move |e| ProbeErr::Failed(format!("{id}: {e}"))
}

/// A docker context name as docker accepts it (`[a-zA-Z0-9][a-zA-Z0-9_.+-]+`).
pub fn context_name_ok(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=128).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'+' | b'-'))
}

/// `docker context inspect --format CONTEXT_FORMAT`: one line, the context's name and its host.
pub fn parse_context(out: &[u8]) -> Result<(String, String), String> {
    let text = std::str::from_utf8(out).map_err(|_| "docker context inspect: not UTF-8")?;
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Err("docker context inspect: no single context".into());
    };
    let mut words = line.split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(name), Some(host), None) if context_name_ok(name) => {
            Ok((name.to_string(), host.to_string()))
        }
        _ => Err(format!(
            "docker context inspect: unexpected {}",
            display(line)
        )),
    }
}

/// Whether the builder `buildx inspect` describes is `builder`, keeps its cache on the checked
/// daemon (`builder`'s context or `host`) and runs already, so neither `builder du` nor
/// `builder prune` starts or reaches anything else; the error says why the build cache is hidden.
pub fn builder_local(out: &[u8], builder: &str, host: &str) -> Result<(), String> {
    let text = std::str::from_utf8(out).map_err(|_| "buildx inspect: not UTF-8".to_string())?;
    let (mut name, mut driver) = (None, None);
    // (endpoint, status) of each node.
    let mut nodes: Vec<(Option<&str>, Option<&str>)> = Vec::new();
    let mut in_nodes = false;
    for line in text.lines().map(str::trim) {
        if line == "Nodes:" {
            in_nodes = true;
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match (in_nodes, key.trim()) {
            (false, "Name") => name = Some(value),
            (false, "Driver") => driver = Some(value),
            (true, "Name") => nodes.push((None, None)),
            (true, "Endpoint") => {
                if let Some(n) = nodes.last_mut() {
                    n.0 = Some(value);
                }
            }
            (true, "Status") => {
                if let Some(n) = nodes.last_mut() {
                    n.1 = Some(value);
                }
            }
            _ => {}
        }
    }
    if name != Some(builder) {
        return Err(format!(
            "buildx answered for builder {}, not {builder}",
            display(name.unwrap_or("?"))
        ));
    }
    match driver {
        Some("docker" | "docker-container") => {}
        other => {
            return Err(format!(
                "the build cache is on a {} builder, not the checked docker daemon",
                display(other.unwrap_or("unknown"))
            ));
        }
    }
    if nodes.is_empty() {
        return Err("buildx inspect: no builder node".into());
    }
    for (endpoint, status) in nodes {
        if !matches!(endpoint, Some(e) if e == builder || e == host) {
            return Err(format!(
                "the builder runs on {}, not the checked docker daemon",
                display(endpoint.unwrap_or("?"))
            ));
        }
        if status != Some("running") {
            return Err(format!(
                "the builder is {}: starting it could download buildkit",
                display(status.unwrap_or("not running"))
            ));
        }
    }
    Ok(())
}

/// The endpoint [`ready`] checked: every docker child is pinned to it.
struct Endpoint {
    prog: PathBuf,
    /// The checked `unix://` host.
    host: String,
    /// The checked context's buildx builder ([`DEFAULT_BUILDER`] under `DOCKER_HOST`).
    builder: String,
}

impl Endpoint {
    /// `env` with `DOCKER_HOST` and `BUILDX_BUILDER` pinned to the checked values and no
    /// `DOCKER_CONTEXT`.
    fn env(&self, env: &ToolEnv) -> ToolEnv {
        env.pin(
            &[
                ("DOCKER_HOST", OsStr::new(&self.host)),
                ("BUILDX_BUILDER", OsStr::new(&self.builder)),
            ],
            &["DOCKER_CONTEXT"],
        )
    }
}

/// The checked endpoint when docker can be used; else the row every docker category gets.
fn ready(cx: &Cx, limit: Duration, deadline: Instant) -> Result<Endpoint, Row> {
    let prog = resolve(cx.env, "docker").map_err(Row::Unavailable)?;
    let (builder, host) = match cx.env.get("DOCKER_HOST") {
        Some(h) => (
            DEFAULT_BUILDER.to_string(),
            h.to_string_lossy().into_owned(),
        ),
        None => {
            let argv = os(&prog, &["context", "inspect", "--format", CONTEXT_FORMAT]);
            let out = probe_for(cx, &argv, limit, deadline).map_err(ProbeErr::row)?;
            parse_context(&out).map_err(Row::Unavailable)?
        }
    };
    socket_ok(&host).map_err(Row::Unavailable)?;
    Ok(Endpoint {
        prog,
        host,
        builder,
    })
}

/// Checks with `buildx inspect` (run in the pinned `cx`) that the build cache stays on `ep`.
fn builder_check(
    cx: &Cx,
    ep: &Endpoint,
    limit: Duration,
    deadline: Instant,
) -> Result<(), ProbeErr> {
    let out = probe_for(cx, &os(&ep.prog, &["buildx", "inspect"]), limit, deadline)?;
    builder_local(&out, &ep.builder, &ep.host).map_err(failed(BUILD_CACHE))
}

/// What the scan of one category needs.
struct Scan<'a> {
    /// The pass's context with the environment pinned to `ep`.
    cx: &'a Cx<'a>,
    ep: &'a Endpoint,
    prog: &'a Path,
    limit: Duration,
    deadline: Instant,
    settings: &'a CleanupSettings,
    now: i64,
}

impl Scan<'_> {
    fn probe(&self, args: &[&str]) -> Result<Vec<u8>, ProbeErr> {
        probe_for(self.cx, &os(self.prog, args), self.limit, self.deadline)
    }

    /// Seconds from `created` to the scan's time (a clock skew reads as 0).
    fn age_of(&self, created: i64) -> u64 {
        u64::try_from(self.now.saturating_sub(created)).unwrap_or(0)
    }

    /// The age of a row whose JSON carries `CreatedAt`; None when it is missing or unreadable
    /// (the age is shown, never decided on, so a bad value hides only the age).
    fn created_age(&self, m: &Map<String, Value>) -> Option<u64> {
        let c = field(m, "CreatedAt").ok()?;
        parse_created(c).map(|c| self.age_of(c))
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
            age: None,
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
        // The row's age is its youngest counted image: every image in it is at least that old.
        let mut youngest: Option<i64> = None;
        for m in json_lines(&out).map_err(&f)? {
            let c = field(&m, "CreatedAt").map_err(&f)?;
            let created =
                parse_created(c).ok_or_else(|| f(format!("bad CreatedAt {}", display(c))))?;
            let size = size_field(&m).map_err(&f)?;
            if self.now - created >= age {
                n += 1;
                bytes = bytes.saturating_add(size);
                youngest = Some(youngest.map_or(created, |y| y.max(created)));
            }
        }
        Ok(if n == 0 {
            Vec::new()
        } else {
            let mut it = self.item(DANGLING, WHOLE, String::new(), n, bytes);
            it.age = youngest.map(|c| self.age_of(c));
            vec![it]
        })
    }

    /// Build cache older than the age limit: one category row, "up to".
    fn build_cache(&self) -> Result<Vec<Item>, ProbeErr> {
        builder_check(self.cx, self.ep, self.limit, self.deadline)?;
        let filter = until(self.settings.docker_age_days);
        let out = self.probe(&["builder", "du", "--filter", &filter])?;
        let bytes = parse_builder_du(&out).map_err(failed(BUILD_CACHE))?;
        Ok(if bytes == 0 {
            Vec::new()
        } else {
            vec![self.item(BUILD_CACHE, WHOLE, String::new(), 1, bytes)]
        })
    }

    /// Exited and created containers, one row each with its own layer's size. Sizing walks
    /// every container's layer: when that runs past the probe limit the containers are listed
    /// again without sizes rather than hidden.
    fn stopped(&self) -> Result<Vec<Item>, ProbeErr> {
        const LIST: [&str; 6] = [
            "ps",
            "-a",
            "--filter",
            "status=exited",
            "--filter",
            "status=created",
        ];
        let sized = [&LIST[..], &["--size", "--format", JSON]].concat();
        let (out, sized) = match self.probe(&sized) {
            Err(ProbeErr::TimedOut(_)) => (
                self.probe(&[&LIST[..], &["--format", JSON]].concat())?,
                false,
            ),
            other => (other?, true),
        };
        let f = failed(STOPPED);
        let mut items = Vec::new();
        for m in json_lines(&out).map_err(&f)? {
            let id = field(&m, "ID").map_err(&f)?;
            let mut label = format!(
                "{} ({}) {}",
                field(&m, "Names").unwrap_or(""),
                field(&m, "Image").unwrap_or(""),
                field(&m, "Status").unwrap_or("")
            );
            let bytes = if sized {
                size_field(&m).map_err(&f)?
            } else {
                label.push_str(" (size not measured)");
                0
            };
            let mut it = self.item(STOPPED, id, display(&label), 1, bytes);
            it.age = self.created_age(&m);
            items.push(it);
        }
        Ok(items)
    }

    /// Tagged images no container (running or not) uses, one row per image id. An image tagged
    /// in more than one repository is listed blocked: `image rm <id>` refuses it without `-f`.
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
        // id → (tags, repositories, size, used, age)
        type Image<'a> = (Vec<String>, BTreeSet<&'a str>, u64, bool, Option<u64>);
        let images = json_lines(&images).map_err(&f)?;
        let mut by_id: BTreeMap<String, Image<'_>> = BTreeMap::new();
        for m in &images {
            let id = field(m, "ID").map_err(&f)?;
            let id = id.strip_prefix("sha256:").unwrap_or(id).to_string();
            let repo = field(m, "Repository").map_err(&f)?;
            let tag = field(m, "Tag").map_err(&f)?;
            let size = size_field(m).map_err(&f)?;
            let name = format!("{repo}:{tag}");
            let in_use = used.iter().any(|u| {
                *u == name
                    || (tag == "latest" && u == repo)
                    || (!id.is_empty() && u.strip_prefix("sha256:").unwrap_or(u).starts_with(&id))
            });
            let age = self.created_age(m);
            let e = by_id
                .entry(id)
                .or_insert((Vec::new(), BTreeSet::new(), size, false, age));
            e.0.push(name);
            e.1.insert(repo);
            e.3 |= in_use;
        }
        Ok(by_id
            .into_iter()
            .filter(|(_, (_, _, _, in_use, _))| !in_use)
            .map(|(id, (tags, repos, size, _, age))| {
                let mut it = self.item(TAGGED, &id, display(&tags.join(", ")), 1, size);
                it.age = age;
                if repos.len() > 1 {
                    it.argv.clear();
                    it.selected = false;
                    it.blocked = Some(MULTI_REPO.into());
                }
                it
            })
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
        let ep = match ready(cx, self.probe_limit, deadline) {
            Ok(ep) => ep,
            Err(row) => {
                let out = all(row);
                log_listings(log, &out);
                return out;
            }
        };
        let env = ep.env(cx.env);
        let pinned = Cx {
            ctx: cx.ctx,
            env: &env,
        };
        let scan = Scan {
            cx: &pinned,
            ep: &ep,
            prog: &ep.prog,
            limit: self.probe_limit,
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
        let cut = || {
            if cx.ctx.stop.load(std::sync::atomic::Ordering::Relaxed) {
                Outcome::Stopped
            } else {
                Outcome::NoTime
            }
        };
        let ep = match ready(cx, self.probe_limit, deadline) {
            Ok(ep) => ep,
            Err(Row::Unavailable(why)) => return refuse(log, why),
            Err(_) => return cut(),
        };
        let env = ep.env(cx.env);
        let pinned = Cx {
            ctx: cx.ctx,
            env: &env,
        };
        if item.category == BUILD_CACHE {
            match builder_check(&pinned, &ep, self.probe_limit, deadline) {
                Ok(()) => {}
                Err(ProbeErr::Cut) => return cut(),
                Err(ProbeErr::Failed(why) | ProbeErr::TimedOut(why)) => return refuse(log, why),
            }
        }
        // The command is built again from the item's key, never taken from the item.
        let Some(argv) = action_argv(
            &ep.prog,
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
        let end = act(&pinned, &argv, ITEM_TOOL, deadline);
        log.line(now_secs(), &format!("{}: result: {end:?}", item.category));
        end
    }

    /// Docker's own report of the item's kind (`docker system df`, read-only), from the
    /// endpoint checked again like every other docker child. A docker data root may sit in a
    /// VM or on another disk, so free space of a local folder would not tell what went. The
    /// same report before and after; Stop cuts its probes.
    fn reading(&self, cx: &Cx, item: &Item, deadline: Instant, _: Moment) -> Option<Reading> {
        let kind = df_type(item.category)?;
        let ep = ready(cx, self.probe_limit, deadline).ok()?;
        let env = ep.env(cx.env);
        let pinned = Cx {
            ctx: cx.ctx,
            env: &env,
        };
        let argv = os(&ep.prog, &["system", "df", "--format", JSON]);
        let out = probe_for(&pinned, &argv, self.probe_limit, deadline).ok()?;
        // The endpoint goes with the size: a report from another daemon (a `docker context use`
        // meanwhile) is never compared with this one.
        let bytes = parse_system_df(&out, kind).ok()?;
        Some(Reading::Used(bytes, ep.host))
    }

    fn costly_reading(&self) -> bool {
        true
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
    use crate::supervise::watchdog::Watchdog;

    /// The fake docker: records argv, the endpoint variables, cwd, env, stdin and nice, then
    /// answers from `<rec>/<name>.{out,code,sleep,linger}` by the command it was given
    /// (`linger` leaves a process behind that holds the output pipe).
    const FAKE: &str = r#"#!/bin/sh
R='@REC@'
printf '%s\n' "$*" >> "$R/argv.log"
printf '%s|%s|%s|%s\n' "$*" "${DOCKER_HOST-}" "${BUILDX_BUILDER-}" "${DOCKER_CONTEXT-}" >> "$R/pin.log"
pwd >> "$R/cwd.log"
env > "$R/env.last"
readlink /proc/$$/fd/0 >> "$R/stdin.log"
awk '{print $19}' /proc/$$/stat >> "$R/nice.log"
case "$*" in
  "context inspect --format {{.Name}} {{.Endpoints.docker.Host}}") r=context ;;
  "buildx inspect") r=buildx ;;
  "image ls --filter dangling=true --format {{json .}}") r=dangling ;;
  "builder du --filter until=168h") r=builder_du ;;
  "ps -a --filter status=exited --filter status=created --size --format {{json .}}") r=stopped ;;
  "ps -a --filter status=exited --filter status=created --format {{json .}}") r=stopped_unsized ;;
  "image ls --filter dangling=false --format {{json .}}") r=tagged ;;
  "ps -a --format {{json .}}") r=all ;;
  "system df --format {{json .}}") r=system_df ;;
  *) r=action ;;
esac
if [ -f "$R/$r.linger" ]; then
  # The holder writes its pid after it left this group, and the fake waits for that: a holder
  # still in the group when the fake exits is killed with it and frees the pipe.
  setsid /bin/sh -c 'echo $$ > "$1/linger.pid"; exec sleep "$2"' sh "$R" "$(cat "$R/$r.linger")" &
  n=0
  while [ ! -s "$R/linger.pid" ] && [ "$n" -lt 3000 ]; do sleep 0.01; n=$((n+1)); done
fi
if [ -f "$R/$r.sleep" ]; then sleep "$(cat "$R/$r.sleep")"; fi
if [ -f "$R/$r.out" ]; then cat "$R/$r.out"; fi
if [ -f "$R/$r.code" ]; then exit "$(cat "$R/$r.code")"; fi
exit 0
"#;

    /// A fake `sudo` that only records that it ran.
    const FAKE_SUDO: &str = "#!/bin/sh\necho \"$*\" >> '@REC@/sudo.log'\nexit 0\n";

    const UTILS: [&str; 7] = ["env", "readlink", "awk", "cat", "sleep", "printf", "setsid"];

    struct Rig {
        tmp: tempfile::TempDir,
        bin: PathBuf,
        rec: PathBuf,
        sock: PathBuf,
        _listener: UnixListener,
        ctx: Ctx,
        env: ToolEnv,
        probes: Arc<FakeProbes>,
        docker: Docker,
    }

    /// The fake's context name.
    const CTX: &str = "rig-ctx";

    /// `buildx inspect` of a builder.
    fn buildx(name: &str, driver: &str, endpoint: &str, status: &str) -> String {
        format!(
            "Name:          {name}\nDriver:        {driver}\nLast Activity: 2024-05-01 10:00:00 \
             +0000 UTC\n\nNodes:\nName:             {name}0\nEndpoint:         {endpoint}\n\
             Status:           {status}\nBuildKit version: v0.12.5\nPlatforms:        \
             linux/amd64\n"
        )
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
                format!("{CTX} unix://{}\n", sock.display()),
            )
            .unwrap();
            std::fs::write(
                rec.join("buildx.out"),
                buildx(CTX, "docker", CTX, "running"),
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
                docker: Docker {
                    probe_limit: ITEM_PROBE,
                },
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
                    "\n",
                    r#"{"ID":"555555555555","Repository":"app","Tag":"v1","Size":"200MB"}"#,
                    "\n",
                    r#"{"ID":"555555555555","Repository":"registry.example.com/app","Tag":"v1","Size":"200MB"}"#,
                    "\n"
                ),
            );
            self.respond(
                "stopped_unsized",
                concat!(
                    r#"{"ID":"0123456789ab","Names":"db-old","Image":"postgres:15","Status":"Exited (0) 3 weeks ago"}"#,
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
            self.docker.scan(&self.cx(), &mut th, &mut self.log())
        }

        fn scan(&self) -> Vec<Listing> {
            self.scan_until(Instant::now() + SCAN_BOX)
        }

        fn clean(&self, item: &Item) -> Outcome {
            let mut th = self.throttle(Instant::now() + Duration::from_secs(120));
            self.docker
                .clean(&self.cx(), item, &mut th, &mut self.log())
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
                    || l.starts_with("buildx inspect")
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
        assert_eq!(tagged.len(), 2, "images a container uses are not offered");
        assert_eq!(tagged[0].key, "111111111111");
        assert_eq!(tagged[0].label, "myapp:v1, myapp:v1-copy");
        assert_eq!(tagged[0].bytes, 300_000_000);
        assert!(
            !tagged[0].selected,
            "a tagged image may be wanted: unchecked"
        );
        assert!(
            tagged[0].blocked.is_none(),
            "one repository: removable by id"
        );
        // Two repositories: `image rm <id>` would need -f, so the row is blocked.
        assert_eq!(tagged[1].key, "555555555555");
        assert_eq!(tagged[1].blocked.as_deref(), Some(MULTI_REPO));
        assert!(tagged[1].argv.is_empty() && !tagged[1].selected);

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

    /// D218 (the view's age column): the dangling row's age is its youngest counted image
    /// (2021-06-01 00:00 +0200; the image from a day ago is not counted); rows whose JSON has
    /// no CreatedAt, and the build cache (no time per row), carry no age.
    #[test]
    fn rows_carry_the_age_docker_reports() {
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        let youngest = parse_created("2021-06-01 00:00:00 +0200 CEST").unwrap();
        let want = u64::try_from(now_secs() - youngest).unwrap();
        let age = items(&l, DANGLING)[0]
            .age
            .expect("the dangling row has an age");
        assert!(
            age.abs_diff(want) <= 600,
            "age {age} s, want about {want} s"
        );
        assert!(
            items(&l, STOPPED).iter().all(|i| i.age.is_none()),
            "no CreatedAt in the fixture: no age"
        );
        assert_eq!(items(&l, BUILD_CACHE)[0].age, None);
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
            age: None,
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
            ["context inspect --format {{.Name}} {{.Endpoints.docker.Host}}"],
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
        rig.respond("context", "remote ssh://me@build-box\n");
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

    /// (command, DOCKER_HOST, BUILDX_BUILDER, DOCKER_CONTEXT) of every docker child.
    fn pin_log(rig: &Rig) -> Vec<(String, String, String, String)> {
        rig.lines("pin.log")
            .iter()
            .map(|l| {
                let v: Vec<&str> = l.split('|').collect();
                assert_eq!(v.len(), 4, "{l}");
                (v[0].into(), v[1].into(), v[2].into(), v[3].into())
            })
            .collect()
    }

    #[test]
    fn every_command_is_pinned_to_the_checked_endpoint_and_its_own_builder() {
        let mut rig = Rig::new();
        rig.fixtures();
        let path = rig.env.get("PATH").unwrap().to_owned();
        rig.env = ToolEnv::from_vars([
            ("PATH", path.as_os_str()),
            ("DOCKER_CONTEXT", OsStr::new(CTX)),
            ("BUILDX_BUILDER", OsStr::new("remote-ci")),
        ]);
        let sock = format!("unix://{}", rig.sock.display());
        let l = rig.scan();
        rig.clean(&items(&l, BUILD_CACHE)[0]);
        rig.clean(&items(&l, DANGLING)[0]);
        let pins = pin_log(&rig);
        let (probes, rest): (Vec<_>, Vec<_>) = pins
            .iter()
            .partition(|p| p.0.starts_with("context inspect"));
        assert_eq!(probes.len(), 3, "one endpoint check per scan and per clean");
        for p in probes {
            assert_eq!(p.3, CTX, "the endpoint probe reads the user's context");
        }
        for (cmd, host, builder, context) in &rest {
            assert_eq!(host, &sock, "{cmd}: the checked host, never re-resolved");
            assert_eq!(builder, CTX, "{cmd}: the checked context's own builder");
            assert!(context.is_empty(), "{cmd}: no context over the host");
        }
        let ran: Vec<&str> = rest.iter().map(|p| p.0.as_str()).collect();
        for want in [
            "buildx inspect",
            "builder du --filter until=168h",
            "builder prune --force --filter until=168h",
            "image prune --force --filter until=168h",
        ] {
            assert!(ran.contains(&want), "{want} in {ran:?}");
        }

        // Under DOCKER_HOST the builder is the default context's.
        let mut rig = Rig::new();
        rig.fixtures();
        rig.respond("buildx", &buildx("default", "docker", "default", "running"));
        let path = rig.env.get("PATH").unwrap().to_owned();
        let sock = format!("unix://{}", rig.sock.display());
        rig.env = ToolEnv::from_vars([
            ("PATH", path.as_os_str()),
            ("DOCKER_HOST", OsStr::new(&sock)),
            ("BUILDX_BUILDER", OsStr::new("remote-ci")),
        ]);
        let l = rig.scan();
        assert_eq!(rig.clean(&items(&l, BUILD_CACHE)[0]), Outcome::Done);
        let pins = pin_log(&rig);
        assert!(!pins.is_empty());
        for (cmd, host, builder, _) in &pins {
            assert_eq!((host, builder.as_str()), (&sock, DEFAULT_BUILDER), "{cmd}");
        }
    }

    #[test]
    fn a_remote_or_stopped_builder_hides_the_build_cache_and_nothing_starts_it() {
        for (why, out, code) in [
            (
                "remote",
                buildx(CTX, "remote", "tcp://ci-box:1234", "running"),
                "0",
            ),
            ("kubernetes", buildx(CTX, "kubernetes", CTX, "running"), "0"),
            (
                "inactive",
                buildx(CTX, "docker-container", CTX, "inactive"),
                "0",
            ),
            (
                "ssh node",
                buildx(CTX, "docker-container", "ssh-ctx", "running"),
                "0",
            ),
            (
                "other builder",
                buildx("remote-ci", "docker", "remote-ci", "running"),
                "0",
            ),
            ("no buildx", String::new(), "1"),
        ] {
            let rig = Rig::new();
            rig.fixtures();
            rig.respond("buildx", &out);
            rig.set("buildx", "code", code);
            let l = rig.scan();
            assert!(
                matches!(row(&l, BUILD_CACHE), Row::Unavailable(_)),
                "{why}: {:?}",
                row(&l, BUILD_CACHE)
            );
            assert_eq!(items(&l, DANGLING).len(), 1, "{why}: only the build cache");
            assert!(
                !rig.lines("argv.log")
                    .iter()
                    .any(|a| a.starts_with("builder")),
                "{why}: neither du nor prune runs"
            );
        }
        // A docker-container builder already running on the checked daemon is fine.
        let rig = Rig::new();
        rig.fixtures();
        rig.respond("buildx", &buildx(CTX, "docker-container", CTX, "running"));
        assert_eq!(items(&rig.scan(), BUILD_CACHE).len(), 1);

        // The builder changed between the scan and the confirm: refused, nothing pruned.
        let rig = Rig::new();
        rig.fixtures();
        let l = rig.scan();
        rig.respond(
            "buildx",
            &buildx(CTX, "remote", "tcp://ci-box:1234", "running"),
        );
        let out = rig.clean(&items(&l, BUILD_CACHE)[0]);
        assert!(
            matches!(&out, Outcome::Refused(w) if w.contains("remote")),
            "{out:?}"
        );
        assert!(actions(&rig).is_empty(), "{:?}", actions(&rig));
    }

    #[test]
    fn a_process_left_holding_the_output_pipe_does_not_hold_the_scan() {
        let rig = Rig::new();
        rig.fixtures();
        rig.set("dangling", "linger", "30");
        let begun = Instant::now();
        let l = rig.scan();
        let took = begun.elapsed();
        let pid = std::fs::read_to_string(rig.rec.join("linger.pid")).unwrap_or_default();
        if let Some(p) = pid
            .trim()
            .parse()
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
        }
        // The holder lingers 30 s; a scan that waited for the held pipe would take that long.
        // The bound sits well under it and well over what a loaded machine needs.
        assert!(took < Duration::from_secs(20), "{took:?}");
        assert!(unavailable(&l, DANGLING).contains("stayed open"), "{l:?}");
        assert_eq!(items(&l, STOPPED).len(), 2, "the rest is scanned");
    }

    #[test]
    fn sizing_stopped_containers_past_the_limit_lists_them_without_sizes() {
        let mut rig = Rig::new();
        rig.fixtures();
        rig.docker.probe_limit = Duration::from_secs(2);
        rig.set("stopped", "sleep", "30");
        let l = rig.scan();
        let stopped = items(&l, STOPPED);
        assert_eq!(stopped.len(), 1, "{l:?}");
        assert_eq!(
            (stopped[0].key.as_str(), stopped[0].bytes),
            ("0123456789ab", 0)
        );
        assert!(
            stopped[0].label.contains("size not measured"),
            "{}",
            stopped[0].label
        );
        assert!(stopped[0].blocked.is_none() && !stopped[0].argv.is_empty());
        assert_eq!(items(&l, TAGGED).len(), 2, "the rest is scanned");
        assert!(
            rig.ctx.dog.tracked().is_empty(),
            "the sizing probe was ended"
        );
    }

    #[test]
    fn a_reason_built_from_tool_text_is_display_safe() {
        let rig = Rig::new();
        rig.fixtures();
        rig.respond(
            "dangling",
            r#"{"ID":"aaaaaaaaaaaa","CreatedAt":"2020-01-02 03:04:05 +0000 UTC","Size":"1\u001b[2JXB"}"#,
        );
        rig.respond(
            "stopped",
            &format!(
                r#"{{"ID":"0123456789ab","Names":"x","Image":"x","Status":"x","Size":"{}B"}}"#,
                '\u{202e}'
            ),
        );
        let l = rig.scan();
        for id in [DANGLING, STOPPED] {
            let why = unavailable(&l, id);
            assert!(why.contains("bad size"), "{why}");
            assert!(
                !why.contains('\u{1b}') && !why.contains('\u{202e}'),
                "{why:?}"
            );
        }
        rig.respond(
            "dangling",
            r#"{"ID":"aaaaaaaaaaaa","CreatedAt":"\u001b[31m2020","Size":"1GB"}"#,
        );
        let why = unavailable(&rig.scan(), DANGLING);
        assert!(
            why.contains("bad CreatedAt") && !why.contains('\u{1b}'),
            "{why:?}"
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

    /// AC-D3: the freed size of a docker item comes from docker's own `system df`, read
    /// through the checked endpoint like every probe; it is never an action, and a failing
    /// or malformed report reads "not measured" (None), never 0.
    #[test]
    fn the_reading_is_dockers_own_system_df_of_the_items_kind() {
        let rig = Rig::new();
        rig.fixtures();
        rig.respond(
            "system_df",
            concat!(
                r#"{"Active":"1","Reclaimable":"1.2GB (60%)","Size":"2GB","TotalCount":"3","Type":"Images"}"#,
                "\n",
                r#"{"Active":"0","Reclaimable":"12.5MB (100%)","Size":"12.5MB","TotalCount":"1","Type":"Containers"}"#,
                "\n",
                r#"{"Active":"0","Reclaimable":"0B","Size":"5GB","TotalCount":"2","Type":"Local Volumes"}"#,
                "\n",
                r#"{"Active":"0","Reclaimable":"1.2GB","Size":"1.2GB","TotalCount":"9","Type":"Build Cache"}"#,
                "\n"
            ),
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut it = rig.fixtures_tagged_item();
        let read = |it: &Item| rig.docker.reading(&rig.cx(), it, deadline, Moment::After);
        // Each report names the endpoint it came from.
        let host = format!("unix://{}", rig.sock.display());
        let used = |n: u64| Some(Reading::Used(n, host.clone()));
        assert_eq!(read(&it), used(2_000_000_000));
        it.category = STOPPED;
        assert_eq!(read(&it), used(12_500_000));
        it.category = BUILD_CACHE;
        assert_eq!(read(&it), used(1_200_000_000));
        it.category = DANGLING;
        assert_eq!(read(&it), used(2_000_000_000));
        assert!(
            rig.docker.costly_reading(),
            "a failing report stops the run's docker readings"
        );
        // Only `system df` ran, pinned to the checked endpoint; nothing was removed.
        let ran = rig.lines("argv.log");
        assert!(
            ran.iter()
                .filter(|l| !l.starts_with("context inspect"))
                .all(|l| l == "system df --format {{json .}}"),
            "{ran:?}"
        );
        assert!(
            !ran.iter()
                .any(|l| l.contains("prune") || l.contains(" rm ") || l.contains("volume")),
            "{ran:?}"
        );
        // A report without the kind, a malformed one or a failing docker: not measured.
        rig.respond("system_df", r#"{"Type":"Images","Size":"lots"}"#);
        assert_eq!(read(&it), None);
        rig.respond("system_df", "not json\n");
        assert_eq!(read(&it), None);
        rig.respond("system_df", r#"{"Type":"Containers","Size":"1MB"}"#);
        assert_eq!(read(&it), None, "no Images line");
        it.category = "pip_cache";
        assert_eq!(read(&it), None, "not a docker kind");
    }

    /// Review DC minor: `docker context use other` between the reading before and the one
    /// after a removal: the two reports come from two daemons, so nothing is called freed.
    #[test]
    fn readings_from_two_endpoints_measure_nothing() {
        let rig = Rig::new();
        rig.fixtures();
        rig.respond("system_df", "{\"Type\":\"Images\",\"Size\":\"2GB\"}\n");
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut it = rig.fixtures_tagged_item();
        it.bytes = 4_000_000_000;
        let before = rig.docker.reading(&rig.cx(), &it, deadline, Moment::Before);
        let other = rig.sock.with_file_name("other.sock");
        let _other = UnixListener::bind(&other).unwrap();
        rig.respond("context", &format!("{CTX} unix://{}\n", other.display()));
        rig.respond("system_df", "{\"Type\":\"Images\",\"Size\":\"500MB\"}\n");
        let after = rig.docker.reading(&rig.cx(), &it, deadline, Moment::After);
        assert_eq!(
            after,
            Some(Reading::Used(
                500_000_000,
                format!("unix://{}", other.display())
            ))
        );
        assert!(before.is_some());
        assert_eq!(
            crate::cleanup::cat::freed(&it, before.as_ref(), after.as_ref()),
            None
        );
        // Back on the first daemon, the same endpoint again: measured.
        rig.respond("context", &format!("{CTX} unix://{}\n", rig.sock.display()));
        let again = rig.docker.reading(&rig.cx(), &it, deadline, Moment::After);
        assert_eq!(
            crate::cleanup::cat::freed(&it, before.as_ref(), again.as_ref()),
            Some(1_500_000_000)
        );
    }

    // ---- parsing ------------------------------------------------------------------------

    #[test]
    fn system_df_lines_parse_strictly() {
        let out = concat!(
            r#"{"Type":"Images","Size":"1.5GB"}"#,
            "\n\n",
            r#"{"Type":"Build Cache","Size":"0B"}"#,
            "\n"
        );
        assert_eq!(parse_system_df(out.as_bytes(), "Images"), Ok(1_500_000_000));
        assert_eq!(parse_system_df(out.as_bytes(), "Build Cache"), Ok(0));
        assert!(parse_system_df(out.as_bytes(), "Containers").is_err());
        let twice = concat!(
            r#"{"Type":"Images","Size":"1GB"}"#,
            "\n",
            r#"{"Type":"Images","Size":"2GB"}"#
        );
        assert!(parse_system_df(twice.as_bytes(), "Images").is_err());
        assert!(parse_system_df(br#"{"Size":"1GB"}"#, "Images").is_err());
        assert!(parse_system_df(b"\xff", "Images").is_err());
        assert_eq!(df_type(TAGGED), Some("Images"));
        assert_eq!(df_type(DANGLING), Some("Images"));
        assert_eq!(df_type(STOPPED), Some("Containers"));
        assert_eq!(df_type(BUILD_CACHE), Some("Build Cache"));
        assert_eq!(df_type("npm_cache"), None);
    }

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
            "1969-12-31 23:59:59 +0000 UTC",
            "10000-01-01 00:00:00 +0000 UTC",
            "9223372036854775807-01-01 00:00:00 +0000 UTC",
            "2024-01-01 00:00:61 +0000 UTC",
            "2024-01-01 00:00:9223372036854775807 +0000 UTC",
        ] {
            assert_eq!(parse_created(bad), None, "{bad}");
        }
        assert!(parse_created("9999-12-31 23:59:60 -2359 X").is_some());
        assert_eq!(
            parse_context(b"desktop-linux unix:///home/u/.docker/run/docker.sock\n"),
            Ok((
                "desktop-linux".into(),
                "unix:///home/u/.docker/run/docker.sock".into()
            ))
        );
        for bad in [
            &b""[..],
            b"unix:///var/run/docker.sock\n",
            b"-x unix:///s\n",
            b"a b c\n",
            b"a unix:///s\nb unix:///t\n",
        ] {
            assert!(parse_context(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            builder_local(
                buildx("default", "docker", "default", "running").as_bytes(),
                "default",
                "unix:///s"
            ),
            Ok(())
        );
        assert!(
            builder_local(
                buildx("default", "docker", "default", "running").as_bytes(),
                "ctx",
                "unix:///s"
            )
            .is_err()
        );
        assert!(id_ok("0123456789ab") && id_ok(&"a".repeat(64)));
        assert!(!id_ok("0123456789a") && !id_ok(&"a".repeat(65)) && !id_ok("-v0123456789a"));
        assert_eq!(parse_builder_du(b""), Ok(0));
        assert_eq!(parse_builder_du(b"Reclaimable:\t0B\nTotal:\t0B\n"), Ok(0));
        assert!(parse_builder_du(b"something else\n").is_err());
        assert!(parse_builder_du(b"Reclaimable: 1GB\nReclaimable: 2GB\n").is_err());
        assert_eq!(parse_size("1024PB"), Some(1_024_000_000_000_000_000));
        for absurd in ["99999999PB", "2000PB", "99999999999999999999999TiB"] {
            assert_eq!(parse_size(absurd), None, "{absurd}");
        }
    }

    // ---- adopted from QC DC3 --------------------------------------------------------------

    fn snap(dir: &Path) -> Vec<(String, u64, u32, u128)> {
        fn walk(d: &Path, base: &Path, v: &mut Vec<(String, u64, u32, u128)>) {
            let mut es: Vec<_> = std::fs::read_dir(d).unwrap().flatten().collect();
            es.sort_by_key(|e| e.file_name());
            for e in es {
                let md = std::fs::symlink_metadata(e.path()).unwrap();
                let t = md
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                v.push((
                    e.path().strip_prefix(base).unwrap().display().to_string(),
                    md.len(),
                    md.permissions().mode(),
                    t,
                ));
                if md.is_dir() {
                    walk(&e.path(), base, v);
                }
            }
        }
        let mut v = Vec::new();
        walk(dir, dir, &mut v);
        v
    }

    fn hidden_all(l: &[Listing]) -> Vec<String> {
        IDS.iter().map(|id| unavailable(l, id)).collect()
    }

    #[test]
    fn detection_matrix() {
        // not installed (empty PATH; only relative PATH entries)
        let mut rig = Rig::new();
        rig.fixtures();
        let empty = rig.tmp.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        rig.env = ToolEnv::from_vars([("PATH", empty.to_str().unwrap())]);
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("not installed"), "{w}");
        }
        rig.env = ToolEnv::from_vars([("PATH", "bin:./bin:..")]);
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("not installed"), "{w}");
        }
        assert!(rig.lines("argv.log").is_empty());

        // not running: socket removed; DOCKER_HOST at a missing socket
        let rig = Rig::new();
        rig.fixtures();
        std::fs::remove_file(&rig.sock).unwrap();
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("not running"), "{w}");
        }
        assert_eq!(
            rig.lines("argv.log").len(),
            1,
            "only the endpoint probe ran"
        );

        // a stale regular file where the socket should be
        std::fs::write(&rig.sock, "x").unwrap();
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("not a socket"), "{w}");
        }

        // non-local endpoints through the context
        for host in [
            "tcp://10.0.0.5:2375",
            "tcp://localhost:2375",
            "ssh://me@box",
            "npipe:////./pipe/docker_engine",
            "http://x",
            "unix://relative/sock",
            "unix:relative",
            "fd://",
            "",
            "unix:///a\nunix:///b",
        ] {
            let rig = Rig::new();
            rig.fixtures();
            rig.respond("context", &format!("{CTX} {host}\n"));
            let l = rig.scan();
            for w in hidden_all(&l) {
                assert!(!w.is_empty(), "{host}");
            }
            assert_eq!(
                rig.lines("argv.log").len(),
                1,
                "{host}: only the endpoint probe"
            );
        }
        // non-local endpoints through DOCKER_HOST
        for host in [
            "tcp://10.0.0.5:2375",
            "tcp://127.0.0.1:2375",
            "ssh://x",
            "http://y",
        ] {
            let mut rig = Rig::new();
            rig.fixtures();
            let path = rig.env.get("PATH").unwrap().to_owned();
            rig.env = ToolEnv::from_vars([
                ("PATH", path.as_os_str()),
                ("DOCKER_HOST", std::ffi::OsStr::new(host)),
            ]);
            for w in hidden_all(&rig.scan()) {
                assert!(w.contains("not a local socket"), "{host}: {w}");
            }
            assert!(
                rig.lines("argv.log").is_empty(),
                "{host}: no docker process at all"
            );
            // a clean of a previously scanned item is refused too
            let it = Item {
                category: DANGLING,
                key: WHOLE.into(),
                label: String::new(),
                count: 1,
                bytes: 1,
                up_to: true,
                argv: action_argv(&rig.bin.join("docker"), DANGLING, WHOLE, 7).unwrap(),
                selected: true,
                age: None,
                blocked: None,
            };
            assert!(matches!(rig.clean(&it), Outcome::Refused(_)), "{host}");
            assert!(rig.lines("argv.log").is_empty());
        }
        // a context probe that fails or is silent hides docker
        let rig = Rig::new();
        rig.set("context", "code", "1");
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("exited with 1"), "{w}");
        }
        let rig = Rig::new();
        rig.respond("context", "");
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("no single context"), "{w}");
        }
    }

    #[test]
    fn hostile_and_malformed_output_is_handled_safely() {
        let rig = Rig::new();
        rig.fixtures();
        // hostile text in names/tags
        let nasty = "a\u{1b}[2Jb\u{7}c\u{202e}d\u{0}e\u{85}f\\n";
        let long = "n".repeat(5000);
        let stopped = format!(
            "{}\n{}\n",
            serde_json::json!({"ID":"0123456789ab","Names":nasty,"Image":long,"Status":"x\ny","Size":"1B"}),
            serde_json::json!({"ID":"0123456789ac","Names":"ok","Image":"i","Status":"s","Size":"1B"}),
        );
        rig.respond("stopped", &stopped);
        let tagged = format!(
            "{}\n",
            serde_json::json!({"ID":"555555555555","Repository":nasty,"Tag":long,"Size":"1B"})
        );
        rig.respond("tagged", &tagged);
        let l = rig.scan();
        for it in items(&l, STOPPED).iter().chain(items(&l, TAGGED)) {
            assert!(
                it.label.chars().all(|c| !c.is_control() && c != '\u{202e}'),
                "{:?}",
                it.label
            );
            assert!(
                it.label.chars().count() <= super::super::LABEL_MAX + 1,
                "{}",
                it.label.len()
            );
        }

        // non-UTF-8, non-JSON, non-object, wrong types, missing/bad size: hidden, never a panic
        let bads: [&[u8]; 14] = [
            b"\xff\xfe{\"ID\":\"0123456789ab\"}\n",
            b"not json\n",
            b"[]\n",
            b"null\n",
            b"\"x\"\n",
            b"{\"ID\":1,\"Size\":\"1B\"}\n",
            b"{\"ID\":\"0123456789ab\"}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":5}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":\"-1GB\"}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":\"NaNGB\"}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":\"infTB\"}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":\"1e400GB\"}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":\"1\"}\n",
            b"{\"ID\":\"0123456789ab\",\"Size\":\"\"}\n",
        ];
        for b in bads {
            std::fs::write(rig.rec.join("stopped.out"), b).unwrap();
            std::fs::write(rig.rec.join("dangling.out"), b).unwrap();
            std::fs::write(rig.rec.join("tagged.out"), b).unwrap();
            std::fs::write(rig.rec.join("builder_du.out"), b).unwrap();
            let l = rig.scan();
            for id in IDS {
                match row(&l, id) {
                    Row::Unavailable(_) => {}
                    Row::Items(v) => assert!(
                        v.is_empty() || v.iter().all(|i| i.bytes < u64::MAX),
                        "{id} {:?} {v:?}",
                        String::from_utf8_lossy(b)
                    ),
                    other => panic!("{id}: {other:?}"),
                }
            }
        }

        // enormous sizes must not panic (sum of u64::MAX values)
        let big = concat!(
            r#"{"ID":"0123456789ab","Names":"a","Image":"i","Status":"s","Size":"99999999PB (virtual 1B)"}"#,
            "\n",
            r#"{"ID":"0123456789ac","Names":"b","Image":"i","Status":"s","Size":"99999999PB"}"#,
            "\n"
        );
        rig.respond("stopped", big);
        rig.respond("dangling", "\n");
        rig.respond("tagged", "\n");
        rig.respond("builder_du", "Reclaimable:\t99999999PB\n");
        let overflow = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rig.scan()));

        // many rows under the cap
        let mut many = String::new();
        for i in 0..5000 {
            many += &format!(
                "{{\"ID\":\"{i:012x}\",\"Names\":\"n{i}\",\"Image\":\"i\",\"Status\":\"s\",\"Size\":\"1kB\"}}\n"
            );
        }
        rig.respond("stopped", &many);
        let t = Instant::now();
        let l = rig.scan();
        assert_eq!(items(&l, STOPPED).len(), 5000);
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());

        // ids that are not hex are blocked and never get an argv (injection of flags/paths)
        let ids = [
            "../../etc",
            "-v0123456789ab",
            "0123456789ab --volumes",
            "0123456789AB",
            "volume",
            "",
            "0123456789ab\n",
            "sha256:0123456789ab",
        ];
        let mut s = String::new();
        for id in ids {
            s += &format!(
                "{}\n",
                serde_json::json!({"ID":id,"Names":"x","Image":"i","Status":"s","Size":"1B"})
            );
        }
        rig.respond("stopped", &s);
        let l = rig.scan();
        let it = items(&l, STOPPED);
        assert_eq!(it.len(), ids.len());
        for i in it {
            assert!(
                i.blocked.is_some() && i.argv.is_empty() && !i.selected,
                "{i:?}"
            );
            assert!(matches!(rig.clean(i), Outcome::Refused(_)));
        }
        assert!(actions(&rig).is_empty());
        assert!(
            overflow.is_ok(),
            "DEFECT: a scan panics on enormous sizes (u64 sum overflow)"
        );
    }

    #[test]
    fn preselection_follows_mode_for_all_81_combinations() {
        let mut rig = Rig::new();
        rig.fixtures();
        // defaults (D128)
        let s = CleanupSettings::default();
        assert_eq!(s.docker_dangling, CleanupMode::Auto);
        assert_eq!(s.docker_build_cache, CleanupMode::Auto);
        assert_eq!(s.docker_stopped, CleanupMode::Ask);
        assert_eq!(s.docker_tagged, CleanupMode::Ask);
        let l = rig.scan();
        for id in [DANGLING, BUILD_CACHE] {
            assert!(items(&l, id).iter().all(|i| i.selected), "{id}");
        }
        for id in [STOPPED, TAGGED] {
            assert!(items(&l, id).iter().all(|i| !i.selected), "{id}");
        }
        let modes = [CleanupMode::Auto, CleanupMode::Ask, CleanupMode::Off];
        for a in modes {
            for b in modes {
                for c in modes {
                    for d in modes {
                        rig.ctx.settings.docker_dangling = a;
                        rig.ctx.settings.docker_build_cache = b;
                        rig.ctx.settings.docker_stopped = c;
                        rig.ctx.settings.docker_tagged = d;
                        let l = rig.scan();
                        for (id, m) in [(DANGLING, a), (BUILD_CACHE, b), (STOPPED, c), (TAGGED, d)]
                        {
                            if m == CleanupMode::Off {
                                assert!(l.iter().all(|x| x.id != id), "{id} listed while off");
                            } else {
                                let v = items(&l, id);
                                assert!(!v.is_empty(), "{id}");
                                for i in v {
                                    assert_eq!(
                                        i.selected,
                                        m == CleanupMode::Auto && i.blocked.is_none(),
                                        "{id} {m:?} {i:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        // all off: no process at all
        let before = rig.lines("argv.log").len();
        assert!(rig.scan().is_empty());
        assert_eq!(rig.lines("argv.log").len(), before);
        // a confirmed clean of an off category is refused; nothing ran
        let l = {
            rig.ctx.settings = CleanupSettings::default();
            rig.scan()
        };
        let it = items(&l, DANGLING)[0].clone();
        rig.ctx.settings.docker_dangling = CleanupMode::Off;
        assert!(matches!(rig.clean(&it), Outcome::Refused(_)));
        assert!(actions(&rig).is_empty());
    }

    #[test]
    fn tampered_item_commands_are_refused_and_nothing_runs() {
        let rig = Rig::new();
        rig.fixtures();
        write_exec(
            &rig.bin.join("sudo"),
            &FAKE_SUDO.replace("@REC@", rig.rec.to_str().unwrap()),
        );
        let l = rig.scan();
        let prog = rig.bin.join("docker");
        let sudo = rig.bin.join("sudo");
        let base: Vec<Item> = [DANGLING, BUILD_CACHE, STOPPED, TAGGED]
            .iter()
            .map(|id| items(&l, id)[0].clone())
            .collect();
        let mut tampered: Vec<Item> = Vec::new();
        for b in &base {
            // sudo prepended, program swapped, extra args, replaced verb, volumes, empty, system
            let mut v = b.clone();
            let mut a = vec![sudo.as_os_str().to_owned()];
            a.extend(b.argv.clone());
            v.argv = a;
            tampered.push(v);
            let mut v = b.clone();
            v.argv[0] = sudo.as_os_str().to_owned();
            tampered.push(v);
            let mut v = b.clone();
            v.argv[0] = OsString::from("/bin/echo");
            tampered.push(v);
            let mut v = b.clone();
            v.argv.push("--volumes".into());
            tampered.push(v);
            let mut v = b.clone();
            v.argv.push("-a".into());
            tampered.push(v);
            let mut v = b.clone();
            v.argv = os(&prog, &["system", "prune", "--volumes", "--force"]);
            tampered.push(v);
            let mut v = b.clone();
            v.argv = os(&prog, &["volume", "prune", "--force"]);
            tampered.push(v);
            let mut v = b.clone();
            v.argv = Vec::new();
            tampered.push(v);
            let mut v = b.clone();
            v.blocked = None;
            v.argv = os(&prog, &["image", "prune", "--all", "--force"]);
            tampered.push(v);
            let mut v = b.clone();
            v.key = "deadbeefdead".into();
            tampered.push(v);
            let mut v = b.clone();
            v.key = "-v".into();
            tampered.push(v);
            let mut v = b.clone();
            v.category = "docker_volumes";
            tampered.push(v);
            let mut v = b.clone();
            v.category = "team";
            tampered.push(v);
        }
        // cross-category: tagged key with stopped category shape
        let mut x = items(&l, STOPPED)[0].clone();
        x.argv = os(&prog, &["image", "rm", &x.key]);
        tampered.push(x);
        for it in &tampered {
            let o = rig.clean(it);
            assert!(matches!(o, Outcome::Refused(_)), "{o:?} for {it:?}");
        }
        assert!(actions(&rig).is_empty(), "{:?}", actions(&rig));
        assert!(rig.lines("sudo.log").is_empty());
        assert!(rig.log_text().contains("refused"));
    }

    #[test]
    fn privilege_tools_refused_by_name_link_and_set_id() {
        use crate::cleanup::cat::REFUSED_PROGRAMS;
        for name in REFUSED_PROGRAMS {
            let rig = Rig::new();
            rig.fixtures();
            let rec = rig.rec.to_str().unwrap();
            write_exec(&rig.bin.join(name), &FAKE_SUDO.replace("@REC@", rec));
            // by name
            assert!(resolve(&rig.env, name).is_err(), "{name}");
            // by a two-step link chain
            std::fs::remove_file(rig.bin.join("docker")).unwrap();
            symlink(rig.bin.join(name), rig.bin.join("l1")).unwrap();
            symlink(rig.bin.join("l1"), rig.bin.join("l2")).unwrap();
            symlink(rig.bin.join("l2"), rig.bin.join("docker")).unwrap();
            for w in hidden_all(&rig.scan()) {
                assert!(w.contains("refused"), "{name}: {w}");
            }
            assert!(rig.lines("sudo.log").is_empty() && rig.lines("argv.log").is_empty());
            // clean via a link is refused as well
            let it = Item {
                category: DANGLING,
                key: WHOLE.into(),
                label: String::new(),
                count: 1,
                bytes: 1,
                up_to: true,
                argv: action_argv(&rig.bin.join("docker"), DANGLING, WHOLE, 7).unwrap(),
                selected: true,
                age: None,
                blocked: None,
            };
            assert!(matches!(rig.clean(&it), Outcome::Refused(_)));
            assert!(rig.lines("sudo.log").is_empty());
            // exec itself refuses a privilege tool as program or argument
            let cx = rig.cx();
            let dl = Instant::now() + Duration::from_secs(10);
            for argv in [
                vec![OsString::from(rig.bin.join(name))],
                vec![OsString::from("/usr/bin/env"), OsString::from(name)],
                vec![OsString::from(name)],
                vec![],
            ] {
                assert!(
                    crate::cleanup::cat::exec(&cx, &argv, Duration::from_secs(5), dl, true)
                        .is_err(),
                    "{argv:?}"
                );
            }
        }
        // set-id (setuid, setgid) docker
        for mode in [0o4755, 0o2755, 0o6755] {
            let rig = Rig::new();
            rig.fixtures();
            std::fs::set_permissions(
                rig.bin.join("docker"),
                std::fs::Permissions::from_mode(mode),
            )
            .unwrap();
            let got = std::fs::metadata(rig.bin.join("docker"))
                .unwrap()
                .permissions()
                .mode();
            assert!(got & 0o6000 != 0, "chmod {mode:o} did not stick: {got:o}");
            for w in hidden_all(&rig.scan()) {
                assert!(w.contains("set-id"), "{mode:o}: {w}");
            }
            assert!(rig.lines("argv.log").is_empty());
        }
        // a hard link to a set-id sudo named docker
        let rig = Rig::new();
        rig.fixtures();
        let rec = rig.rec.to_str().unwrap();
        write_exec(&rig.bin.join("sudo"), &FAKE_SUDO.replace("@REC@", rec));
        std::fs::set_permissions(
            rig.bin.join("sudo"),
            std::fs::Permissions::from_mode(0o4755),
        )
        .unwrap();
        std::fs::remove_file(rig.bin.join("docker")).unwrap();
        std::fs::hard_link(rig.bin.join("sudo"), rig.bin.join("docker")).unwrap();
        for w in hidden_all(&rig.scan()) {
            assert!(w.contains("set-id"), "{w}");
        }
        assert!(rig.lines("sudo.log").is_empty());
        // a directory on PATH named sudo is fine
        let rig = Rig::new();
        rig.fixtures();
        let d = rig.tmp.path().join("sudo");
        std::fs::create_dir(&d).unwrap();
        std::fs::copy(rig.bin.join("docker"), d.join("docker")).unwrap();
        let path = format!(
            "{}:{}",
            d.display(),
            rig.env.get("PATH").unwrap().to_str().unwrap()
        );
        let env = ToolEnv::from_vars([("PATH", path.as_str())]);
        assert_eq!(resolve(&env, "docker"), Ok(d.join("docker")));
    }

    #[test]
    fn children_run_low_priority_fixed_env_stdin_null_capped_output_in_the_box() {
        use crate::cleanup::cat::ERR_CAP;
        let mut rig = Rig::new();
        rig.fixtures();
        let path = rig.env.get("PATH").unwrap().to_owned();
        rig.env = ToolEnv::from_vars([
            ("PATH", path.as_os_str()),
            ("HOME", rig.tmp.path().as_os_str()),
            ("GIT_DIR", std::ffi::OsStr::new("/x")),
            ("GIT_WORK_TREE", std::ffi::OsStr::new("/x")),
            ("GIT_INDEX_FILE", std::ffi::OsStr::new("/x")),
            ("CARGO_TARGET_DIR", std::ffi::OsStr::new("/x")),
            ("CARGO_BUILD_TARGET_DIR", std::ffi::OsStr::new("/x")),
            ("RUSTUP_TOOLCHAIN", std::ffi::OsStr::new("nightly")),
            ("RUSTC_WRAPPER", std::ffi::OsStr::new("sccache")),
            ("LD_PRELOAD", std::ffi::OsStr::new("/evil.so")),
            ("LD_LIBRARY_PATH", std::ffi::OsStr::new("/evil")),
            ("ANTHROPIC_API_KEY", std::ffi::OsStr::new("secret")),
            ("SSH_AUTH_SOCK", std::ffi::OsStr::new("/s")),
            ("TERM", std::ffi::OsStr::new("xterm")),
            ("NO_COLOR", std::ffi::OsStr::new("0")),
        ]);
        let l = rig.scan();
        let env = std::fs::read_to_string(rig.rec.join("env.last")).unwrap();
        let has = |env: &str, k: &str| env.lines().any(|l| l.starts_with(&format!("{k}=")));
        for gone in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "RUSTUP_TOOLCHAIN",
            "RUSTC_WRAPPER",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "ANTHROPIC_API_KEY",
            "SSH_AUTH_SOCK",
        ] {
            assert!(!has(&env, gone), "{gone} leaked: {env}");
        }
        assert!(env.lines().any(|l| l == "TERM=dumb") && env.lines().any(|l| l == "NO_COLOR=1"));
        assert!(
            env.lines().any(|l| l == "npm_config_offline=true"),
            "probe-only value present in probes"
        );
        // action: last invocation
        let it = items(&l, DANGLING)[0].clone();
        assert_eq!(rig.clean(&it), Outcome::Done);
        let env = std::fs::read_to_string(rig.rec.join("env.last")).unwrap();
        assert!(!has(&env, "npm_config_offline") && !has(&env, "GIT_DIR"));
        assert!(rig.lines("nice.log").len() >= 7);
        assert!(rig.lines("nice.log").iter().all(|n| n == "19"));
        assert!(rig.lines("stdin.log").iter().all(|s| s == "/dev/null"));
        let dir = rig.ctx.dir.to_str().unwrap().to_string();
        assert!(rig.lines("cwd.log").iter().all(|c| *c == dir));

        // action stderr flood: bounded error text, no hang
        let rec = rig.rec.to_str().unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n \"context inspect\"*) cat '{rec}/context.out';;\n \"image rm\"*|\"container rm\"*) awk 'BEGIN{{for(i=0;i<400000;i++) print \"errorerrorerrorerrorerrorerrorerror\"}}' >&2; exit 1;;\n *) echo;;\nesac\nexit 0\n"
        );
        write_exec(&rig.bin.join("docker"), &script);
        let tagged = rig.fixtures_tagged_item();
        let t = Instant::now();
        let o = rig.clean(&tagged);
        assert!(t.elapsed() < Duration::from_secs(30));
        match &o {
            Outcome::Failed(w) => assert!(w.len() < ERR_CAP + 64, "{}", w.len()),
            other => panic!("{other:?}"),
        }

        // time box: an action that sleeps past the pass's box is ended and reaped
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n \"context inspect\"*) cat '{rec}/context.out';;\n \"image rm\"*) echo $$ > '{rec}/pid'; sleep 60 & echo $! > '{rec}/cpid'; wait;;\n *) echo;;\nesac\nexit 0\n"
        );
        write_exec(&rig.bin.join("docker"), &script);
        let mut th = rig.throttle(Instant::now() + Duration::from_secs(4));
        let t = Instant::now();
        let o = rig
            .docker
            .clean(&rig.cx(), &tagged, &mut th, &mut rig.log());
        let took = t.elapsed();
        // deadline (4 s) + TERM_GRACE + margin
        assert!(took < Duration::from_secs(9), "{took:?}");
        assert!(matches!(o, Outcome::NoTime), "{o:?}");
        assert!(rig.ctx.dog.tracked().is_empty());
        for f in ["pid", "cpid"] {
            let pid = std::fs::read_to_string(rig.rec.join(f))
                .unwrap()
                .trim()
                .to_string();
            let end = Instant::now() + Duration::from_secs(10);
            let mut alive = true;
            while Instant::now() < end {
                let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
                alive = !stat.is_empty() && !stat.contains(") Z ");
                if !alive {
                    break;
                }
                std::thread::yield_now();
            }
            assert!(!alive, "{f} {pid} survived the box");
        }
    }

    impl Rig {
        fn fixtures_tagged_item(&self) -> Item {
            Item {
                category: TAGGED,
                key: "111111111111".into(),
                label: "myapp:v1".into(),
                count: 1,
                bytes: 1,
                up_to: true,
                argv: action_argv(&self.bin.join("docker"), TAGGED, "111111111111", 7).unwrap(),
                selected: false,
                age: None,
                blocked: None,
            }
        }
    }

    #[test]
    fn user4_nothing_outside_dockers_own_commands_is_touched() {
        let rig = Rig::new();
        rig.fixtures();
        let user = rig.tmp.path().join("user");
        for f in [
            "docs/a.txt",
            "project/target/debug/x",
            "project/src/main.rs",
            "docker/volumes/data/db.bin",
            "volumes/v1/file",
            ".ssh/id",
            ".config/x",
        ] {
            let p = user.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, f).unwrap();
        }
        let (u0, b0, t0) = (
            snap(&user),
            snap(&rig.bin),
            snap(&rig.tmp.path().join("utils")),
        );
        let state0: Vec<_> = snap(&rig.ctx.dir).into_iter().map(|x| x.0).collect();
        let l = rig.scan();
        for lst in &l {
            for it in items(&l, lst.id) {
                if it.blocked.is_none() {
                    assert_eq!(rig.clean(it), Outcome::Done);
                }
            }
        }
        rig.set("action", "code", "1");
        for lst in &l {
            for it in items(&l, lst.id) {
                if it.blocked.is_none() {
                    assert!(matches!(rig.clean(it), Outcome::Failed(_)));
                }
            }
        }
        assert_eq!(snap(&user), u0);
        assert_eq!(snap(&rig.bin), b0);
        assert_eq!(snap(&rig.tmp.path().join("utils")), t0);
        // vr-ide itself only added log files to its own state folder
        for (name, ..) in snap(&rig.ctx.dir) {
            assert!(state0.contains(&name) || name.starts_with("log-"), "{name}");
        }
        // every process vr-ide started was docker with one of its own verbs
        for a in rig.lines("argv.log") {
            let w: Vec<&str> = a.split_whitespace().collect();
            assert!(
                ["context", "buildx", "image", "builder", "ps", "container"].contains(&w[0]),
                "{a}"
            );
            assert!(
                !w.iter().any(|x| FORBIDDEN_ARGS.contains(x) && *x != "-a"),
                "{a}"
            );
        }
        // a/-a only in the read-only `ps -a` probes
        for a in rig.lines("argv.log") {
            if a.split_whitespace().any(|x| x == "-a") {
                assert!(a.starts_with("ps -a "), "{a}");
            }
        }
        assert!(rig.lines("sudo.log").is_empty());
    }
}
