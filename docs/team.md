# Dev team

The dev team is the ai-dev-team Claude Code plugin: a set of agents and skills (leader,
developer, reviewer, QC) that plan, build, review and test a feature in your project. It runs
inside a normal AI session of vr-ide. Nothing needs to be installed: vr-ide fetches the plugin
from its repository and hands a read-only snapshot of it to `claude` for each local session. The
monitor is vr-ide's own and is not part of the plugin.

Contents: [Start the team](#start-the-team) · [Accounts](#accounts) ·
[Getting the plugin](#getting-the-plugin) · [Where the files live](#where-the-files-live) ·
[Offline](#offline) · [SSH places](#ssh-places) ·
[Project state folder](#project-state-folder) · [Native orchestration](#native-orchestration) ·
[Security](#security) · [How rule changes flow](#how-rule-changes-flow) ·
[An installed copy of the plugin](#an-installed-copy-of-the-plugin) · [Later phases](#later-phases)

## Start the team

- Palette: **AI: Start Team** (command `ai.start_team`).
- Slash command: `/team`, or `/team @account` to pick the account.

It needs the `claude` tool on your `PATH`; without it you get one notice and nothing starts. The
session opens in the workspace folder (vr-ide asks first when the workspace has several folders or none) and its first prompt is `/ai-dev-team:dev-team`. The prompt is
sent only when the conversation is new: resuming or continuing a conversation does not send it
again. The commands are listed in [commands.md](commands.md) and [keymap.md](keymap.md); the
command has no key binding.

An ordinary `/ai claude` session also gets the plugin snapshot, but no first prompt; the plugin's
guard and hooks act only in a team leader or worker session.

**Context clear.** A leader cannot type `/clear` itself. Like every claude session vr-ide starts in
a local window, it gets `VR_IDE_HANDOFF` (a file path); at a clean stop point (no agents running,
everything committed, the board updated) the leader writes its one-line resume prompt there, and
once the tab is idle and no native workers run, vr-ide types `/clear` and then that line (empty:
`Read .ai-dev-team/workspace/02_tasks.md and continue the run from its hand-off line.`). The same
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

## Getting the plugin

Every `claude` session vr-ide starts in a local window gets the plugin; `codex` and the other AI
tools do not. The plugin comes from a clone vr-ide keeps itself (`<state_dir>/team/src`), made
from the `[team]` settings:

- `team.plugin_repo`: an `https://` address without credentials, or an absolute local path
  (for work on the plugin). Default `https://github.com/mvanvu/ai-dev-team`.
- `team.plugin_branch`: the branch followed. Default `master`.

How it is pulled:

- The first clone happens when vr-ide starts or when the first session needs it. A session that
  needs it and finds no clone waits up to 20 seconds for it (the same limit applies to every
  clone and fetch).
- After that vr-ide fetches in the background at start and then at most once every 5 minutes.
  The start of an ordinary session also starts a fetch when one is due, but never waits for it.
  A team tab's restart, account switch or reopening uses its pinned commit and never fetches.
- A fetched commit is used by the sessions started after it was taken, and vr-ide says so in
  one line. A session that is already running keeps what it has.
- The branch is followed fast-forward only. If the remote branch was rewritten, the new history
  is refused with one notice and the last good commit stays.
- Changing `team.plugin_repo` or `team.plugin_branch` makes vr-ide clone the new source at the
  next download. Snapshots of earlier commits stay on disk, and a commit a team run pinned stays
  usable. Until the new clone exists no snapshot is handed out, not even an old one: a new
  session waits up to 20 seconds for it and, if it fails, starts without the plugin (a team start
  says ai-dev-team is not available).
- A clone with damaged objects is downloaded again at the next due fetch. Meanwhile sessions keep
  the verified snapshot they have; a snapshot that would have to be written from the damaged clone
  is not handed out.
- Your own git configuration (URL rewrites, credential helpers, hooks) is not used for these
  downloads.

**Verified snapshots.** Each commit vr-ide uses is exported once to `<state_dir>/team/snap/<commit>`
and checked against git's own listing of that commit: the exact set of files, every file's bytes
and hash, read-only modes, your user as the owner, and no symlink anywhere. This check runs again
each time the snapshot is handed to a session. A snapshot that does not match is moved aside and
exported again (one notice); a symlink or a foreign owner is refused and never moved. A commit that
contains a symlink or a submodule, or is larger than 256 MiB, is refused with one notice and the
last good snapshot stays.

**Pinned per run.** "AI: Start Team" starts a team run, and the run pins the commit of the snapshot
it started with. The pin is a small file, `<state_dir>/team/runs/<run id>`, and the team tab keeps
only the run id in the saved session. The leader, every worker, and every restart, account switch
or reopening of the team tab use the pinned commit, even when a newer one was fetched meanwhile; the
newer commit goes to the next run. If the pinned snapshot was removed it is exported again from the
clone. If the pinned commit can no longer be used, the tab does not start on another commit: you
get one notice and nothing starts. If the run's file is lost, the tab starts a new run on the
current snapshot and says so. The file is removed when the team tab is closed. An ordinary `claude`
session is not pinned: each start takes the current snapshot.

## Where the files live

vr-ide keeps the clone of the plugin repository and exports each commit it uses to a read-only
snapshot:

```
<state_dir>/team/src             the clone (fast-forward only)
<state_dir>/team/snap/<commit>   one snapshot per commit, passed as --plugin-dir
```

`<state_dir>` is vr-ide's state folder (`~/.local/state/vr-ide`, or `VR_IDE_STATE_DIR`).

- A snapshot is read-only and is never edited in place. Before each start vr-ide checks it
  against the commit; a damaged or changed snapshot is moved aside and exported again.
- A team run keeps the snapshot it started with for the leader and every worker; a newer commit
  is used by the next run.
- Old snapshots are removed when vr-ide starts, but only those that no running session uses, that
  no team run's file pins and that are not the branch's current commit. Copies written by older
  vr-ide builds straight under `<state_dir>/team` are removed the same way.
- `<state_dir>/team/.lock` is a lock file that keeps two vr-ide processes from exporting or
  cleaning at the same time. If it is held, the start says "try again in a moment".
- If the state folder is read-only or full, you get one notice, the team does not start, and
  ordinary sessions keep working.

## Offline

A missing network never blocks a session while the clone matches the settings (a changed
`team.plugin_repo` or `team.plugin_branch` is the exception: see
[Getting the plugin](#getting-the-plugin)):

- When a fetch fails (offline, timeout, a refused or rewritten branch), sessions keep using the
  last good snapshot and you get one notice naming the commit in use. The same failure is not
  announced again while it lasts, so an hour offline gives one notice. vr-ide tries again at the
  next due fetch, 5 minutes after the last attempt.
- Before the very first clone there is nothing to fall back on. An ordinary `claude` session then
  starts without the plugin, with one notice ("this session starts without the plugin"). The team
  does not start: you get "AI team: not started: ai-dev-team is not available" with the reason.
  A failed first clone is tried again only after 5 minutes. A session started while that clone is
  still running waits for it, up to 20 seconds; once the attempt has ended, a session started
  before the next try does not wait and gets the same answer at once.
- The snapshots and the clone are on disk, so once one clone has succeeded every later start works
  offline.

## SSH places

The team runs only for local folders. While an SSH place is the active place (its file, terminal
tab, AI session or explorer section), `AI: Start Team`, `/team`, `Team: Show Board` and
`Team: Show Agent` are refused with a notice, like the other local-only AI commands. The local
place and the local team are unaffected: a window that connects to a server stays a local window,
so a team that runs for its local folders keeps running. The orchestrator never starts for a
server folder.

**SSH sessions have no plugin.** The snapshot is a path on this computer, so a session in a remote
(SSH) window never gets `--plugin-dir`, and no download or check of the plugin is made for it.
Your sessions on the server run as they would without vr-ide's plugin.

## Project state folder

The team keeps its state in your project, in `.ai-dev-team/` (the ai-dev-team plugin's own
folder): profile, specs, plans, task board, notes and reports.

Earlier vr-ide versions kept it in a folder of their own. When **AI: Start Team** starts in a
project that has only that older folder, vr-ide moves it to `.ai-dev-team/` before the leader
starts, once, and tells you in one line (only a new team start does this; restarting, switching
account or restoring an existing team tab never moves it):

- Files git tracks are moved with `git mv` and committed at once as "Move team state to
  .ai-dev-team". The commit names only the moved files; anything else you have staged or changed
  (inside the folder too) stays as it was, at its new path. `local.md` and other ignored or
  untracked files move with the folder. The commit only renames files already committed, so
  your commit hooks do not run for it; it is signed when your repo signs commits. If HEAD moves
  while the folder is being moved (you commit at the same moment), nothing is committed, the
  folder stays where it was, and the next team start tries again.
- A folder that is staged but was never committed is moved with `git mv` and left staged, with
  no commit.
- A folder git does not track is renamed.
- Nothing moves while a team run of that folder is active (a team tab of this window still
  running, or an older vr-ide holding the folder's `orchestrator.lock`); the next team start
  tries again.
- If both folders exist, nothing is moved and vr-ide says so once; the team uses `.ai-dev-team/`
  and never merges them.
- An older folder that is a symlink is never followed or moved; an SSH workspace is never
  migrated.

The `AI_DEV_TEAM_*` environment variables and the machine-wide folders under
`~/.local/state/ai-dev-team/` keep their names. Until the move, the Board tab shows the older
folder's board, read-only, while `.ai-dev-team/` does not exist.

What is ignored by git:

- `.ai-dev-team/.gitignore` gets `workspace/board-*.json` (the board data) and `/orchestrator.lock`.
- `.claude/worktrees/` (the task worktrees) is added to the repository's `info/exclude`.

vr-ide adds these lines itself when a board is created and they are missing. The rest of
`.ai-dev-team/` (specs, plans, the rendered `02_tasks*.md`, reports) is meant to be committed.

## Native orchestration

Phase 2: vr-ide does in code what the leader agent did by following prose. The agents keep the
judgement (spec, plan, briefs, verdicts, questions); vr-ide keeps the state and the git work.

What vr-ide does:

- **Board.** The source of truth is `.ai-dev-team/workspace/board-<feature>.json`; `02_tasks*.md` is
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
the prose path. It needs a local window whose first folder has a `.ai-dev-team/` folder. vr-ide then holds
`.ai-dev-team/orchestrator.lock` for as long as it runs, starts its control socket, and gives each
new team leader session the tools (`AI_DEV_TEAM_NATIVE=1` and an MCP config for that session).
In this mode the team guard refuses the leader's Edit/Write on the board files vr-ide owns (a board
markdown with no board JSON beside it yet stays writable).

Otherwise the team runs the prose path described above, unchanged:

- A second vr-ide on the same repo does not get the lock. Its Board tab is read-only, its team
  leaders start without the tools, and it says so once ("another vr-ide runs this repo's team").
- A window without a `.ai-dev-team/` folder, or whose socket could not start, also starts leaders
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

The team's rules live in the ai-dev-team plugin repository. A running team run never sees a
change: it keeps its snapshot. A new commit on the plugin's branch reaches the next run after
vr-ide fetched it.

The monitor is part of vr-ide (its prompt ships with vr-ide). Its rule proposals target the
plugin's `skills/` and `agents/` Markdown files and are applied only after you approve them.

## An installed copy of the plugin

You do not need to install anything. If you also have the ai-dev-team plugin installed in a Claude
account, vr-ide's copy wins in the sessions vr-ide starts: the snapshot passed with `--plugin-dir`
is the one that loads.

- For each local `claude` session that gets a snapshot, vr-ide reads the account's
  `settings.json` and `plugins/installed_plugins.json` and turns every `ai-dev-team@<marketplace>`
  it finds off in the per-session settings file vr-ide writes for that session. The account's
  own files are only read, never changed, so your other sessions keep their install.
- The account is the one the session starts on, so a switch to another account scans that one.
- If one of those files is there but cannot be used (unreadable, too large, not JSON, an
  unexpected shape), the session still starts on vr-ide's copy and you get one notice per account
  naming the file and the `claude plugin uninstall` command that removes the installed copy.
- Without a snapshot (see [Offline](#offline)) nothing is turned off: your installed copy is then
  left as it is.
- Workers load no installed plugin at all, and sessions of an SSH place are never scanned.

## Later phases

- The native monitor (scan, proposals, approval in the Monitor view) is being wired in; until
  then no monitor runs.
