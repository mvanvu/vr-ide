//! SSH workspace commands (R28: `remote.connect`, `/remote`; R29: `remote.disconnect`,
//! `remote.retry`; S15: `remote.forget`). Every command added here needs a row in
//! [`crate::place_table`].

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
    CommandSpec {
        name: "remote.forget",
        title: "SSH: Forget Target…",
        run: forget,
    },
];

/// `SSH: Forget Target…` (D126, AC-S7; also the section menu of an SSH place): asks once, then
/// removes everything vr-ide keeps for the command's SSH place's target
/// ([`crate::remote::forget`]); `~/.ssh` is never touched.
fn forget(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::remote::forget::forget(app);
    Ok(())
}

/// `SSH: Disconnect` (AC-R16, AC-S3): closes the active SSH place (or the window's only one),
/// with one question naming what of it ends; LOCAL and every other place stay.
fn disconnect(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::remote::lifecycle::disconnect(app);
    Ok(())
}

/// `SSH: Retry Connection`: the Retry of the "failed" state (AC-R13) on the active SSH place
/// (or the window's only one); a place without a connection connects again.
fn retry(app: &mut App, _: CmdArgs) -> CmdResult {
    crate::remote::lifecycle::retry(app);
    Ok(())
}

/// `SSH: Connect to Host…` (AC-R1): the command window with the host list. The window stays
/// local and gains one SSH place per connect (a second connect to a live target is refused by
/// the connect itself, SEC-S7).
fn connect(app: &mut App, _: CmdArgs) -> CmdResult {
    super::workspace::open_slash(app, SLASH);
    Ok(())
}

/// What `/remote forget` is typed as after `/remote `: Tab and the list complete it.
pub const FORGET_WORD: &str = "forget";

/// What `/remote forget` with no word puts in the command window.
pub const FORGET_SLASH: &str = "/remote forget ";

/// The list rows of `/remote <typed>` as (value, label): the value is the target, or `#n` for
/// the n-th recent remote workspace (`#` is outside the target charset, so no host is taken
/// for a row number); an info row has an empty value. A typed start of `forget` also lists
/// `/remote forget` (its value names that command): first, so Enter fills it, unless the typed
/// text is a known host (a config host or a recent remote workspace), whose row stays first. A
/// host named `forget` gets the value `ssh://forget`: the bare word would fill the command.
pub fn rows(app: &App, typed: &str, hosts: &[String]) -> Vec<(String, String)> {
    let typed_word = typed.trim();
    let word = (!typed_word.is_empty() && FORGET_WORD.starts_with(typed_word)).then(|| {
        let about = (super::slash::lookup(FORGET_SLASH))
            .map(|(c, _)| c.describe(app.lang()))
            .unwrap_or_default();
        (format!("{FORGET_WORD} "), format!("{FORGET_WORD}  {about}"))
    });
    let known = hosts.iter().any(|h| h == typed_word)
        || crate::ssh::Target::parse(typed_word).is_some_and(|t| {
            (app.remote_ui.recent.iter())
                .any(|e| crate::ssh::Target::parse(&e.host).is_some_and(|h| h.same_place(&t)))
        });
    let (first, last) = if known { (None, word) } else { (word, None) };
    let listed = crate::remote::host_rows(app, hosts, typed)
        .into_iter()
        .map(|r| {
            let value = match r.pick {
                HostPick::Host(t) if t == FORGET_WORD => format!("ssh://{t}"),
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
        });
    first.into_iter().chain(listed).chain(last).collect()
}

/// `/remote <target|#n>`: connects (the checks of the one target validator first; a bad
/// target keeps the window open with the message).
pub fn slash(app: &mut App, arg: &str) -> Result<(), String> {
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

/// The list rows of `/remote forget <typed>` ([`crate::remote::forget::rows`]).
pub fn forget_rows(app: &App, typed: &str) -> Vec<(String, String)> {
    crate::remote::forget::rows(app, typed)
}

/// `/remote forget <target>` ([`crate::remote::forget::slash`]): asks before anything goes.
pub fn forget_slash(app: &mut App, arg: &str) -> Result<(), String> {
    crate::remote::forget::slash(app, arg)
}
