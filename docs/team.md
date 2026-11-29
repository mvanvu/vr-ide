# Dev team

vr-ide carries its own copy of the dev team: a set of Claude Code agents and skills (leader,
developer, reviewer, QC, monitor) that plan, build, review and test a feature in your project. It
runs inside a normal AI session of vr-ide. No Claude plugin is installed or needed: vr-ide hands
the team to `claude` for that one session.

Contents: [Start the team](#start-the-team) · [Accounts](#accounts) ·
[Where the files live](#where-the-files-live) · [Remote windows](#remote-windows) ·
[Project state folder](#project-state-folder) · [How rule changes flow](#how-rule-changes-flow) ·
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

The team runs only in local windows. In a remote window `AI: Start Team` and `/team` are refused
with a notice, like the other local-only AI commands.

## Project state folder

The team keeps its state in your project, in `.vr-team/`: profile, specs, plans, task board,
notes and reports.

Older versions used `.ai-dev-team/`. When a team session starts in a project that has only that
folder, it renames it to `.vr-team/` (with `git mv` for tracked files, so the renames show up in
your next commit; `local.md` and other ignored files move with it) and tells you in one line. If
both folders exist, nothing is moved: the team stops and asks which one to keep, and never merges
them. The `AI_DEV_TEAM_*` environment variables and the machine-wide folders under
`~/.local/state/ai-dev-team/` keep their names.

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

- Phase 2: a native task board, scheduler and panels in vr-ide, so board and run state are
  visible without reading files.
- Phase 3: a native monitor.

Until then the team runs as described above.
