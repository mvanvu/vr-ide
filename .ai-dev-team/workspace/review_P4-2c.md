# Review P4-2c (code + security) — CHANGES_REQUESTED

Scope: `git -C .claude/worktrees/p4-2c diff master...HEAD` (fc3886b). Spec Track T 9 / AC-T9, plan P4-S1 / P4-2c, D118-6, D125, notes 04_dev_P4-2c.md, qa-artifacts/P4-2c/m*.log.

## Findings

1. [major] crates/vr-ide/src/ai/plugin_installs.rs:207-218 (`notice`) and :62-68, :84, :112-146 (reason texts) — user-facing text outside i18n
   Scenario: the window language is `vi`; the account's installed_plugins.json is malformed → the notice is shown in English, and its reason ("is not valid JSON", "is too large", ...) is English too. The project's other notices go through `app.t` / `app.tf` (`crate::i18n`, en.toml + vi.toml).
   Fix: key `ai.plugin_install_unchecked` with `{who}`, `{file}`, `{reason}`, `{command}` in en.toml and vi.toml, sent with `app.tf`. Keep the reason as a small enum (`Unreadable | NotFile | TooLarge | NotJson | Shape | Marketplace`), each mapped to its own key (`ai.plugin_install_reason_*`), not a pre-formatted English string in `Found.problem`. Update `the_notice_names_the_account_and_the_uninstall_command` to check the keys and their placeholders.

2. [minor] crates/vr-ide/src/ai/plugin_installs.rs:199-202 — the uninstall command can name the wrong copy
   Scenario: installed_plugins.json has `ai-dev-team@ok` and `ai-dev-team@bad name` → `ok` is turned off and `bad name` causes the notice, but the notice says `claude plugin uninstall ai-dev-team@ok`: the copy that is already off, not the unchecked one. With 2+ keys it says bare `ai-dev-team`, which is ambiguous across marketplaces.
   Fix: when the problem is the marketplace name, give bare `ai-dev-team` (or `claude plugin list` first). Otherwise use the single key only when no other key could have been missed.

3. [minor] crates/vr-ide/src/ai/plugin_installs.rs:203-206 — default-account command leaves out the config folder
   Scenario: vr-ide runs with `CLAUDE_CONFIG_DIR=/x` (scanned folder `/x`), and the user's shell lacks that variable → the printed `claude plugin uninstall …` acts on `~/.claude`, not on the account that was reported.
   Fix: pass the default config dir as well whenever it differs from `$HOME/.claude`, and prefix `CLAUDE_CONFIG_DIR=<quoted>`.

4. [low] plugin_installs.rs:78-87 — the number of keys has no limit
   Scenario: a 1 MiB installed_plugins.json with about 40k valid `ai-dev-team@mN` keys → each one is copied into the session's `--settings` file (about 1.5 MiB) on every start. This is harmless to the allow-list (only `false` values under keys that match the regex, and no other key can be reached), but it has no bound.
   Fix: cap at, for example, 64 keys. Past the cap, record a problem (the notice) and write none of the extra keys.

5. [low] plugin_installs.rs:106-110 — open follows a symlink to a device
   `O_NONBLOCK|O_NOCTTY` plus `fstat` on the fd handle FIFOs, folders, size and TOCTOU correctly. But `open()` on a symlink to a character device still runs that device's open/close side effects before the `fstat` refuses it. Only someone who can already write the user's own `~/.claude` could plant such a link, so this crosses no trust boundary. Optional: `std::fs::metadata(path)?.is_file()` before `open` (keep the fd `fstat`). Do not use `O_NOFOLLOW`: a settings.json symlinked from a dotfiles repo is common and must still be read.

6. [minor] 04_dev_P4-2c.md — notes contradict the diff
   "Out-of-scope noticed" says the ai/history.rs doc was "not changed", and Files changed leaves history.rs out. The diff changes its module doc (history.rs:5-7), so the BASE-1 evidence ("diff = Files changed list") is wrong. Fix the notes.

## Judgement on the brief's points
- 1 Scan safety: regular file only, at most 1 MiB with `take(MAX+1)`, non-blocking, read-only flags, fstat on the fd (no TOCTOU). Nothing is created or written in the account folder (`the_scan_writes_nothing`, M7 red). The default account is `history::shared_dir`'s parent, i.e. `${CLAUDE_CONFIG_DIR:-$HOME/.claude}` (relative or empty counts as unset, SEC-38 strays dropped), not canonicalized. Hostile files cannot inject keys or touch `permissions`: only keys that match `ai-dev-team@[A-Za-z0-9][A-Za-z0-9._-]{0,127}` → `false`, filtered again in `plugins_off_value`. serde's recursion limit means no crash (M4 shows the panic path is covered). OK apart from items 4 and 5.
- 2 Merge: `prepare_claude` is the only claude writer, and statusLine and `permissions.allow` stay (test checks 3 keys). Away mode's `edit_settings` keeps other keys. Workers (orch/worker.rs) are untouched and stay `--setting-sources=`. OK.
- 3 Scope: early return for a remote window, a tool other than claude, or no snapshot. Every start scans with no cache, and the switch test passes through `switch::to_account`. "No scan without a snapshot" is right: with no vr-ide copy, turning the user's copy off would leave the session with no plugin at all, and USER-4 favours leaving it as it is. Tying the scan to `kind.plugin_dir()` also keeps any future SSH-place session out of it, because those get no snapshot.
- 4 Notice: once per account per window (`plugin_install_warned`; `default` is a reserved name, so the default account and a named one cannot share an entry). It carries no secrets and no file content, only fixed reasons, and the path goes through `shell_quote`. The i18n gap is item 1.
- 5 No init-event check for tabs: accepted. A PTY tab emits no stream-json init. `--plugin-dir` shadowing (P4-S1 (a)) is the main guarantee, and only strictly valid boolean entries are written, which addresses the schema-drop risk of P4-S1 (b). AC-T9's init-event and guarded-command proof stays with QC on a real claude.
- 6 LOCAL_STATE entry: justified (it follows the precedent of ai/history.rs, and its runtime check is the remote test, M6 red). The file takes no workspace paths, so no LOCAL_STATE_ENTRIES row is needed.
- 7 Red proofs: M1–M9 logs show the claimed tests FAILED/panicked. The `|| true|&& false` grep on the diff is empty. The full lib run had 2 failures in ai/team.rs cleanup lock tests, which this change does not touch; they passed when run alone. Leader: open a flake ticket.
- 8 USER-13: every decision (folder, files, keys, when to scan, what to write, when to warn) is made in code. USER-4: account files are only read, and the turn-off lives in vr-ide's own per-session file.

## Rule check P4-2c
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | `for_session`, `prepare_claude`; nothing asks the model or the user |
| USER-4 | pass | read-only open; `the_scan_writes_nothing` + byte/mtime checks; M7 |
| D125 | pass | fixtures under tempdir only; I did not read the real account stores either |
| AC-T9 (code side) | pass | tab + native leader tests; QC owns the real-claude init proof |
| AC-T11 | pass | `remote_ai_sessions_scan_no_local_plugin_installs`, M6 |
| BASE-1 | fail (minor) | item 6 |
| BASE-2 | pass | one settings file; workers unchanged |
| BASE-16 | pass | reuses `accounts::path_of`, `history_dirs`, `shell_quote`, `prepare_channel` |
| BASE-51 | pass | M1–M9 logs |
| i18n (project rule) | fail (major) | item 1 |
| SEC input at boundary | pass | size/type/shape/charset checks; items 4, 5 low |

## Files read
- crates/vr-ide/src/ai/plugin_installs.rs — read
- crates/vr-ide/src/ai/plugin_installs_tests.rs — read (scan, settings, notice tests; session harness skimmed)
- crates/vr-ide/src/ai/usage.rs — read (diff hunks)
- crates/vr-ide/src/ai/mod.rs — read (diff + start_run)
- crates/vr-ide/src/ai/history.rs — read (doc hunk + shared_dir/dirs)
- crates/vr-ide/src/ai/team_native_tests.rs — read
- crates/vr-ide/src/remote_ai_tests.rs — read
- crates/vr-ide/src/place_audit_tests.rs — read
