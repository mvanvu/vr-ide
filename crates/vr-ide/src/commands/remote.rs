//! SSH workspace commands (R28: `remote.connect`, `/remote`; R29: `remote.disconnect`,
//! `remote.retry`). Every command added here needs a row in [`crate::place_table`].

use super::registry::{CmdArgs, CmdResult, CommandSpec};
use crate::app::App;
use crate::remote::HostPick;

/// What `remote.connect` puts in the command window.
pub const SLASH: &str = "/remote ";

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "remote.connect",
        title: "SSH: Connect to Host…",
        run: connect,
    },
    CommandSpec {
        name: "remote.disconnect",
        title: "SSH: Disconnect",
        run: disconnect,
    },
    CommandSpec {
        name: "remote.retry",
        title: "SSH: Retry Connection",
        run: retry,
    },
];

/// `SSH: Disconnect` (AC-R16): one question naming what ends, then the window is local and
/// empty again.
fn disconnect(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::remote::lifecycle::disconnect(app);
    Ok(())
}

/// `SSH: Retry Connection`: the Retry of the "failed" state (AC-R13).
fn retry(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::remote::lifecycle::retry(app);
    Ok(())
}

/// `SSH: Connect to Host…` (AC-R1): the command window with the host list. A remote window
/// says it is connected already (one window, one place, D11).
fn connect(app: &mut App, _: CmdArgs) -> CmdResult {
    if let Some(text) = already(app) {
        app.warn(text);
        return Ok(());
    }
    super::workspace::open_slash(app, SLASH);
    Ok(())
}

/// The notice of a connect asked for in a remote window.
fn already(app: &App) -> Option<String> {
    if !app.is_remote() {
        return None;
    }
    let target = app
        .remote_target()
        .map(str::to_string)
        .or_else(|| {
            app.remote()
                .map(|r| crate::ui::safe_text::sanitize(&r.info().host))
        })
        .unwrap_or_default();
    Some(app.tf("rconnect.already", &[("target", &target)]))
}

/// The list rows of `/remote <typed>` as (value, label): the value is the target, or `#n` for
/// the n-th recent remote workspace (`#` is outside the target charset, so no host is taken
/// for a row number); an info row has an empty value.
pub fn rows(app: &App, typed: &str, hosts: &[String]) -> Vec<(String, String)> {
    crate::remote::host_rows(app, hosts, typed)
        .into_iter()
        .map(|r| {
            let value = match r.pick {
                HostPick::Host(t) => t,
                HostPick::Recent(i) => format!("#{}", i + 1),
                HostPick::None => String::new(),
            };
            let label = if r.label.is_empty() {
                r.hint
            } else {
                format!("{}  {}", r.label, r.hint)
            };
            (value, label)
        })
        .collect()
}

/// `/remote <target|#n>`: connects (the checks of the one target validator first; a bad
/// target keeps the window open with the message).
pub fn slash(app: &mut App, arg: &str) -> Result<(), String> {
    if let Some(text) = already(app) {
        return Err(text);
    }
    let arg = arg.trim();
    let (target, folders) = match arg.strip_prefix('#') {
        Some(n) => {
            let entry = n
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| app.remote_ui.recent.get(i))
                .ok_or_else(|| app.t("rconnect.no_recent").to_string())?;
            (entry.host.clone(), entry.folders.clone())
        }
        None => match crate::ssh::Target::parse(arg) {
            Some(t) => (t.as_str().to_string(), Vec::new()),
            None => return Err(app.t("ssh.err_not_valid").to_string()),
        },
    };
    let req = crate::remote::request_for(app, &target, folders);
    crate::remote::start(app, req);
    Ok(())
}
