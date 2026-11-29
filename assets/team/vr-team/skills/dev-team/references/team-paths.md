# Team paths

The team keeps its state inside the project repository, in one folder, `.vr-team/`, so the spec, plan, board, notes and decisions travel with the repo to every machine and branch. Scripts still run from the vr-team copy the session loaded (vr-ide writes it read-only, named by its content hash), so new rules never leave stale copies behind in a project. Large, machine-specific output (screenshots, contact sheets, browser installs) stays out of git.

## Contents
1. The four paths
2. Resolving them
3. What is committed
4. Moving files left by older versions
5. Rules for every agent

## 1. The four paths
| Name | What | Value |
|---|---|---|
| `TEAM_BIN` | team scripts: `run-heavy.sh`, `rule-checks.sh`, `overflow-check.mjs` | the loaded vr-team copy's `skills/project-profiling/references/` |
| `TEAM_STATE` | this project's state, kept across runs: `project-profile.md`, `local.md` (this machine's values, git-ignored), `seed/`, `flows/`, archived workspaces `workspace_<YYYYMMDD-HHMM>/` | `<repo root>/.vr-team` |
| `TEAM_WS` | the current run: spec, plan, UI spec, threat model, task board, task notes, QC report, `mockups/`, `qa-artifacts/`, ledgers | `$TEAM_STATE/workspace` |
| `TEAM_TOOLS` | QA tools shared by all projects on this machine (a Playwright install when the project has none) | `${XDG_STATE_HOME:-~/.local/state}/ai-dev-team/qa-tools` |

`<repo root>` is the main repository root; git worktrees of one repository resolve to the same root, so a worktree task shares the state of its project.

## 2. Resolving them
The leader resolves the paths once per session, in Phase 0, with one call (the leader's Bash runs only literal simple commands: no `$(…)`, `${…}`, redirect, loop or subshell, so there is no shell snippet):

```
<absolute TEAM_BIN>/rule-checks.sh resolve <repo root or any folder of the project>
```

`resolve` does what the old snippet did, in order: `migrate-state` (§4 step 0; exit 1 or 2 with `STOP:` on stderr means ask the user before going on, never merge two state folders), `mkdir` of `.vr-team/workspace`, the missing lines of `.vr-team/.gitignore`, `tracked-media --fix`, `env-drift`, `stray-team-files` (§4), and then prints one value per line: `TEAM_BIN=`, `TEAM_STATE=`, `TEAM_WS=`, `TEAM_TOOLS=`, `REPO=` (the main repository root) and a `plugin vr-team <version> hash <hash>` line (or `checkout <path>` for a checkout's `assets/team/vr-team`) that the Phase 0 `plugin` step reports. **The leader uses those printed absolute paths, literally, in every later command, brief and note**: a variable word (`$TEAM_BIN/…`, `$TEAM_WS/…`) is denied in the leader's Bash and is never expanded, and each tool call is a new shell. Wherever a skill file writes `$TEAM_BIN/…`, `$TEAM_STATE/…` or `$TEAM_WS/…`, it is shorthand for the printed absolute path; agents run those commands in their own shell with the values from the brief.

`TEAM_BIN` is `<dev-team skill base directory>/../project-profiling/references`, resolved to an absolute path (the base directory is printed at the top of the loaded `dev-team` skill). It is needed once, to call `resolve` by its absolute path (`<base directory>/../project-profiling/references/rule-checks.sh`); the `TEAM_BIN=` line it prints is then the value to use. There is no other source: when the base directory is not in the context (after a summary, for example), load `/vr-team:dev-team` again to get it; never search the disk for another copy, and never use `$CLAUDE_PLUGIN_ROOT` (it is set for hooks, not in the leader's shell).

Every brief starts with the four absolute values (`TEAM_BIN=… TEAM_STATE=… TEAM_WS=… TEAM_TOOLS=…`), plus `PLAYWRIGHT_DIR=<profile playwright_dir>` when the task uses a browser. Agents never recompute them and never use relative paths for team files. Shell state does not carry over between tool calls, so commands use the absolute paths, not the variable names (the leader: always the literal absolute path).

## 3. What is committed
- Everything under `.vr-team/` is meant to be committed with the work it belongs to — profile, spec, plan, UI spec, board, notes, ledgers, mockups, seeds, flows — except generated images and video — `qa-artifacts/`, contact `sheets/`, screenshots and recordings (`*.png`, `*.jpg`, `*.webp`, `*.mp4`, `*.webm`) — which are large and rebuilt on demand; `.vr-team/.gitignore` leaves them out. Mockups stay committed as their HTML, kit and screen data files; images a mockup needs come from the project's own assets or are inlined small.
- The team still never commits on its own (`BASE-7`): the files show up in `git status` and go in with the user's commit. When the user asks for a commit, `.vr-team/` changes are included unless the user says otherwise.
- The `resolve` call adds any ignore line missing from an existing `.vr-team/.gitignore` (one written by an older version included) and keeps lines the user added. Before every commit that includes team files, the leader runs `rule-checks.sh staged-media` (absolute path); a hit is unstaged with `git -C <repo> rm --cached -- <file>` and the ignore file fixed (Edit tool) before the commit is made.
- Images and video that are already tracked (committed while an older ignore file was in place) stay tracked until they are removed from the index: the `resolve` call runs `rule-checks.sh tracked-media --fix`, which untracks them and keeps the files; the leader tells the user, and the removal goes into the next commit. Their copies in earlier commits stay in the history unless the user asks for a history rewrite.
- **Paths in committed files are repo-relative** (`.vr-team/workspace/02_plan.md`, `apps/web/src/…`): notes, boards, specs, plans and the profile never hold an absolute path of one machine (`/home/<user>/…`), so another machine reads them unchanged. Absolute paths appear only in briefs, built from the resolved `TEAM_*` values.
- On another machine, Phase 0 finds `.vr-team/` in the checkout and resumes from its board like any resume. Machine-specific values live in the git-ignored `$TEAM_STATE/local.md` (`vr-team:project-profiling` step 9) and are filled on each machine; the committed profile never changes because the machine did.

## 4. Moving files left by older versions
Before anything else, when team files of an older version exist:
0. **The old state folder `.ai-dev-team/`** (D110; vr-team used that name before): the first step of the `resolve` call, `rule-checks.sh migrate-state <repo root>` (also callable alone), renames it to `.vr-team/` when `.vr-team/` does not exist yet — `git mv` when it holds tracked files (the renames show up staged, and go in with the user's next commit), plain `mv` otherwise; git-ignored files such as `local.md` move with the folder. The leader tells the user the line it prints, once. When both folders exist (or the old one is a link or a file), it moves nothing and exits 1, listing the old folder's files (after a migration they usually come from a stale `.ai-dev-team/` path in a profile command, config line or note — the `git grep` it prints finds it): the leader stops and asks the user which folder to keep, and never merges or copies files between them. Tracked files under the old folder that are deleted on disk but not in git block `git mv`: it names them and exits 2, and the user commits the deletions or restores the files first. The leader guard only knows `.vr-team/`, so it treats a repo that still has only the old folder as no run until the rename is done.
1. `~/.local/state/ai-dev-team/projects/<slug>/` (state kept outside the repo; `<slug>` is the repo root path with every character other than a letter or digit replaced by `-`) → `.vr-team/`: profile, `workspace/`, `workspace_*/`, `seed/`, `flows/` (keep the newer file when both exist). Leave the old folder in place and tell the user it can be deleted.
2. `.claude/team/project-profile.md` → `.vr-team/project-profile.md`; delete `.claude/team/run-heavy.sh`, `rule-checks.sh`, `overflow-check.mjs`; remove `.claude/team/` when empty.
3. `_workspace/` → `$TEAM_WS/` (or `$TEAM_STATE/workspace_<timestamp>/` when `$TEAM_WS` is not empty); each `_workspace_*/` → `$TEAM_STATE/`.
4. `.superpowers/` (mockups, brainstorm and plan files written by `superpowers` during a team run) → `$TEAM_WS/mockups/` and `$TEAM_WS/`; ask first when the user keeps their own files there. An approved mockup, or one a UI spec links, is copied into `mockup_dir` (tracked) and its links rewritten before anything else; the folder is never left in place as `kept` while it holds one. This is checked on every run (`rule-checks.sh stray-team-files`), not only after an upgrade: skills and agents keep writing there, and tests that read a mockup must read the copy in `mockup_dir`, never `.superpowers/`.
5. Profile commands that hold `.claude/team/<script>` or a versioned plugin path are rewritten to `$TEAM_BIN/<script>`. Lines the team added to `.git/info/exclude` (`_workspace/`, `_workspace_*/`, `.claude/team/`) are removed.
6. Machine fields in the committed profile (`playwright_dir`, `heavy_workers`, an app URL with a port, local tool paths) move to `$TEAM_STATE/local.md`; a field written twice keeps the newer value, once, in front matter. Absolute paths of a machine in committed team files (`/home/<user>/<repo>/…`) are rewritten once to repo-relative paths — one `sed` over `.vr-team/`, not a hand edit per file.

## 5. Rules for every agent
- Team files (notes, reports, screenshots, mockups, throwaway scripts and specs, files of third-party skills run by the team such as `.superpowers/`) are written only under `TEAM_STATE` / `TEAM_WS`, and downloaded tools only under `TEAM_TOOLS` — never anywhere else in the repo. The rest of the repo receives only the code and tests the task asks for, and the approved mockup in the profile's `mockup_dir` (`vr-team:ui-ux-design` → `references/design-gate.md` §5).
- **Native mode** (the leader session started by vr-ide with `AI_DEV_TEAM_NATIVE=1`; dev-team SKILL → Native tools (vr-ide)): the task board is `$TEAM_WS/board-<feature>.json`, owned by vr-ide, and `$TEAM_WS/02_tasks*.md` is its rendering. The leader writes a new board markdown once, the first board tool call imports it, and from then on only the board tools change it: the guard lets the leader (never an agent) write a board markdown only while no `board-<feature>.json` exists beside it, and denies every other Edit / Write of the board files, the leader's and its agents'. Run-level note lines live in `$TEAM_WS/notes-<feature>.md`, always writable. Env `1` without the `mcp__vr-ide-team__*` tools means stop and tell the user, never the prose board edits. Without the env both stay as above: the board markdown is the board.
- Commands run with the project root as the working directory; the scripts find the project from there.
- Files the agent writes under `TEAM_STATE` / `TEAM_WS` name other files by repo-relative path (§3).
- A tool that can only write to its own output directory (some browser MCP servers) saves there, and the agent moves the file to `$TEAM_WS/qa-artifacts/` right away.
- `TEAM_TOOLS` is outside the project, so installing Playwright there may ask for permission once; the user can add `~/.local/state/ai-dev-team` to `permissions.additionalDirectories`. The team never edits settings itself, except `monitor-integrate.sh permissions` when the user turns the monitor on (`vr-team:monitor`).
