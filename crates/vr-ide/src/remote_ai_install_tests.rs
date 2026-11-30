//! AC-T9 / AC-T11: a whole remote AI flow in a child under `strace` while the fake
//! default and named account folders hold ai-dev-team installs. No path of those files is
//! opened or stat-ed.

use super::*;

#[test]
fn remote_flow_never_touches_the_fake_accounts_install_files() {
    let dirs = child_dirs();
    let work = dirs.state.join("accounts/work");
    let default = dirs.home.join(".claude");
    for cfg in [&work, &default] {
        std::fs::create_dir_all(cfg.join("plugins")).unwrap();
        std::fs::write(
            cfg.join("plugins/installed_plugins.json"),
            "{\"plugins\":{\"ai-dev-team@mvanvu\":[]}}",
        )
        .unwrap();
        std::fs::write(
            cfg.join("settings.json"),
            "{\"enabledPlugins\":{\"ai-dev-team@mvanvu\":true}}",
        )
        .unwrap();
    }
    let log = dirs.home.parent().unwrap().join("trace-install.log");
    let out = run_child("remote_ai_child_server_session_flow", &dirs, Some(&log));
    assert!(out.contains("R25-CHILD-OK"), "{out}");
    let trace = std::fs::read_to_string(&log).unwrap();
    assert!(trace.contains("execve("), "spy saw nothing");
    let hits: Vec<&str> = trace
        .lines()
        .filter(|l| {
            l.contains("installed_plugins.json")
                || l.contains("accounts/work")
                || l.contains(&default.display().to_string())
                || l.contains("enabledPlugins")
        })
        .collect();
    println!("TRACE lines {} hits {}", trace.lines().count(), hits.len());
    assert!(hits.is_empty(), "{}", hits.join("\n"));
    // Keep a copy of the trace for the report.
    if let Some(keep) = std::env::var_os("KEEP_TRACE") {
        std::fs::copy(&log, keep).unwrap();
    }
}
