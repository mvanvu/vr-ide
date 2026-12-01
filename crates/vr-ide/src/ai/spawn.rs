//! How an agent starts (SEC-8): the program and its arguments come from `ai_tools` only, the
//! program is found in the absolute `PATH` entries (or given as an absolute path), it is started
//! as argv without a shell, in a canonical workspace folder, and its environment loses vr-ide's
//! own variables and the relative `PATH` entries.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vr_config::AiTool;

/// Which conversation a session starts on (the picker's second step, D14).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartMode {
    /// A new conversation: the tool's `args` only.
    #[default]
    New,
    /// The last conversation: `args` then `continue_args` (restore and restart use it too).
    Continue,
    /// An earlier one, chosen in the tool's own list: `args` then `resume_args`.
    Resume,
}

impl StartMode {
    /// The picker's wording.
    pub fn title(self) -> &'static str {
        match self {
            StartMode::New => "New",
            StartMode::Continue => "Continue last",
            StartMode::Resume => "Choose earlier",
        }
    }
}

/// The modes `tool` offers, New first; a tool without resume arguments offers only New.
pub fn modes(tool: &AiTool) -> Vec<StartMode> {
    let mut out = vec![StartMode::New];
    if !tool.continue_args.is_empty() {
        out.push(StartMode::Continue);
    }
    if !tool.resume_args.is_empty() {
        out.push(StartMode::Resume);
    }
    out
}

/// The modes of a start on an SSH workspace's server (R25): New, and Continue last when the tool
/// has continue arguments. "Choose earlier" is not offered there.
pub fn remote_modes(tool: &AiTool) -> Vec<StartMode> {
    modes(tool)
        .into_iter()
        .filter(|m| *m != StartMode::Resume)
        .collect()
}

/// The arguments for a start in `mode`; a mode the tool has no arguments for is a plain start.
pub fn args(tool: &AiTool, mode: StartMode) -> Vec<String> {
    let extra: &[String] = match mode {
        StartMode::New => &[],
        StartMode::Continue => &tool.continue_args,
        StartMode::Resume => &tool.resume_args,
    };
    tool.args.iter().chain(extra).cloned().collect()
}

/// The mode a restored or exited session starts again in: Continue when the tool has it.
pub fn again_mode(tool: &AiTool) -> StartMode {
    if tool.continue_args.is_empty() {
        StartMode::New
    } else {
        StartMode::Continue
    }
}

/// What a start runs: one of the picker's modes, or one known conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start<'a> {
    Mode(StartMode),
    /// The conversation with this id ([`args_by_id`]); the session counts as continued.
    Id(&'a str),
}

impl Start<'_> {
    pub fn mode(self) -> StartMode {
        match self {
            Start::Mode(m) => m,
            Start::Id(_) => StartMode::Continue,
        }
    }
}

/// The only `ai_tools` entry a team session runs on (SEC-T12).
pub const TEAM_TOOL: &str = "claude";

/// The first prompt of a new team conversation: claude's positional prompt, never typed into
/// the terminal (SEC-T11).
pub const TEAM_PROMPT: &str = "/ai-dev-team:dev-team";

/// The plugin name of the ai-dev-team snapshot (its `.claude-plugin/plugin.json`): claude
/// names its agents `ai-dev-team:<name>` (D124: task workers run them).
pub const PLUGIN_NAME: &str = "ai-dev-team";

/// What a session is started as (P4-2a): an ordinary agent without the plugin, an ordinary
/// local claude session on the ai-dev-team snapshot `plugin_src` has just verified, or the team
/// ("AI: Start Team") on its run's pinned snapshot. The caller holds the snapshot's spawn lock
/// until the start returns. The path lives only for this start: it is never stored (SEC-T8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind<'a> {
    /// No `--plugin-dir`: a tool other than claude, a session on a server, or no snapshot.
    #[default]
    Ordinary,
    /// A local claude session with `--plugin-dir <plugin_dir>` and no first prompt.
    Plugin {
        plugin_dir: &'a Path,
    },
    Team {
        plugin_dir: &'a Path,
    },
}

impl<'a> Kind<'a> {
    /// A team session on `plugin_dir` when `team`; else an ordinary one, with the plugin when a
    /// snapshot was given. A team session always has its snapshot (the check refuses without).
    pub fn of(team: bool, plugin_dir: Option<&'a Path>) -> Kind<'a> {
        match (team, plugin_dir) {
            (true, Some(plugin_dir)) => Kind::Team { plugin_dir },
            (_, Some(plugin_dir)) => Kind::Plugin { plugin_dir },
            (_, None) => Kind::Ordinary,
        }
    }

    /// The snapshot this start passes as `--plugin-dir`.
    pub fn plugin_dir(self) -> Option<&'a Path> {
        match self {
            Kind::Ordinary => None,
            Kind::Plugin { plugin_dir } | Kind::Team { plugin_dir } => Some(plugin_dir),
        }
    }

    /// The same start without the plugin (a team start is kept). Only tests use it: a session
    /// of an SSH place never reaches a local start (AC-T11).
    #[cfg(test)]
    pub fn without_plugin(self) -> Kind<'a> {
        match self {
            Kind::Plugin { .. } => Kind::Ordinary,
            other => other,
        }
    }
}

/// `args` (the tool's words for `start`) for a session of `kind`. A claude session with a
/// snapshot (ordinary or team) gets `--plugin-dir <dir>` as two elements in front (SEC-T8). A
/// team session gets [`TEAM_PROMPT`] as the last word only on a new conversation, never on a
/// start by id or a continue (SEC-T11), after `--`: an option of the user's `args` that takes
/// several values (claude's `--add-dir <dirs...>`) would otherwise read the prompt as one more
/// value. A session without a snapshot (SEC-T10), or any tool not named claude (SEC-T12), keeps
/// `args` as they are.
pub fn kind_args(tool: &str, kind: Kind<'_>, start: Start<'_>, args: &mut Vec<OsString>) {
    let Some(plugin_dir) = kind.plugin_dir() else {
        return;
    };
    if tool != TEAM_TOOL {
        return;
    }
    args.splice(
        0..0,
        [
            OsString::from("--plugin-dir"),
            plugin_dir.as_os_str().to_owned(),
        ],
    );
    if matches!(kind, Kind::Team { .. }) && start == Start::Mode(StartMode::New) {
        args.push(OsString::from("--"));
        args.push(OsString::from(TEAM_PROMPT));
    }
}

/// The team MCP server's name in a leader's `--mcp-config` (P2-9).
pub const TEAM_SERVER: &str = "vr-ide-team";

/// The only permission a native leader gains (SEC-O9): the team server's tools.
pub const TEAM_ALLOW: &str = "mcp__vr-ide-team__*";

/// Set to `1` in a native leader's environment (the team's skill and guard read it); removed
/// from every other agent's environment, so an inherited value never reaches a prose leader.
pub const NATIVE_ENV: &str = "AI_DEV_TEAM_NATIVE";

/// The hand-off file of a local claude run (HU-0, [`super::auto_clear`]): the session writes its
/// one-line resume prompt there at a clean stop point and vr-ide clears its context and types
/// that line back. Inherited values are removed with the other `VR_IDE_*` variables.
pub const HANDOFF_ENV: &str = "VR_IDE_HANDOFF";

/// A native team leader (P2-9): `--mcp-config <config>` as two elements in front of `args`,
/// called after [`kind_args`], so `--plugin-dir` always follows and closes claude's variadic
/// `--mcp-config <configs...>`. Only claude, only a team session; anything else is unchanged.
pub fn native_args(tool: &str, kind: Kind<'_>, config: &Path, args: &mut Vec<OsString>) {
    if tool != TEAM_TOOL || !matches!(kind, Kind::Team { .. }) {
        return;
    }
    args.splice(
        0..0,
        [
            OsString::from("--mcp-config"),
            config.as_os_str().to_owned(),
        ],
    );
}

/// The words `tool` resumes one conversation by its id with (the id follows as its own
/// argument). Fixed per tool like the account variables, never from settings: claude
/// `--resume <id>`, codex `resume <id>` (its subcommand, codex 0.144.1; SEC-32).
pub fn resume_words(tool: &str) -> Option<&'static [&'static str]> {
    match tool {
        "claude" => Some(&["--resume"]),
        "codex" => Some(&["resume"]),
        _ => None,
    }
}

/// What codex 0.144.1 prints (and then exits) when `resume <id>` names no saved conversation.
pub const CODEX_NOT_FOUND: &str = "No saved session found with ID";

/// Most non-blank characters codex's not-found line has after the id: the rest of its one
/// sentence ("<id>. Run `codex resume` without an ID to choose from existing sessions.").
const NOT_FOUND_REST_MAX: usize = 120;

/// `screen` (rows joined by `\n`) ends with codex's exit message saying it found no conversation
/// `id`: with every blank removed (a row loses its trailing blanks and a wrap may fall on a
/// space), the rows after the last blank one hold [`CODEX_NOT_FOUND`] + `id`, followed by no
/// more than the rest of that sentence. Whatever precedes it (codex's binary holds the sentence
/// alone; a caller may add `Error: `) does not matter. A conversation shown again that merely
/// quotes the line is not that message.
pub fn codex_not_found(screen: &str, id: &str) -> bool {
    exit_message(screen, CODEX_NOT_FOUND, id, NOT_FOUND_REST_MAX)
}

/// What claude prints (and then exits) when `--resume <id>` names no conversation; the id ends
/// the message.
pub const CLAUDE_NOT_FOUND: &str = "No conversation found with session ID:";

/// `screen` ends with claude's exit message saying it found no conversation `id`, read as
/// [`codex_not_found`] reads codex's, with nothing after the id.
pub fn claude_not_found(screen: &str, id: &str) -> bool {
    exit_message(screen, CLAUDE_NOT_FOUND, id, 0)
}

/// The rows after the last blank one, every blank removed, hold `message` + `id` followed by at
/// most `rest_max` characters.
fn exit_message(screen: &str, message: &str, id: &str, rest_max: usize) -> bool {
    let squeeze = |s: &str| s.split_whitespace().collect::<String>();
    let rows: Vec<&str> = screen.lines().collect();
    let Some(end) = rows.iter().rposition(|r| !r.trim().is_empty()) else {
        return false;
    };
    let start = rows[..end]
        .iter()
        .rposition(|r| r.trim().is_empty())
        .map_or(0, |r| r + 1);
    let block = squeeze(&rows[start..=end].concat());
    let want = format!("{}{id}", squeeze(message));
    block
        .rfind(&want)
        .is_some_and(|at| block[at + want.len()..].chars().count() <= rest_max)
}

/// The arguments resuming conversation `id` (SEC-24, SEC-31): the tool's `args`, its resume
/// words, the id — each its own argument, never with `continue_args`. `None` unless the id is a
/// canonical lowercase UUID (it could read as an option otherwise) and the tool resumes by id.
pub fn args_by_id(tool: &AiTool, id: &str) -> Option<Vec<String>> {
    let words = resume_words(&tool.name)?;
    if !super::usage::valid_session_id(id) {
        return None;
    }
    Some(
        tool.args
            .iter()
            .cloned()
            .chain(words.iter().map(|w| w.to_string()))
            .chain([id.to_string()])
            .collect(),
    )
}

/// How a restored or exited session starts again (SEC-31): by its id when one is known and
/// usable, in place of the continue arguments, which with a shared history would pick the
/// folder's latest conversation of any tab and account; else [`again_mode`]. `with_accounts`:
/// the tool has named accounts ([`new_without_id`]).
pub fn again<'a>(tool: &AiTool, id: Option<&'a str>, with_accounts: bool) -> Start<'a> {
    let mode = again_mode(tool);
    match id {
        Some(id) if mode == StartMode::Continue && args_by_id(tool, id).is_some() => Start::Id(id),
        _ if new_without_id(tool, with_accounts) => Start::Mode(StartMode::New),
        _ => Start::Mode(mode),
    }
}

/// A restart or restore of `tool` with no usable id starts a new conversation instead of the
/// continue arguments: codex's `resume --last` takes the newest conversation of the shared
/// sessions folder, which may be another tab's (FR-1). Likewise for any tool once it has named
/// accounts (D72): `--continue` may open a conversation of another account. claude without
/// accounts keeps `--continue` for a session from before ids were kept (D5).
pub fn new_without_id(tool: &AiTool, with_accounts: bool) -> bool {
    again_mode(tool) == StartMode::Continue && (tool.name == "codex" || with_accounts)
}

/// The start as a line for the screen (`claude --continue`); a word with a space or a quote is
/// shown quoted. Display only: nothing ever runs this text.
pub fn command_line(tool: &AiTool, mode: StartMode) -> String {
    std::iter::once(tool.command.clone())
        .chain(args(tool, mode))
        .map(|w| {
            if w.is_empty() || w.contains([' ', '"', '\'', '\\']) {
                format!("{w:?}")
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where `command` is: an absolute path to an executable file, or a bare name found in an
/// absolute entry of `path`. A relative path (`./claude`, `bin/claude`) and a name found only
/// in a relative entry are never used: they would run a program of the workspace (SEC-8).
pub fn resolve(command: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if command.is_empty() || command.chars().any(char::is_control) {
        return None;
    }
    if command.contains('/') {
        let p = Path::new(command);
        let executable = p
            // place: guarded (resolve: the AI tool's own program, local starts only)
            .metadata()
            // place: guarded (resolve: the AI tool's own program, local starts only)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        return (p.is_absolute() && executable).then(|| p.to_path_buf());
    }
    crate::ssh::find_in_path(path?, command)
}

/// `PATH` without its relative entries (empty ones included: they mean the current folder).
pub fn absolute_path(path: &OsStr) -> OsString {
    let kept: Vec<&[u8]> = path
        .as_bytes()
        .split(|&b| b == b':')
        .filter(|d| d.first() == Some(&b'/'))
        .collect();
    OsString::from(OsStr::from_bytes(&kept.join(&b':')))
}

/// The `PATH` agents are looked up on and run with: the login shell's entries first (what the
/// user's terminal finds), then vr-ide's own entries it lacks; relative and empty entries never
/// (SEC-8), no folder twice. `None` when neither has an absolute entry.
pub fn tool_path(login: Option<&OsStr>, own: Option<&OsStr>) -> Option<OsString> {
    let mut kept: Vec<&[u8]> = Vec::new();
    for p in [login, own].into_iter().flatten() {
        for d in p.as_bytes().split(|&b| b == b':') {
            if d.first() == Some(&b'/') && !kept.contains(&d) {
                kept.push(d);
            }
        }
    }
    (!kept.is_empty()).then(|| OsString::from(OsStr::from_bytes(&kept.join(&b':'))))
}

/// The login shell's `PATH` (A5): read once, in the background from startup, for a launch that
/// did not come from a terminal (the desktop icon). Such a launch gets the session's `PATH`,
/// which lacks the folders the user's shell adds (`~/.local/bin`, nvm, pnpm); a terminal launch
/// already has them (and its `nvm use`, venv or direnv choices), so it probes nothing.
#[derive(Clone, Default)]
pub struct LoginPath(std::sync::Arc<LoginPathInner>);

#[derive(Default)]
struct LoginPathInner {
    probe: std::sync::Mutex<Option<std::thread::JoinHandle<Result<OsString, String>>>>,
    value: std::sync::OnceLock<Result<OsString, String>>,
}

impl LoginPath {
    /// A known value (tests, or nothing to add); never reported as failed.
    pub fn ready(path: Option<OsString>) -> LoginPath {
        let inner = LoginPathInner::default();
        let _ = inner.value.set(path.ok_or_else(String::new));
        LoginPath(std::sync::Arc::new(inner))
    }

    /// Starts reading `shell`'s `PATH` in the background.
    pub(crate) fn probe(shell: PathBuf, home: Option<PathBuf>) -> LoginPath {
        let handle = std::thread::Builder::new()
            .name("vr-login-path".into())
            .spawn(move || {
                super::login::login_shell_path(
                    &shell,
                    home.as_deref(),
                    super::login::LOGIN_PATH_TIMEOUT,
                )
            })
            .ok();
        let inner = LoginPathInner {
            probe: std::sync::Mutex::new(handle),
            value: std::sync::OnceLock::new(),
        };
        LoginPath(std::sync::Arc::new(inner))
    }

    /// For this launch: nothing when it came from a terminal (`from_terminal`: a terminal on any
    /// standard stream, or the window process a terminal launch detached), else a probe of
    /// `shell` (`$SHELL`, absolute only).
    pub fn for_launch(
        from_terminal: bool,
        shell: Option<OsString>,
        home: Option<PathBuf>,
    ) -> LoginPath {
        match shell.map(PathBuf::from) {
            Some(shell) if !from_terminal && shell.is_absolute() => LoginPath::probe(shell, home),
            _ => LoginPath::ready(None),
        }
    }

    /// The login shell's `PATH`; waits for the probe the first time (at most its timeout).
    pub fn get(&self) -> Option<&OsStr> {
        // Joined under the lock: a second caller waits there, then finds the value. Without a
        // probe (the default) the value is "nothing", at once.
        if self.0.value.get().is_none()
            && let Ok(mut slot) = self.0.probe.lock()
            && self.0.value.get().is_none()
        {
            let found = match slot.take() {
                Some(h) => h.join().unwrap_or_else(|_| Err("the probe failed".into())),
                None => Err(String::new()),
            };
            let _ = self.0.value.set(found);
        }
        self.0.value.get()?.as_ref().ok().map(OsString::as_os_str)
    }

    /// Without waiting: `Some` with the `PATH` (or `None` for none) once the probe has ended,
    /// `None` while it still runs.
    pub fn try_get(&self) -> Option<Option<&OsStr>> {
        if self.0.value.get().is_none() {
            let finished = self
                .0
                .probe
                .try_lock()
                .ok()
                .is_some_and(|h| h.as_ref().is_none_or(|h| h.is_finished()));
            if !finished {
                return None;
            }
            return Some(self.get());
        }
        Some(self.0.value.get()?.as_ref().ok().map(OsString::as_os_str))
    }

    /// Why a started probe gave no `PATH`, once it has ended; `None` while it runs, after a
    /// `PATH` was read, or without a probe.
    pub fn failure(&self) -> Option<&str> {
        self.try_get()?;
        match self.0.value.get()? {
            Err(e) if !e.is_empty() => Some(e),
            _ => None,
        }
    }
}

/// vr-ide's own variables in `vars`: an agent never gets them. The team's worker marker is one
/// (`orch::worker::WORKER_ENV`): only a worker's own settings set it, so the leader and every
/// other session never carry an inherited one (review_P2-10 F1). So is the overrides snapshot
/// path (`mon_override::ENV`): only a native leader's own start sets it, after this removal.
pub fn internal_vars(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    vars.map(|(k, _)| k)
        .filter(|k| {
            k.as_bytes().starts_with(b"VR_IDE_")
                || k == crate::orch::worker::WORKER_ENV
                || k == crate::orch::mon_override::ENV
        })
        .collect()
}

/// Variables an account adds to its session's environment (D11, SEC-18): the tool's own variable
/// pointing at the account folder, checked now; nothing for `None` (the tool's own config). Only
/// the spawn of that session gets them.
pub fn account_env(
    state: Option<&Path>,
    tool: &AiTool,
    account: Option<&str>,
) -> Result<Vec<(OsString, OsString)>, String> {
    super::accounts::env(state, &tool.name, account)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> AiTool {
        AiTool {
            name: "codex".into(),
            command: "codex".into(),
            args: vec!["--model".into(), "o4 mini".into()],
            continue_args: vec!["resume".into(), "--last".into()],
            resume_args: vec!["resume".into()],
        }
    }

    #[test]
    fn args_per_mode_and_display() {
        let t = tool();
        assert_eq!(args(&t, StartMode::New), ["--model", "o4 mini"]);
        assert_eq!(
            args(&t, StartMode::Continue),
            ["--model", "o4 mini", "resume", "--last"]
        );
        assert_eq!(
            args(&t, StartMode::Resume),
            ["--model", "o4 mini", "resume"]
        );
        assert_eq!(
            command_line(&t, StartMode::Continue),
            "codex --model \"o4 mini\" resume --last"
        );
        assert_eq!(
            modes(&t),
            [StartMode::New, StartMode::Continue, StartMode::Resume]
        );
        assert_eq!(again_mode(&t), StartMode::Continue);
        let plain = AiTool {
            continue_args: vec![],
            resume_args: vec![],
            ..t
        };
        assert_eq!(modes(&plain), [StartMode::New]);
        assert_eq!(again_mode(&plain), StartMode::New);
        assert_eq!(args(&plain, StartMode::Continue), ["--model", "o4 mini"]);
    }

    #[test]
    fn resolve_uses_absolute_entries_only() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let exe = bin.join("agent");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plain = bin.join("notexec");
        std::fs::write(&plain, "x").unwrap();
        let path = OsString::from(format!("bin:.::{}", bin.display()));
        assert_eq!(resolve("agent", Some(&path)), Some(exe.clone()));
        assert_eq!(resolve("notexec", Some(&path)), None);
        // Only a relative entry has it: refused.
        let rel = OsString::from("bin:.");
        assert_eq!(resolve("agent", Some(&rel)), None);
        // Paths: absolute and executable only.
        assert_eq!(resolve(exe.to_str().unwrap(), None), Some(exe.clone()));
        assert_eq!(resolve("./agent", Some(&path)), None);
        assert_eq!(resolve("bin/agent", Some(&path)), None);
        assert_eq!(resolve(plain.to_str().unwrap(), None), None);
        assert_eq!(resolve("agent; touch /tmp/p", Some(&path)), None);
        assert_eq!(resolve("", Some(&path)), None);
        assert_eq!(resolve("agent", None), None);
    }

    #[test]
    fn path_and_env_are_cleaned() {
        assert_eq!(
            absolute_path(OsStr::new("/usr/bin::.:bin:/opt/x/bin:")),
            OsString::from("/usr/bin:/opt/x/bin")
        );
        let vars = [
            ("VR_IDE_LOG", "1"),
            ("HOME", "/home/u"),
            ("VR_IDEX", "kept"),
            ("VR_IDE_", "x"),
            ("AI_DEV_TEAM_WORKER", "1"),
            ("AI_DEV_TEAM_WORKERS", "kept"),
            ("VR_TEAM_OVERRIDES", "/inherited/overrides.md"),
            ("VR_TEAM_OVERRIDES_X", "kept"),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        assert_eq!(
            internal_vars(vars.into_iter()),
            [
                OsString::from("VR_IDE_LOG"),
                OsString::from("VR_IDE_"),
                OsString::from("AI_DEV_TEAM_WORKER"),
                OsString::from("VR_TEAM_OVERRIDES")
            ]
        );
    }

    /// review_P2-10 F1: the leader's launch never carries the worker marker: its argv (native
    /// tools included) names none, and an inherited one is removed from its environment.
    #[test]
    fn the_leader_launch_never_carries_the_worker_marker() {
        let mut args = Vec::new();
        let kind = Kind::Team {
            plugin_dir: Path::new("/state/team/snap/0123456789abcdef0123456789abcdef01234567"),
        };
        kind_args("claude", kind, Start::Mode(StartMode::New), &mut args);
        native_args(
            "claude",
            kind,
            Path::new("/run/vr-ide/leader.json"),
            &mut args,
        );
        assert_eq!(args[0], OsString::from("--mcp-config"));
        assert!(
            !args
                .iter()
                .any(|a| a.to_string_lossy().contains("AI_DEV_TEAM_WORKER"))
        );
        let inherited = [("AI_DEV_TEAM_WORKER", "1"), ("HOME", "/home/u")]
            .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        assert!(
            internal_vars(inherited.into_iter()).contains(&OsString::from("AI_DEV_TEAM_WORKER"))
        );
    }

    /// SEC-24, SEC-31: only a canonical lowercase UUID becomes an argument, as its own word
    /// after the tool's fixed resume word, never beside the continue arguments.
    #[test]
    fn resume_by_id_takes_only_a_canonical_uuid() {
        const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
        let mut claude = tool();
        claude.name = "claude".into();
        assert_eq!(
            args_by_id(&claude, ID).unwrap(),
            ["--model", "o4 mini", "--resume", ID]
        );
        assert_eq!(again(&claude, Some(ID), true), Start::Id(ID));
        assert_eq!(
            again(&claude, None, false),
            Start::Mode(StartMode::Continue)
        );
        // D72: with named accounts no id never means the folder's latest conversation.
        assert_eq!(again(&claude, None, true), Start::Mode(StartMode::New));
        assert!(new_without_id(&claude, true) && !new_without_id(&claude, false));
        for bad in [
            "--dangerously-skip-permissions",
            "-x",
            "abc-123",
            "",
            "0F8E2C1A-7B3D-4E5F-9A1B-2C3D4E5F6A7B",
            "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b\n",
            " 0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b",
        ] {
            assert_eq!(args_by_id(&claude, bad), None, "{bad:?}");
            assert_eq!(
                again(&claude, Some(bad), false),
                Start::Mode(StartMode::Continue),
                "{bad:?}"
            );
        }
        // codex (SEC-32): `resume <id>` as two arguments, never `resume --last` beside it.
        assert_eq!(
            args_by_id(&tool(), ID).unwrap(),
            ["--model", "o4 mini", "resume", ID]
        );
        assert_eq!(again(&tool(), Some(ID), false), Start::Id(ID));
        assert_eq!(
            args_by_id(&tool(), "--dangerously-bypass-approvals-and-sandbox"),
            None
        );
        // A tool without resume-by-id words and one that cannot continue keep their mode.
        let mut gemini = tool();
        gemini.name = "gemini".into();
        assert_eq!(args_by_id(&gemini, ID), None);
        assert_eq!(
            again(&gemini, Some(ID), false),
            Start::Mode(StartMode::Continue)
        );
        claude.continue_args.clear();
        assert_eq!(again(&claude, Some(ID), false), Start::Mode(StartMode::New));
        assert!(
            !new_without_id(&claude, true),
            "nothing to continue: its own mode"
        );
    }

    /// `line` the way a terminal `width` wide shows it: cut into rows, each without its trailing
    /// blanks.
    fn wrapped(line: &str, width: usize) -> String {
        let chars: Vec<char> = line.chars().collect();
        chars
            .chunks(width)
            .map(|c| c.iter().collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn codex_not_found_line_at_every_width_and_only_as_the_exit_message() {
        const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
        // codex 0.144.1's sentence as its binary holds it; whatever prefix may precede it.
        let line = format!(
            "No saved session found with ID {ID}. Run `codex resume` without an ID to choose \
             from existing sessions."
        );
        for prefix in ["", "Error: ", "! "] {
            // From 2: one column wide, each space of the sentence would be a blank row.
            for width in 2..=200 {
                let screen = format!(
                    "ARGV:-c|notify=…|resume|{ID}|\nACCT:x\n{}\n\n",
                    wrapped(&format!("{prefix}{line}"), width)
                );
                assert!(codex_not_found(&screen, ID), "width {width}:\n{screen}");
            }
        }
        // Another conversation's id.
        let other = line.replace(ID, "11111111-2222-4333-8444-555555555555");
        assert!(!codex_not_found(&other, ID));
        // A conversation's tail quoting it, then codex's own rows.
        let tail = format!("{line}\n\n› Ask Codex to do anything\nquit\n");
        assert!(!codex_not_found(&tail, ID));
        let long = format!("{line} {}", "more ".repeat(40));
        assert!(!codex_not_found(&long, ID));
        assert!(!codex_not_found("", ID));
    }

    /// FR-1 QP1 (D85): claude's not-found message (as its binary holds it, the id last) at every
    /// width, and only as the exit message.
    #[test]
    fn claude_not_found_line_at_every_width_and_only_as_the_exit_message() {
        const ID: &str = "0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b";
        let line = format!("No conversation found with session ID: {ID}");
        for width in 2..=120 {
            let screen = format!("RAN:--resume|{ID}|\n{}\n\n", wrapped(&line, width));
            assert!(claude_not_found(&screen, ID), "width {width}:\n{screen}");
        }
        let other = line.replace(ID, "11111111-2222-4333-8444-555555555555");
        assert!(!claude_not_found(&other, ID));
        // A conversation's tail quoting it, then more output.
        assert!(!claude_not_found(&format!("{line}\n\n> quit\n"), ID));
        assert!(!claude_not_found(&format!("{line} and more"), ID));
        // codex's message is not claude's.
        assert!(!claude_not_found(&format!("{CODEX_NOT_FOUND} {ID}."), ID));
        assert!(!claude_not_found("", ID));
    }
}
