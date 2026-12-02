# Threat model: ai-dev-team built into vr-ide — phase 1 (D100, D101)

Spec: 01_spec-team.md. Review: review_plan-team.md. Claude Code 2.1.332. IDs continue as SEC-T1.. (team feature); existing rules cited by their own IDs (SEC-8, SEC-16, SEC-18, SEC-31).

## Scope and attacker
- In scope: other local users; a partial or interrupted write; two vr-ide processes (same or different builds) writing at once; accidental edits of the copy by an agent or a tool; a vr-ide upgrade while team sessions run; a stale or missing copy under a live session; the plugin removal while this orchestration session depends on the plugin.
- Out of scope: a hostile process running as the same uid (it can already edit `~/.claude`, the binary, or the shell profile). Integrity checks exist to catch accidents and partial writes, not to resist a same-uid attacker. Hence the TOCTOU window between the check at start and Claude reading a file later is accepted.
- No public flow, no network: the automated-abuse section is n/a.

## Assets
- A1 The team content Claude executes: `hooks/hooks.json`, `hooks/leader-guard.py` (runs on every Edit/Write/Bash/Agent call of a team session), scripts in `skills/project-profiling/references/` (run as `$TEAM_BIN/...`), agent and skill text (instructions the model follows).
- A2 The user's projects and the `.ai-dev-team/` state the team works in.
- A3 The account folders (credentials, history) — SEC-16.
- A4 A working team for the user on return (availability, D101 removal).

## Trust boundaries & data flows
- F1 Build: `assets/team/vr-team/**` → `build.rs` manifest (path, mode, bytes, hash) → vr-ide binary.
- F2 Write-out: binary → `<state>/team/<hash>/vr-team/` (filesystem, shared with every same-uid process).
- F3 Launch: vr-ide → `claude` argv (`--settings`, `--plugin-dir <path>`, tool args, resume words, first prompt).
- F4 Persist: AI panel → session file `[ai]` → restore / switch / restart.
- F5 Run: Claude → hook and script processes reading the copy.
- F6 Removal: the leader → `claude plugin uninstall` in each Claude config.

## Threats
| Flow | Threat | Category | Likelihood | Impact | Mitigation → task |
|---|---|---|---|---|---|
| F2 | Symlink planted at `<state>/team`, `<hash>` or a file inside → vr-ide writes through it or Claude loads content from elsewhere | T | L | H | SEC-T1, SEC-T2 → T3 |
| F2 | State or team dir writable by group/others → another user swaps the hook | T/E | L | H | SEC-T2 → T3 |
| F2 | Relative state dir (`./.vr-ide` fallback) → executable hook written into the workspace | T | L | M | SEC-T2 → T3 |
| F2 | Partial copy after crash/full disk → hook missing → every tool call blocked (exit 2) or half a skill set | D | M | H | SEC-T4, SEC-T5 → T3 |
| F2 | Two builds share one version dir and rewrite it under each other's live sessions | T/D | H | H | SEC-T3 → T3 |
| F2 | Two processes write the same hash dir at once | D | M | M | SEC-T5 → T3 |
| F2 | Extra file dropped in the copy (agent, skill, hooks.json) is loaded by Claude | T/E | L | H | SEC-T4 → T3 |
| F2/F5 | An agent or python edits the copy (`$TEAM_BIN` fix, `__pycache__`) → silent rule drift or false tamper on every start | T | M | M | SEC-T6, SEC-T16 → T3 |
| F2 | Cleanup deletes a dir a live session uses → its hook file vanishes → every tool call blocked | D | M | H | SEC-T7 → T3 |
| F3 | Path or flag injected through settings or the session file | T/E | L | H | SEC-T8, SEC-T9 → T4a, T4b |
| F3 | Ordinary session gets the team plugin (guard blocks its edits) | D | L | M | SEC-T10 → T4a |
| F3 | First prompt re-sent into a resumed conversation | T | M | L | SEC-T11 → T4b |
| F3 | No `claude` tool, or another program named so, gets the flag | E | L | M | SEC-T12 → T4a |
| F5 | Guard inactive or doubled with the old plugin | T | M | M | SEC-T13 → T1a, T6 |
| A3 | vr-ide opens account folders to detect the old plugin | I | L | M | SEC-T14 → T3, T4a |
| F6 | Removal breaks this session or leaves the user without a team | D | M | H | SEC-T15 → T7 |
| F1 | Imported rules drift from the live source / monitor merges unapproved rule changes | T | M | M | SEC-T17, SEC-T18 → T1a, T1b, T6 |

## Security requirements for implementation

- **SEC-T1 — no-follow walk.** Every create, open, chmod, rename and delete under `<state>/team` goes through fds: open `<state>` once, then `openat` with `O_NOFOLLOW` (`O_DIRECTORY` for dirs), `fstatat(AT_SYMLINK_NOFOLLOW)`, `renameat`, `unlinkat`. No path-based call follows a link below `<state>`.
  Stops: a symlink at `team`, `<hash>`, `vr-team` or any file redirecting writes or reads.
  Proof: unit tests in `team.rs` — a symlink in place of each of the four levels (pointing at a temp dir holding a marker file) → refused with one notice, the marker is unchanged, nothing written outside the temp state dir. Grep check: no `std::fs::` path call in `team.rs` below the state-root open.

- **SEC-T2 — owner and permission checks of the roots.** `<state>` must be absolute, not a symlink, owned by the effective uid, `mode & 0o022 == 0`. `<state>/team` is created 0700 and must satisfy the same check before every use. Otherwise: refuse, the team does not start, one notice; ordinary sessions unaffected.
  Stops: another user swapping the copy; a hook written into a workspace via a relative state dir.
  Proof: tests — `VR_IDE_STATE_DIR` relative → refused; team dir 0770 → refused; team dir chowned to another uid is not testable unprivileged → test the decision function with a fake `stat` (uid mismatch → refused). QC: `stat -c '%a %U' <state>/team` shows 700 and the user.

- **SEC-T3 — content-hash dir, never rewritten in place.** The copy lives at `<state>/team/<h>/vr-team`, `<h>` = first 16 hex chars of SHA-256 over the build manifest (sorted entries of path, mode, length, bytes), computed in `build.rs`. A dir that verifies is used as is; a dir that fails is renamed aside to `<state>/team/.bad-<h>-<pid>-<n>` (atomically, `renameat`) and a fresh copy is installed by SEC-T5. A file inside an existing `<h>` dir is never written, truncated or chmod'ed back.
  Stops: two builds (version fixed at `0.1.0`) fighting over one dir; a rewrite under a live session.
  Proof: test — two manifests with different content → two different dirs; tamper one byte in a verified dir while holding an open fd on the old file → after `ensure`, the old inode is unchanged under `.bad-*` and a new `<h>` dir verifies. Test that `build.rs` hash changes when one byte or one mode of the tree changes.

- **SEC-T4 — exact file set and content.** Verification compares the written tree to the embedded manifest: the same set of entries (no extra, no missing; only regular files and dirs), each file's bytes equal to the embedded bytes, each mode equal to the manifest mode, each entry owned by the uid. Any difference → SEC-T3 aside + rewrite. The single exception is the entry list fixed by SEC-T16.
  Stops: a planted agent, skill or `hooks.json`; a partial copy; a file swapped for a FIFO or device.
  Proof: tests — one each for an extra file in `agents/`, an extra `hooks/hooks.json` under a sub-dir, a missing script, a changed byte, a changed mode, a FIFO in place of a file → each leads to aside + fresh copy that verifies. Cost: a full compare of ~1.2 MB per team start is acceptable (spec non-functional: write once, check on later starts).

- **SEC-T5 — safe concurrent and interrupted writes.** A new copy is written into a unique temp dir `<state>/team/.tmp-<pid>-<random>` (0700), files written and `fsync`ed, modes set, then the temp is verified by SEC-T4 and `renameat` to `<h>`. When the rename fails with `EEXIST`/`ENOTEMPTY`, another process won: verify its `<h>`; if valid, use it and delete the own temp; if invalid, move it aside once and retry once, then refuse with one notice. A write error (read-only or full disk) removes the temp, shows one notice, does not start the team, and does not affect ordinary sessions. Stale `.tmp-*` dirs whose pid is not alive are removed at start (SEC-T7 rules).
  Stops: a half-written dir under the final name; a race between two windows.
  Proof: tests — two threads calling `ensure` on one state dir → both return the same verified path, one temp left at most during the run and none after; injected write failure (a file in place of the temp dir, or a read-only state dir) → `Err`, no `<h>` dir, one notice; ordinary session start still succeeds in the same test app.

- **SEC-T6 — read-only copy.** After the write: files 0400, files with the manifest's exec bit 0500, dirs 0500 (the temp dir is made read-only bottom-up just before the rename). The exec set comes from the build manifest (the git `100755` set: `run-heavy.sh`, `rule-checks.sh`, `monitor-integrate.sh`, `monitor-scan.py`, `golden-diff.py` at import time), never from the disk at run time.
  Stops: an agent's Edit/`sed -i` silently changing a rule or script in `$TEAM_BIN`; python writing `__pycache__` into the copy; a script losing or gaining an exec bit.
  Proof: test — modes of every written entry equal the manifest's; QC — `find <copy> -perm /0222` prints nothing, `$TEAM_BIN/run-heavy.sh --status` runs (AC-T5); `printf x >> <copy>/agents/qc.md` fails with permission denied.

- **SEC-T7 — old-dir cleanup only at start and only for unused dirs.** Only at vr-ide start, never while it runs, vr-ide may remove `<h>` dirs, `.bad-*` and `.tmp-*` dirs under `<state>/team`, and only when the dir is not the current `<h>` and no process of the same uid has it in its `/proc/<pid>/cmdline` as the value after `--plugin-dir` (for `.tmp-*`: its pid is not alive). A `/proc` entry that cannot be read counts as "in use". Removal is fd-based (SEC-T1): `fchmod` u+w bottom-up, then `unlinkat`. Never removes anything outside `<state>/team`.
  Stops: deleting the hook under a live session (its every tool call would be blocked by the exit-2 hook error); unbounded growth of per-build dirs.
  Proof: tests with an injected process list — a dir named by a live cmdline is kept, an unnamed old dir is removed, the current one is kept, an unreadable entry keeps everything; a symlink placed as `<state>/team/<old>` pointing at a temp dir → the link is removed, the target untouched. QC: start a team session from build A, start build B, restart B → A's dir still present while A's session runs; gone after it exits and B restarts.

- **SEC-T8 — the path in argv comes only from `ensure`.** `--plugin-dir` and the path are two separate argv elements, spliced before the tool's own arguments next to `--settings` (SEC-22 style), with no shell (SEC-8). The path is the one `team::ensure` just verified, on every start (new, restart, switch, restore). It is never read from settings, the environment, or the session file.
  Stops: a session file or setting pointing Claude at another plugin dir; argument splitting.
  Proof: fake-claude argv replay (T4b): new, Enter-restart, fresh restart, switch and restore each show exactly one `--plugin-dir <current copy>` pair; a session file hand-edited to hold a path field → ignored, argv still names the current copy.

- **SEC-T9 — the session file stores only the kind.** `AiSession` gains `kind` (a string, `#[serde(default)]`, empty = ordinary, `"team"` = team). No path, hash, flag or prompt is stored (SEC-8, SEC-18). An unknown value loads as an ordinary session (no flag).
  Stops: a command line persisted in the session file; a tampered file granting extra arguments.
  Proof: snapshot test of a saved session file with a team tab (only `kind = "team"` added); load tests for an old file without `kind` (ordinary), `kind = "x"` (ordinary, no `--plugin-dir`).

- **SEC-T10 — ordinary sessions unchanged.** A session started by any other command than "AI: Start Team", or restored with an empty `kind`, never gets `--plugin-dir` or the first prompt.
  Stops: the guard blocking edits in non-team sessions.
  Proof: AC-T7 argv tests for `/ai` new, continue, resume, switch and restore of an ordinary tab.

- **SEC-T11 — first prompt only on a new conversation.** (D106: a `--continue` restore is a resume and gets no prompt.) `/vr-team:dev-team` is added as the last argv word only when the start is `StartMode::New` of a team session (the initial start, a fresh restart, and a restore or switch that falls back to New because no usable id is known). A start by id (`Start::Id`, `--resume <id>`) or a continue start never carries it.
  Stops: the skill prompt injected again into a resumed team conversation; a team tab left without the skill loaded (guard inactive) after a fallback to a new conversation.
  Proof: argv replay — initial start ends with the prompt; restore and switch with a known id end with `--resume <id>` and no prompt; restore without an id ends with the prompt.

- **SEC-T12 — missing or foreign `claude` tool.** Start Team uses the `ai_tools` entry named `claude` only, resolved by the existing rules (absolute `PATH` entries, SEC-8). When there is none, or it is not on `PATH`, Start Team shows one notice and starts nothing. Codex and other tools never get `--plugin-dir`.
  Stops: the flag passed to an unrelated program; a silent no-op.
  Proof: tests — settings without a `claude` entry → one notice, no session; `claude` not on `PATH` → one notice; no code path adds the flag for a tool whose name is not `claude` (unit test over `start_program` with a codex tool and `kind = "team"` → no flag).

- **SEC-T13 — guard behaviour in team sessions.** The imported `leader-guard.py` keeps its activation rule: it acts only in a session whose transcript shows a real load of the dev-team skill, recognised under the new name (`vr-team:dev-team`, typed `/vr-team:dev-team`). Its denials say `vr-team guard`. It keeps `.ai-dev-team/` and `.claude/` writable (B2: state dir name unchanged). The old plugin's guard does not match `vr-team:dev-team`, so it stays inactive in vr-team runs; the two guards never both act on one run.
  Stops: a team run without its guard; double denials or a guard acting in the wrong session; QC unable to tell which guard denied.
  Proof: `assets/team/check.py` guard tests (ported §7–11, run from `cargo test --test team_content`) with `vr-team:` transcripts: inactive before the skill load, a guarded leader Edit denied after it, agent calls allowed, message starts with `vr-team guard`. T6 (real claude): AC-T1 denial text shows `vr-team guard`.

- **SEC-T14 — no account-folder reads (SEC-16).** Nothing in this feature opens, lists or stats anything inside an account folder (`<state>/accounts/*`, `~/.claude`). vr-ide does not detect the old plugin; that detection, if added, lives in the team's Phase 0 (it runs as Claude, which reads its own config).
  Stops: widening the SEC-16 exception.
  Proof: grep check — `team.rs` and the T4 changes reference no `accounts` path or `CLAUDE_CONFIG_DIR` other than the existing `spawn::account_env` call; review confirms.

- **SEC-T15 — removal preconditions and rollback (D101, task T7).** The leader runs `claude plugin uninstall` for `ai-dev-team@mvanvu` only when all of these hold, and records each with its evidence in the board notes before running anything:
  1. P1 passed review, QC (T6) and the final review.
  2. `scripts/install.sh` has been run and the installed binary embeds the P1 copy (its `<h>` equals the one a debug build of the merged tree reports).
  3. A team session started by "AI: Start Team" from the installed binary passed AC-T1 on a scratch repo.
  4. SEC-T17 drift check is empty or ported.
  5. Whether uninstall deletes an in-use cache dir is known: tested on a scratch `CLAUDE_CONFIG_DIR` or read from the Claude docs. If it does or it is unknown, the uninstall is the session's last action.
  6. The exact command per config (`CLAUDE_CONFIG_DIR=<dir> claude plugin uninstall ai-dev-team@mvanvu`) and the rollback (`claude plugin install ai-dev-team@mvanvu` per config) are written first.
  Configs: `accounts/mvanvu`, `accounts/vufixecom` (D101); `~/.claude` also has the plugin enabled — included only by a logged decision. The source repo /home/rainy/DEV/ai-dev-team is kept. After removal, AC-T1 is re-run in a new team session from vr-ide.
  Stops: this session's hooks and scripts vanishing mid-run (every tool call blocked); the user returning to no working team; an unrecoverable removal.
  Proof: board notes carry items 1–6 with output; QC checks `installed_plugins.json` of each removed config no longer lists the plugin and the re-run AC-T1 evidence.

- **SEC-T16 — whether claude writes into a `--plugin-dir` folder.** Before the SEC-T4 rule is final, T3 runs a real `claude --plugin-dir <copy>` session (scratch repo, `-p` with a trivial prompt is enough) and lists the copy before and after. If Claude adds entries (as the cache dirs get `.in_use/`), exactly those names are added to a fixed allow list that SEC-T4 ignores and SEC-T7 does not count as content; nothing else is allowed. If it writes nothing, the list stays empty.
  Stops: every team start flagging its own copy as tampered and replacing it; a too-loose ignore rule.
  Proof: dev notes of T3 show the before/after listing; a test pins the allow list.

- **SEC-T17 — import provenance.** `assets/team/IMPORT` holds the source commit of the import (not embedded). Before T6 sign-off and T7, `git -C /home/rainy/DEV/ai-dev-team log <commit>..HEAD` is empty or each commit is ported (noted per commit).
  Stops: the embedded rules silently forking from the rules this run keeps changing.
  Proof: QC records the command and its output.

- **SEC-T18 — monitor in P1 never applies rule changes.** The P1 monitor commits rule changes only to a `team-rules/*` branch of the vr-ide repo, never to the main branch, never merges or rebases into it, and never writes the written copy. Applying a change = the user merges and rebuilds (D100 approval). The guard's monitor rule (MON-1) keeps the watched project untouched.
  Stops: unapproved rule changes reaching the team; monitor commits colliding with the team's tasks on the main branch.
  Proof: guard test in `check.py` — a monitor `git merge`/`git push` to the main branch or a write under the copy is denied; T1b review of `monitor-integrate.sh`.
