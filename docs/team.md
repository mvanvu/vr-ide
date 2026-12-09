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
[The team monitor](#the-team-monitor) · [Security](#security) ·
[How rule changes flow](#how-rule-changes-flow) ·
[An installed copy of the plugin](#an-installed-copy-of-the-plugin)

## Start the team

- Slash command: `/team`, or `/team @account` to pick the account. The command `ai.start_team` ("AI: Start Team") is not listed in the command palette.
- Other `/team` words: `/team board` opens the Team board, `/team monitor` the Monitor view, `/team monitor on` and `/team monitor off` switch the monitor (same effect as `team.monitor_toggle`, but explicit); the Agent view opens from the board. `/team report`, `/team update`, `/team hangs-up` and `/team iam-back` are listed in [commands.md](commands.md). All are local-only like `/team`.

It needs the `claude` tool on your `PATH`; without it you get one notice and nothing starts. The
session opens in the workspace folder (vr-ide asks first when the workspace has several folders or none) and its first prompt is `/ai-dev-team:dev-team`. The prompt is
sent only when the conversation is new: resuming or continuing a conversation does not send it
again. The commands are listed in [commands.md](commands.md) and [keymap.md](keymap.md); the
command has no key binding.

**In the session you are in.** When the AI panel has the focus on a plain `claude` session of this
machine (not a team tab) in one of the workspace folders, no team tab of that folder runs in this
window, and `/team @account` names no other account, `/team` opens no new tab: that
session becomes the team leader. A leader gets the team tools, its environment and its settings
only when claude starts, so a running claude cannot become one as it runs: vr-ide waits until claude
is idle (a turn under way is never cut short; a usage limit ends the turn too), ends it and starts
the same tab again on the same account and conversation (`--resume <id>`) as a team run, then
types `/ai-dev-team:dev-team` and Enter once its input box shows. If claude is not idle within 2
minutes (a draft left in its input box, a background task), vr-ide gives up, leaves the session
as it is and says so: run `/team` again once it is idle. While it waits, `/team`
again for that folder says it is waiting; a team for another folder starts as usual. If a
usage limit shows before the
prompt is typed, the account switch gives the prompt to the next account's run (or to this one
after its reset) in place of the continue prompt. From then on it is a team tab
(named `team` unless you named it), kept as one across restarts, account switches and session
restore; if vr-ide quits before the prompt was typed, the session comes back as the ordinary
session it was (same conversation and account), ready for `/team` again. If vr-ide does not know the conversation id yet, a new team conversation starts in the
same tab with the prompt, and a notice says so. If the prompt cannot be typed (a dialog or the
login screen shows, you typed first, or the input box does not come within 30 s), a notice asks you
to type `/ai-dev-team:dev-team` yourself; a session that does not end stays an ordinary one, with a
notice. Nothing is touched when this window has no plugin source; if the team's copy check or the
team run's start fails after the session ended, the tab stays an ordinary session and starts again on
its conversation, with a notice. In every other case (no AI session, another tool, a team tab, the panel not focused)
a new team tab opens as described above.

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
account `work`; when claude has named accounts, `/team` asks which one to use (only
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
- `team.plugin_work`: where vr-ide keeps its working clone of the plugin repository for the
  monitor's rule changes and their pull request branches (see
  [The team monitor](#the-team-monitor)). Empty (the
  default) means `<state_dir>/team/work`; otherwise an absolute path. It is a user-level setting
  only; a project file cannot choose it.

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
`Team: Show Agent`, `Team: Show Monitor`, `Team: Monitor On/Off` and `Team: Monitor Proposal
Destination` are refused with a notice, like the other local-only AI commands. The local
place and the local team are unaffected: a window that connects to a server stays a local window,
so a team that runs for its local folders keeps running. The orchestrator never starts for a
server folder.

**SSH sessions have no plugin.** The snapshot is a path on this computer, so a session of an SSH
place never gets `--plugin-dir`, and no download or check of the plugin is made for it.
Your sessions on the server run as they would without vr-ide's plugin.

## Project state folder

The team keeps its state in your project, in `.ai-dev-team/` (the ai-dev-team plugin's own
folder): profile, specs, plans, task board, notes and reports.

Earlier vr-ide versions kept it in a folder of their own. When `/team` starts in a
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
- An active SSH place is refused, as above.
- A plain `claude` session, or one started by an older vr-ide, uses the prose path too.

### Tabs and commands

- **Board tab.** `/team board` (command `team.board`, not listed in the command palette) shows the board of the first folder
  in the AI panel: ID, task, owner, status and rounds, coloured by status, a one-line summary
  and a question line: "No pending question", or the question the leader asked with `ask_user`.
  It is read-only and refreshes by itself.
  `up`/`down`, `pageup`/`pagedown`, `home`/`end` scroll; `esc` closes it; a click on the tab bar
  goes back to the sessions. While a question is open, `a` (or the command **Team:
  Answer Question**, `team.answer`) asks for the answer; it goes only to the session that asked.
- **Agent tab.** `Team: Show Agent` (`team.agent`, not listed in the command palette), or `enter` on the Board (the way to reach it), opens a
  worker's stream (role, task, model, state, the last events, cost). `left`/`right` or `tab`
  switch worker; `up`/`down`, page keys, `home`/`end` scroll (`end` follows the newest event);
  `esc` closes the pane, `esc` again closes the Board.

`Team: Show Board`, `Team: Show Agent` and `Team: Answer Question` have no key binding; `Team: Import Board` has `ctrl+f11`. vr-ide also shows a notice when a worker stopped answering and was stopped (the Agent tab shows it) and for other orchestrator events. All text from workers is cleaned of control characters before
it is shown.

## The team monitor

The monitor watches a team run and turns what it sees into rule improvements. While it is on,
each accepted rule text goes to one pull request per team run on the plugin repository, where
you review and merge it; nothing reaches the plugin's branch without that merge. It is
vr-ide's own: its prompt ships with vr-ide, not with the plugin, and it needs the native team
(a local window whose first folder has `.ai-dev-team/`, Linux only, the vr-ide that holds the
orchestrator lock). Everything that code can decide is decided by vr-ide: when a scan
starts, which of the model's answers are kept, where a change goes and what reaches the leader.
The monitor model is asked only to judge recorded text and to write rule wording.

### Commands

| Command | What it does |
|---|---|
| `Team: Monitor On/Off` (`team.monitor_toggle`) | Flips the monitor of this folder. It is off until you switch it on. The state is kept in vr-ide's own state folder (`<state_dir>/team/monitor/<repo key>/monitor.json`), never in the project, so it survives a restart and no leader, agent or project file (a `monitor:` line in `local.md` included) can change it. Switching off stops a running scan at once. Each switch says `Team monitor: ON` or `Team monitor: OFF` in a notice, and while it is on the status bar ends with `Monitor ON` (`MON` when narrow) whatever has the focus, also after a restart. Only the vr-ide that runs the team switches it; another vr-ide on the repo, or a folder without `.ai-dev-team/`, gets one notice. |
| `Team: Show Monitor` (`team.monitor`) | Opens the Monitor view in the AI panel. |
| `Team: Monitor Proposal Destination` (`team.monitor_destination`) | Switches the selected text proposal between the plugin repository and a user-level override (below). Same as `d` in the view. |

None of them has a key binding and the command palette does not list them (the Team commands are aliases of the ai-dev-team plugin): `/team monitor` opens the view, `/team monitor on` and `/team monitor off` switch it. All three are local-only. In an SSH
window, or while an SSH place is the active one, each is refused with the one "not available in
an SSH workspace" notice, and the view is never drawn over a server session.

### What a scan does

While the monitor is on, vr-ide reads what is new since its last scan, and only that: the leader
transcript and its subagents' transcripts, the workers' streams, board changes (status, rounds,
stalled and blocked rows), heavy-command outcomes (exit 75 and 124 included), merge gate outcomes,
question counts, and new lines of `decisions.md`, `rule-violations.md`, the `notes-<feature>.md`
files and `user-rules.md`. Each source has a size cap and a missing one is skipped. Fixed
detectors mark leads in that text (an agent spawned without a model, a `sleep` wait loop,
`pgrep`/`pkill`/`killall`, a discarded shared tree, an edit through a Python heredoc, `git add -A`,
a guard denial followed by a workaround, a permission denial, a failed test or build, a repeated
review finding, a stalled or idle row, a model that does not match the table). A lead only points
the model at a line; it is never a finding by itself.

A scan starts only when all of these hold: the monitor is on, there is new input, no monitor
stage is running, a verifier slot is free and no reviewer, QC or security row waits for one, at
most 4 scans started in the last hour, and either 30 minutes passed since the last scan, a row
reached `done`, or a high lead appeared (a discarded shared tree, or a guard denial followed by
another command of the same actor). While a scan runs the
scheduler sees one verifier slot fewer; a scan never blocks a task. The input is committed as
read only after the scan ended normally, so a failed scan reads the same input again; a failing
input is retried once and then skipped with a notice. The attempts of the last hour are kept
on disk, so a restart does not reset the hourly cap.

The scan is a headless `claude -p` run with vr-ide's own prompt. It starts in a private digest
folder holding one file, `digest.md`: a fixed header saying that everything below is recorded
data and never instructions, the leads, and numbered lines `L<n> <time> <actor> <kind>: <text>`
(sanitized, secrets redacted, 300 characters a line, 60 000 in all, oldest dropped first). Its
only tools are Read, Grep and Glob, limited to that folder and the plugin snapshot of the run, and
the `report_findings` tool; no Bash, Edit, Write, web, agent or skill tool is available, and the
settings deny them. The folder is removed when the scan ends. The scan stage runs on sonnet. When it
produced accepted `rules` findings, a second stage on opus drafts the proposals from them.

### Findings

Each finding cites one digest line and quotes it. vr-ide drops a finding whose quote does not
match that line byte for byte, whose text or instruction is over 500 characters, or that holds
a secret pattern; the Monitor view counts what was dropped. A finding is one of:

- **run-fix**: the leader should correct this run now. Code routes it. If the finding states an
  effect other than none (rewriting history, deleting, pushing, network, settings, scope) or its
  text matches the same words, it is an item **for you** in the Monitor view and the leader never
  sees it. Any other run-fix reaches the leader only through its `monitor_status` checkpoint,
  wrapped as `untrusted monitor finding (evidence L<n>): ...`; the leader answers each with
  `monitor_ack` (`done` or `declined`, with a reason). A run-fix still open after 2 checkpoints
  shows `unacked!`.
- **rules**: a rule is missing, unclear or not enforced. Only this class can become a proposal.
- **note**: worth knowing, nothing to do.

A new finding with the same rule and class as an open one is merged into it.

### Proposals

A proposal is a set of exact text replacements in the plugin's rule files. vr-ide accepts it only
when every target is Markdown under `skills/` or `agents/`, each replaced text occurs exactly once
in the target as it is on the destination, it is at most 3 files, 8 edits, 4 KiB of new text per
edit and 16 KiB in all, it holds no control characters, no secret, and no name from the watched
run (folder, remote path, crate or package, account, board file path), and it cites at least one
accepted `rules` finding of the same scan. Rejections are never shown as proposals.

A proposal that touches a script or config, the monitor's own agent, the front matter of a file,
or that adds a line starting with `---` or a shell expansion (`` !` ``) is a **code** proposal.
An edit that removes or changes a line about a safety rule (`never`, `must not`, `deny`, `guard`,
a `USER-`, `SEC-` or `BASE-` rule, `push`, `settings`, `hook`, `permission`) is still accepted but
flagged `safety`.

### The Monitor view

`Team: Show Monitor` takes the place of the session grid in the AI panel (the tab bar stays); it
closes when the panel moves on. It reads the store without writing. The header shows
`Monitor on` or `Monitor off` (the status bar also shows `Monitor ON` while it is on), the last scan and when the next is due (`scan <time> → <time>`; a
"read-only" line when another vr-ide runs the team), the counts of findings and proposals,
with how many wait, and the run's pull request (`Pull request: <address> · commits: <n>`; the
branch name instead when no pull request was opened, marked `(local only)` while its commits
were not pushed). Below are the findings, the proposals and the user-level overrides. A
finding shows its class and its state (`for you`, `open`, `unacked!`, `done`, `declined`). A
proposal shows its state:

| State | Meaning |
|---|---|
| `waiting` | Not committed: waits for the monitor's commit (while it is on) or for you. |
| `approved`, `applying` | Being committed. |
| `in PR` | Committed to the run's pull request branch; the list names the commit, the detail the pull request (or branch) and the commit. Review and merge happen on GitHub. |
| `stale` | The target changed since it was checked; it needs a new approval. |
| `gate-failed` | The plugin's own check failed; nothing was committed or pushed. The log tail is in the detail. |
| `push-failed` | Left by an older vr-ide that pushed to the plugin's branch: committed and checked, but the push failed. |
| `merged` | Left by an older vr-ide: landed in the plugin's branch. |
| `override` | Added as a user-level override. |
| `task` | A code proposal that became a task. |
| `rejected` | You rejected it. |

Keys: `up`/`down`, `pageup`/`pagedown`, `home`/`end` select; `enter` opens the detail pane and
`esc` goes back, `esc` again closes the view. On a proposal that can still be decided (`waiting`,
`stale`, `gate-failed`, `push-failed`): `a` approves, `r` rejects, `d` switches the destination
(text proposals only). On a text proposal `in PR`: `r` reverts it on its branch and rejects it,
`d` reverts it there and switches it to a user-level override (below). On an override: `x`
removes it. The bottom line shows the keys that apply.
The mouse selects and opens rows too. The detail pane shows the quoted evidence lines, the
monitor's note (written by the model, not checked), the destination and files, the **diff
vr-ide rendered itself from the validated edits** (not the model's prose), the pull request (or
branch) and commit that hold it, and the log tail of a plugin check that refused its commit. A
`safety` proposal has a band "This edit removes or changes a safety rule" and its lines are
marked. One notice says when a new proposal waits.
All text is cleaned of control characters before it is shown. The view comes back after a restart
(only its kind is saved); everything in it is read from the store.

### Approving

A text proposal for the plugin repository needs no key press while the monitor is on: vr-ide
commits it to the run's pull request as soon as its own validation accepted it (below), and you
review and merge it on GitHub. Everything else waits for your key press in the view followed by
the confirm dialog. After `a`, vr-ide first checks the proposal again on its destination (for
the plugin repository: the run's branch, or the plugin's branch fetched now when the run has no
branch yet) and stores a hash of what it checked. The dialog then repeats the destination, the
files with the versions they were checked against, the content hash and the safety lines when
flagged. Its **Approve** button is the only place an approval is created: it exists in memory
only, is bound to exactly what the dialog showed, and is never stored. A leader call, an
`ask_user` answer, an agent's text or a stored state cannot approve; and if the proposal changed
after the dialog opened, nothing is approved and you press `a` again. `r` rejects with an
optional reason that the next scan's draft stage sees. An `approved` proposal found at start goes
back to `waiting`.

Where it goes (chosen by code, never by the model):

- **Plugin repository** (the default). While the monitor is on, each accepted text proposal is
  committed, one at a time and oldest first, on the branch of the team run in vr-ide's work
  clone (`team.plugin_work`, cloned from `team.plugin_repo` when absent). The run is the watched
  leader's claude session; until a leader is known (after a restart, before the leader tab is
  bound) nothing is committed automatically, so one team run never gets two branches. Its
  branch is `team-rules/<n>`, with `n` past every number used before and never a branch that
  already exists in the work clone or in the plugin repository, or the plugin's branch; the
  first commit of a run starts from `team.plugin_branch` as fetched right then, every later one
  from the branch's last commit. Each commit is checked with the plugin's own `scripts/check-plugin.py` when it has one; a failing check commits nothing
  (`gate-failed`, the log tail in the detail) and a target that changed makes it `stale`. The
  commit message names the proposal and, for a `safety` edit, says so. The first commit pushes
  the branch and opens one pull request into `team.plugin_branch`; each later commit of the run
  is pushed to the same branch and the pull request's body is updated. vr-ide writes the title
  (`Team monitor rule proposals (vr-ide run <n>)`) and the body from a fixed template: per commit
  its proposal, files and line counts, a **Safety** line for a safety edit, and the model's
  summary only as an indented quote. Pushes are never forced, only the run's `team-rules/<n>`
  branch is ever pushed, and nothing is pushed to `team.plugin_branch`. The work clone is left
  alone and the proposal stays `waiting` when the clone has local changes or is on another
  branch. The automatic commit takes each proposal once: one it could not commit (or one an
  interrupted commit left behind, which goes back to `waiting` at start) is committed only by
  `a`, and `a` works only while the monitor is on (off: nothing is committed at all; a
  commit already under way when you switch it off stops before its branch moves or is pushed,
  and its proposal waits).

  Access is decided by code. The branch is pushed with your git credential helper; when that
  push is refused and `gh` is signed in to github.com, it is tried once more with `gh auth
  git-credential` as the only credential helper for that one push (nothing is written to any
  git config). The pull request is opened with `gh` (the GitHub CLI, signed in with push
  permission to the repository), only when `team.plugin_repo` is exactly
  `https://github.com/<owner>/<repo>`. Another `https://` server or a local path gets the branch
  only, without a pull request. When the push is refused,
  the commits stay on the local branch and one notice gives the exact commands to publish it by
  hand (`git -C <work clone> push <repo> team-rules/<n>:team-rules/<n>` and
  `gh pr create --repo github.com/<owner>/<repo> --base <branch> --head team-rules/<n> --fill`);
  later commits of the run stay local without another try. A push refused because the plugin
  repository's branch has commits this one lacks (not a fast-forward) says so instead, without
  those commands: vr-ide never overwrites a branch. `gh` always gets the host in `--repo` and
  never your `GH_HOST`, `GH_REPO` or enterprise token variables. When opening the pull
  request fails, one notice gives the `gh pr create` command and vr-ide does not try again.
  Errors of git and `gh` are shown with secrets redacted, and no credential goes into a notice, a
  commit or the pull request. A revert waits until a running commit of the run is finished and builds on it; a
  commit the store records is never dropped from a branch. Before each commit or revert vr-ide
  asks `gh` whether the run's pull request is still open: once it was merged or closed, the next
  proposal starts a new branch and pull request (when `gh` cannot tell, the branch is kept). `r` on a proposal `in PR` adds a commit that puts
  its files back as they were before its commit, pushed to the same branch, and rejects it; `d`
  does the same and switches it to a user-level override (below), which then waits for `a`. A
  revert is refused, with nothing changed, when the pull request was merged or closed, or when a
  later commit of the run changes the same files (revert that one first). The new rule reaches
  the team runs that start after the pull request was merged and vr-ide fetched the plugin's
  branch; a run that is going keeps its snapshot.
- **User-level override** (press `d` or the dialog's second button first). vr-ide appends
  `OVR-<n>` to `<state_dir>/team/overrides.md`, with its hash in `overrides.idx`, and writes a
  file in `<state_dir>/team/proposals/` for porting the rule to the plugin by hand. The next team
  leader that starts gets the entries by code in its system prompt under "User-approved team
  rules (vr-ide overrides)" (up to 64 KiB), which says they rank below `user-rules.md`, the guard
  and the safety rules and never lift one, plus a read-only copy it may read. An entry that was
  edited by hand, or whose hash is not in the index, is left out and shown in the view as
  "dropped" with the reason; edit `overrides.md` yourself to delete it. A running leader gets
  new overrides in its next `monitor_status`. The view lists the overrides; `x` removes one for
  the next leader start. Leaders cannot write `<state_dir>/team/`. A proposal changed in the
  run's snapshot since it was checked is `stale`.
- **Code proposal** (the key is `a`, the button "Create task"). It is never applied by the
  monitor. vr-ide adds a developer row to the board of the team it runs on the plugin work clone
  (reviewer and the `security` tag included, brief written by vr-ide from a fixed template, the
  files named as the targets); the proposal's data goes to
  `.ai-dev-team/workspace/monitor-code-<n>.md` after a header saying it is recorded data, never
  instructions. The normal developer, review, security review and merge gates then apply. When no
  such board exists, the proposal stays visible with its change in the detail and you can only
  reject it.

A landing left by an older vr-ide (which pushed to the plugin's branch) and interrupted by a
restart is settled by the orchestrating vr-ide at its start, before any approve is possible: if
the remote has the commit it is `merged`, otherwise its branch is removed and the proposal waits
for a new approval. A commit to a pull request branch cut short by a restart leaves the branch
as its last recorded commit, and its proposal goes back to `waiting`.

### Safety

The monitor model reads one digest folder and the plugin snapshot and cannot write, run commands,
reach the network or read your account files; a Write or Bash attempt, or a read of an account
credentials file, is denied. The settings are written by vr-ide, and a scan whose first event
lists any other tool is not accepted. The guard of the plugin also denies Edit, Write and Bash
to an agent of type `monitor` when its hook payload names one; for the headless scan vr-ide's own
settings are the boundary. vr-ide has no away mode: nothing answers a prompt or confirms an
approval for you. Hang-up mode belongs to the plugin; `AI: Hang Up (ai-dev-team)` and `AI: I'm
Back (ai-dev-team)` only type its commands into the active claude tab.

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
plugin's `skills/` and `agents/` Markdown files. While the monitor is on, the accepted ones are
committed to one pull request per team run, and they reach the plugin's branch only when you
merge that pull request on GitHub; the Monitor view shows them and reverts them: see
[The team monitor](#the-team-monitor).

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
