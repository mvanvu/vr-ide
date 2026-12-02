# RL-1 — /reload restarts the IDE (D116)

## Status
- Step 1 (done): code written — `reload.rs`, session reload file, command + slash, main restart.
- Step 2 (done): tests written (`reload_tests.rs`), slash/completion tests and docs updated.
- Step 3 (done): red proof, green run, fmt, clippy (see Steps).

## Design (decisions made in code, USER-13)
- One-shot reload file `state_dir/reload/<pid>.toml` (a `Session` + `[reload]` section; its own
  folder so the remote_guard Home-overlap sweep lists it in `OWN_STATE` as `reload`),
  written private and atomic by the same writer as `session.toml`, read and removed by
  `session::start_reload` in the new vr-ide (`--reload <pid>`, hidden flag, alone). Works for
  every window, `--session` or not (the user's own window is a plain `vr-ide` launch).
  `[reload].keep_session`: the old window kept the session file, so the new one takes the lock
  and keeps it; `session.toml` itself is still saved by the normal quit save.
- A `[reload]` section found in `session.toml` is dropped on load: argv is never run from the
  session file, only from the one-shot file.
- `request_with` decides everything before anything ends: replace running → refuse; no state
  folder → error; binary not an executable regular file (`access(X_OK)`) → error; unsaved
  buffers → recovery (`keep_discarded`, failure → error); reload file write failure → error.
  Only then `app.reload = Some(plan)` and `app.quit = true`. No question is asked (running
  terminals and agents are the point of the reload).
- Foreground capture: `tcgetpgrp` (`TermTab::foreground_pgid`); pgid == shell pid → nothing.
  `/proc/<pgid>/stat` must show it leads its group in the shell's session (pid reuse guard);
  `cmdline` must end in NUL and be UTF-8 (read in full); a known shell with only options is an
  interactive shell → nothing; `cwd` via readlink. `TerminalCommand::typable` refuses control
  characters (a tab or newline would act as keys), > 256 args, > 16 KiB, non-plain cwd.
- Restore: after each restored terminal's shell starts, `cd -- '<cwd>' && ` (only when the
  command's folder differs and still exists) + argv quoted with `ssh::args::quote` + `\r`
  written to the PTY (held until the shell reads). One info notice:
  "Reloaded: N terminals re-ran their command[; unsaved changes kept in recovery: …]".
- Restart (`main`, after `event_loop::exit*`, only on an Ok exit): keeper dropped (lock
  released), then `reload::restart` through the `Launcher` seam: TUI → exec
  `exe --tui --reload <pid>` (terminal already restored); window → spawn `exe --reload <pid>`
  with stdin /dev/null, output in `window.log`, `setsid` (no terminal: as the desktop launch).
- exe = `current_exe()` minus a trailing " (deleted)".
- Place: `ide.reload` and `/reload` are `Any` (a remote window's reload restores as its session
  restore does: recent remote row, no connect, no terminal commands); `/reload-file` keeps
  `RemoteOk`.

## Reuse

| Need | Existing code reused |
|---|---|
| Snapshot of files, layout, terminals | `session::snapshot` (+ `ai::restore::capture` for non-session windows) |
| Private atomic write, safe load | `session::write_file`, `session::load`, `session::sanitize` |
| Session lock | `session::take_lock` (via new `lock_or_notice`, shared with `start`) |
| Restore of workspace, tabs, terminals, AI | `session::restore`, `ai::restore::from_session` |
| Unsaved buffers to recovery | `App::keep_discarded` (the `/q!` path) |
| Foreground process group | `vr_term::Terminal::foreground_pgid` (tcgetpgrp) |
| Shell quoting | `ssh::args::quote` |
| Typing into a PTY | `TermTab::write` |
| Window output log, setsid start | `detach::open_log`, the `setsid` pre_exec of `detach::launch` |
| Replace-running guard | `commands::search::quit_block` |
| Test probe binaries | `ai_tests::script` |
| Orchestrator in a test App | `orch::runtime::Runtime::for_test`, `OrchestratorLock::try_acquire` |
| Terminal-tab filter of the session | new `session::kept_terminals`, now used by `snapshot` too |

## Readers
Readers of the renamed slash `/reload` → `/reload-file` (and the new `/reload`):
- `crates/vr-ide/src/commands/slash.rs` (registry + `reload_file` / `reload_ide`)
- `crates/vr-ide/src/place_table.rs` (`SLASH` rows; `ide.reload` command row)
- `crates/vr-ide/src/i18n/en.toml`, `vi.toml` (`[slash]` descriptions, `cmd.ide.reload`, `[reload]`)
- `crates/vr-ide/src/slash_tests.rs` (registry list, parse, Tab completion, reload-file test)
- `crates/vr-ide/src/completion_tests.rs` (one-match completion)
- `crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_*.snap`
- `docs/commands.md` (generated table + prose), `docs/keymap.md` (palette-only table),
  `README.md` (files table)

## Steps
1. Code: `reload.rs` (new), `session.rs` (`[reload]` section, `start_reload`,
   `write_reload`, `kept_terminals`, typing in `restore_terminal`, notice), `commands/app.rs`
   (`ide.reload`), `commands/slash.rs` (`/reload-file`, new `/reload`), `commands/terminal.rs`
   (`TermTab::foreground_pgid`), `app.rs` (`App::reload`), `main.rs` (`--reload <pid>`,
   `restart_if_reloading`), `place_table.rs`, i18n en/vi, docs.
2. Tests: `reload_tests.rs` (11 tests: registration + slash runs it; real PTY running `sleep`
   recorded, idle shell not; interactive shell / partial argv / control chars refused; command
   line quoting + cd; " (deleted)" strip; failure keeps running (missing, non-exec, folder,
   current_exe error; no reload file); `[reload]` round-trip and session.toml never runs it;
   end-to-end reload types the command into tab 0, nothing into the idle tab 1, notice with
   recovery; session window hands the session lock on; restart through the `Launcher` seam;
   `--reload` flag parsing). Slash/completion tests moved to `/reload-file`.
3. Red proof (mutation, then restored from backups): `strip_deleted` suffix changed,
   `check_exe` always Ok, `foreground_command` always None, `interactive_shell` always false,
   `take_flag` never matches, window restart skips the launcher, restore write result
   inverted, `start` keeps `[reload]`, `start_reload` never locks, `ide.reload` renamed →
   10/10 RL-1 behaviour tests FAILED (command_line test: compile-red, the function is new).
4. remote_guard Home-overlap sweep flagged the reload file in vr-ide's own state folder →
   moved to `state/reload/<pid>.toml`, `reload` added to `OWN_STATE` (added line).
5. Snapshots `render_slash_list_{40x12,80x24,120x40}` updated (only the `/reload-file` row).
7. Fix round 1 (review CHANGES_REQUESTED, leader decisions):
   - Capture: a command is recorded only when its process group is that one process (scan of
     `/proc/*/stat`, `group_members`) and its fd 0/1/2 are the shell's terminal (fd 0 of the
     shell); else `Foreground::Skipped`, counted in `[reload].skipped` and the notice
     ("; N commands not run again …"). Note: this also skips programs that keep children in
     their own group (`make`, `npm run dev`), by the leader's rule.
   - Folder: the shell's `/proc/<shell>/cwd` (as the session saves), not the program's; `cd`
     is typed only when the restored shell's folder fell back.
   - Probe: `request` runs `<exe> --reload-probe` (5 s, stdin/stderr closed, ETXTBSY retried);
     exit 0 and exactly `vr-ide-reload-probe <PROTOCOL>` (1) or the reload is refused with an
     error and vr-ide keeps running. `main` answers the flag first thing.
   - `reload::finish(app, result, mode, launcher)` drops the App (session keeper, orchestrator
     lock, MCP server, workers) before exec/spawn; a failed start returns an error naming the
     reload file and the exact recovery command (`recovery_command`).
   - Reload file removed only at the end of `restore`; a refused one (link, foreign, writable
     by others, corrupt) at once. `reload::sweep` at start removes `<state>/reload/*.toml`
     older than 1 day, whatever its pid (re-check minor: a dead pid's fresh file stays for its
     `--reload <pid>` recovery command; the dead-pid rule was removed, test updated).
   - `parse_cmdline` drops trailing empty arguments.
   - Tests added: pipeline / redirect / own-children group skipped (and counted), self-chdir
     records the shell's folder, probe reply + hang, wrong token / version / exit status refused,
     failing `keep_discarded` cancels, plain-window AI section reopens (`|| reloaded`), remote
     window lists its row, link / 0666 reload file refused and removed, file removed only after
     restore, sweep rules, `finish` frees the orchestrator lock before the launcher and names the
     way back.
   - Red proof (mutation, restored from backups): without `|| reloaded` (AI, remote), the
     early remove, the refused-file remove, the group check, the fd check, the shell cwd, the
     probe, drop-before-launch, the sweep rule, the trailing-empty pop, the `keep_discarded`
     error → each turned its test red (group and fd checks proven in separate runs).
9. Rule change (leader, "chạy lại các tiến trình cũ"): the one-process-group condition is
   dropped. Recorded when the foreground group's leader is a direct child of the tab's shell
   (`ppid == shell`, from `/proc/<pid>/stat`) and its own fd 0/1/2 are the tab's PTY;
   children in its group are fine. Test: `sh -c 'sleep 31; :'` (a parent keeping its child in
   its group, all on the PTY, like `npm run dev`) is recorded and typed again; `tail -f x |
   grep y`, `sleep 30 > log` and `sleep 30 2>err` are skipped (notice "3 commands not run
   again"). Red proof: the previous rule returned Skipped for a group of two (round-1 mutation
   output), so the new recorded assertion fails on it. `group_members` is now test-only.
   reload_tests 30/30, clippy `-D warnings` clean, fmt clean. Lib + remote_guard (620 s,
   loaded): remote_guard 11/11; lib 2141 passed, 8 failed — 7 timing tests green rerun alone,
   plus the master-failing `remote_ai_server_session_reads_no_local_account_state`. team_content
   left to the leader. `cargo clean` done.
8. Verify (round 1, machine heavily loaded: lib run 499 s instead of ~50 s): reload_tests
   30/30; lib `2145 passed; 4 failed` — blame cap, orch heavy wall limit, watchdog stall
   (green rerun alone) and `remote_ai_server_session_reads_no_local_account_state` (fails on
   master alone, under bisect per 02_tasks.md); remote_guard 11/11; desktop_cli, login_helper,
   statusline ok; `team_content` hung twice in `seeded_defects_fail_the_check` /
   `real_tree_passes_the_check` past the 1800 s run-heavy limit (no `assets/` change in this
   diff; passed in round 0, 295 s) — reported as hung, not rerun. fmt --check clean; clippy
   `-D warnings` clean; `cargo clean` of target-rl1 done.
6. Verify (round 0): `cargo test -p vr-ide` green except one different timing test per run under
   machine load (remote_file save / untitled save-as, remote_ai session flow), each green when
   rerun alone; remote_guard 11/11; `cargo fmt --check` clean; clippy `-D warnings` clean.
