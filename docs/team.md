# Dev team

vr-ide carries its own copy of the dev team: a set of Claude Code agents and skills (leader,
developer, reviewer, QC, monitor) that plan, build, review and test a feature in your project. It
runs inside a normal AI session of vr-ide. No Claude plugin is installed or needed: vr-ide hands
the team to `claude` for that one session.

Contents: [Start the team](#start-the-team) · [Accounts](#accounts) ·
[Where the files live](#where-the-files-live) · [Remote windows](#remote-windows) ·
[Project state folder](#project-state-folder) · [Native orchestration](#native-orchestration) ·
[Security](#security) · [How rule changes flow](#how-rule-changes-flow) ·
[The old plugin](#the-old-plugin) · [Later phases](#later-phases)

## Start the team

- Palette: **AI: Start Team** (command `ai.start_team`).
- Slash command: `/team`, or `/team @account` to pick the account.

It needs the `claude` tool on your `PATH`; without it you get one notice and nothing starts. The
session opens in the workspace folder (vr-ide asks first when the workspace has several folders or none) and its first prompt is `/vr-team:dev-team`. The prompt is
sent only when the conversation is new: resuming or continuing a conversation does not send it
again. The commands are listed in [commands.md](commands.md) and [keymap.md](keymap.md); the
command has no key binding.

An ordinary `/ai claude` session is not changed: it does not get the team.

**Context clear.** A leader cannot type `/clear` itself. Like every claude session vr-ide starts in
a local window, it gets `VR_IDE_HANDOFF` (a file path); at a clean stop point (no agents running,
everything committed, the board updated) the leader writes its one-line resume prompt there, and
once the tab is idle and no native workers run, vr-ide types `/clear` and then that line (empty:
`Read .vr-team/workspace/02_tasks.md and continue the run from its hand-off line.`). The same
happens when claude's context indicator falls to `ai_auto_clear_context_left`: vr-ide first asks
the leader to write its hand-off. Details and settings: "Clearing a session's context" in the
README; **AI: Clear Context Now** (`shift+f6`) does it at once.

## Accounts

The team works on every account vr-ide manages for AI sessions. `/team @work` starts it on the
account `work`; when claude has named accounts, **AI: Start Team** asks which one to use (only
accounts of `claude` are listed).

When vr-ide switches the session to another account automatically (usage limit), the session
stays a team session: it keeps the team on the next account. The same holds after restoring
sessions at start and when you press Enter to restart an ended session. The first prompt is sent
only when a new conversation starts. If vr-ide knows the conversation (its id), it resumes that
conversation and sends nothing; the same for claude without named accounts, which continues the
folder's last conversation. If the conversation is not known (no saved id, or claude did not find
it), a new conversation starts and the first prompt is sent again.

## Where the files live

The team's files are embedded in the vr-ide binary. When a team session starts, vr-ide writes
them to:

```
<state_dir>/team/<hash>/vr-team
```

`<state_dir>` is vr-ide's state folder (`~/.local/state/vr-ide`, or `VR_IDE_STATE_DIR`) and
`<hash>` is derived from the content, so each vr-ide build has its own folder.

- The copy is read-only and is never edited in place. Before each start vr-ide checks it; a
  damaged or changed copy is moved aside and written again.
- Old copies are removed when vr-ide starts, but only those that no running session uses.
  Leftovers of a failed write (`.tmp-*`) and moved-aside copies (`*.bad-*`, after 7 days) go too.
- `<state_dir>/team/.lock` is a lock file that keeps two vr-ide processes from writing or
  cleaning at the same time. If it is held, the start says "try again in a moment".
- If the state folder is read-only or full, you get one notice, the team does not start, and
  ordinary sessions keep working.

A newer vr-ide build brings newer team content. A running team session keeps the copy it started
with; the next team session uses the new one.

## Remote windows

The team runs only in local windows. In a remote window `AI: Start Team`, `/team`, `Team: Show Board`
and `Team: Show Agent` are refused with a notice, like the other local-only AI commands. The
orchestrator never starts for a remote folder, and a window that becomes remote stops it.

## Project state folder

The team keeps its state in your project, in `.vr-team/`: profile, specs, plans, task board,
notes and reports.

Older versions used `.ai-dev-team/`. When a team session starts in a project that has only that
folder, it renames it to `.vr-team/` (with `git mv` for tracked files, so the renames show up in
your next commit; `local.md` and other ignored files move with it) and tells you in one line. If
both folders exist, nothing is moved: the team stops and asks which one to keep, and never merges
them. The `AI_DEV_TEAM_*` environment variables and the machine-wide folders under
`~/.local/state/ai-dev-team/` keep their names.

A project that has only the old `.ai-dev-team/` folder (not renamed yet) can still be read: the
Board tab shows its board, read-only, while `.vr-team/` does not exist.

What is ignored by git:

- `.vr-team/.gitignore` gets `workspace/board-*.json` (the board data) and `/orchestrator.lock`.
- `.claude/worktrees/` (the task worktrees) is added to the repository's `info/exclude`.

vr-ide adds these lines itself when a board is created and they are missing. The rest of
`.vr-team/` (specs, plans, the rendered `02_tasks*.md`, reports) is meant to be committed.

## Native orchestration

Phase 2: vr-ide does in code what the leader agent did by following prose. The agents keep the
judgement (spec, plan, briefs, verdicts, questions); vr-ide keeps the state and the git work.

What vr-ide does:

- **Board.** The source of truth is `.vr-team/workspace/board-<feature>.json`; `02_tasks*.md` is
  rendered from it after every change, with a header line holding the revision and a hash. If
  the markdown was edited by hand after the last render, the markdown wins: vr-ide imports it
  again (runtime fields are kept by task ID) and never overwrites it. While tasks are in progress
  that automatic import is refused with a notice and the markdown is left as it is; **Team:
  Import Board** (`team.import_board`, `ctrl+f11`) imports it anyway, and also while tasks run
  (runtime fields are kept by task ID). It works from the Board view too, only in the vr-ide
  that runs the team (a second vr-ide on the repo refuses with one notice) and not in a remote
  window. A markdown that does not parse is refused with one notice and left alone.
- **Ready set.** `next_ready` returns only tasks whose dependencies are done, whose files do not
  overlap a running task, within the agent limits, and security tasks only once the threat model
  exists.
- **Git.** Each task gets a worktree under `.claude/worktrees/<id>` on a branch `team/<id>`.
  Commits contain only the files the task names. A merge is built in a persistent integration
  worktree (`.claude/worktrees/_integration`), runs the guard and the post-merge tests, and only
  then moves master with `merge --ff-only`. A conflict or a failing gate leaves master
  unchanged and puts the task in `fix`. A task needs an APPROVED review on its current commit
  (plus QC_PASS, except light tasks) to merge.
- **Heavy commands.** They use the same lock files and slots as `run-heavy.sh` (and the same
  `AI_DEV_TEAM_SLOTS`, `AI_DEV_TEAM_LOCK*` and `AI_DEV_TEAM_TIMEOUT` settings), so a script and
  vr-ide never run too many at once. A run returns a handle at once and the agent polls it.
  Exit 75 means no slot or too little disk, 124 means the wall limit.
- **Watchdog.** Every child runs in its own process group and dies with vr-ide; a child that
  stays silent too long is stopped and shown as stalled (in the Agent tab and the heavy status).
- **Workers.** A task's developer, reviewer or QC runs as a headless `claude -p` worker in the
  task worktree. Each worker gets a fixed list of tools from vr-ide: report and heavy-run tools,
  `ask_leader`, `cargo check` / `cargo fmt` on the task's crates and a few read-only `git`
  forms. Nothing from your own settings, hooks or plugins is loaded into a worker.
- **Account switch.** When any worker hits a usage limit, scheduling pauses, every worker on
  that account is stopped and resumed by its session id on the next account with room (one lock
  is held per account in use, shared by the workers on it, never a second one). With no account
  free, workers wait paused for the earliest reset. A worker that keeps hitting limits is stopped
  after a few switches in a short time and stays paused with a notice. The leader tab is not touched: its own switch handles its limit.
- **After a restart.** Tasks left running by a closed or crashed vr-ide are set to paused; the
  Board and Agent tabs come back (only the tab kind and the task ID are saved).

### When it is on

Native mode is Linux only (it uses `/proc` and socket peer credentials); elsewhere the team runs
the prose path. It needs a local window whose first folder has a `.vr-team/` folder. vr-ide then holds
`.vr-team/orchestrator.lock` for as long as it runs, starts its control socket, and gives each
new team leader session the tools (`AI_DEV_TEAM_NATIVE=1` and an MCP config for that session).
In this mode the team guard refuses the leader's Edit/Write on the board files vr-ide owns (a board
markdown with no board JSON beside it yet stays writable).

Otherwise the team runs the prose path described above, unchanged:

- A second vr-ide on the same repo does not get the lock. Its Board tab is read-only, its team
  leaders start without the tools, and it says so once ("another vr-ide runs this repo's team").
- A window without a `.vr-team/` folder, or whose socket could not start, also starts leaders
  without the tools, with one notice.
- A remote (SSH) window is refused, as above.
- A plain `claude` session, or one started by an older vr-ide, uses the prose path too.

### Tabs and commands

- **Board tab.** `Team: Show Board` (palette, `team.board`) shows the board of the first folder
  in the AI panel: ID, task, owner, status and rounds, coloured by status, a one-line summary
  and a question line: "No pending question", or the question the leader asked with `ask_user`.
  It is read-only and refreshes by itself.
  `up`/`down`, `pageup`/`pagedown`, `home`/`end` scroll; `esc` closes it; a click on the tab bar
  goes back to the sessions. While a question is open, `a` (or the palette command **Team:
  Answer Question**, `team.answer`) asks for the answer; it goes only to the session that asked.
- **Agent tab.** `Team: Show Agent` (palette, `team.agent`), or `enter` on the Board, opens a
  worker's stream (role, task, model, state, the last events, cost). `left`/`right` or `tab`
  switch worker; `up`/`down`, page keys, `home`/`end` scroll (`end` follows the newest event);
  `esc` closes the pane, `esc` again closes the Board.

`Team: Show Board`, `Team: Show Agent` and `Team: Answer Question` have no key binding; `Team: Import Board` has `ctrl+f11`. vr-ide also shows a notice when a worker stopped answering and was stopped (the Agent tab shows it) and for other orchestrator events. All text from workers is cleaned of control characters before
it is shown.

## Security

- The control channel is a Unix socket in `$XDG_RUNTIME_DIR/vr-ide` (else under the state
  folder), in a `0700` folder, with a `0600` socket. Each leader and worker session has its own
  256-bit token. vr-ide also reads the peer's credentials and walks its parent processes: a
  worker's tree can only act as that worker, and a leader token used from any other tree is
  refused.
- Workers cannot merge, commit for others, change the board or start workers. `merge_task`,
  `commit_task`, `start_task` and the other lifecycle tools belong to the leader role only.
- The guard denies Edit/Write to `.claude/settings*.json`, and workers have no way to write one. A worker runs in its worktree, loads no settings file
  (`--setting-sources=` is empty) and gets its permissions only from the JSON vr-ide writes.
- The guard's Bash checks are lexical and best-effort for interactive sessions and subagents: a
  crafted glob or expansion may slip past them. The enforced boundary for workers is the fixed
  allowlist and the worktree as working folder. Workers may run `cargo check`, which runs build
  scripts from the worktree as you; do not run the team on code you do not trust.

## How rule changes flow

The team's rules live in the vr-ide repository under `assets/team/` (see
`assets/team/CHANGES.md`). A running session never sees a change: it reads its own copy.

When you turn monitoring on (`/vr-team:monitor on`; it is off by default), the team's monitor can propose a rule change. It commits the change to a
branch named `team-rules/<date>-<slug>` in the vr-ide repository and adds a row to
`assets/team/CHANGES.md`. It never merges. You review the branch, merge it yourself and rebuild
vr-ide; the next team session then uses the new rules. When the project being watched is not the
vr-ide repository, the monitor writes a proposal file under
`~/.local/state/ai-dev-team/proposals/` instead.

## The old plugin

Earlier the team was the Claude plugin `ai-dev-team`. If you still have it installed, remove it:
both would load, which doubles skills and hooks. vr-ide does not detect it. The plugin will be
removed for the maintainer's accounts once this phase is complete; for your own accounts, remove
it from each Claude account that has it enabled.

## Later phases

- Phase 3: a native monitor.

Until then the monitor runs as described above.
