# Disk Cleanup

vr-ide can list and remove what builds and tools leave on disk. Open it with "Disk Cleanup…" in
the command palette or the **Disk Cleanup** button under the disk meter of the welcome screen
(keys and entry points: [commands.md](commands.md#disk-cleanup)). It works on this machine only,
never in an SSH workspace.

## Categories

Each category has a mode in the `[cleanup]` table of settings.toml:

- `auto`: listed and checked.
- `ask`: listed unchecked; removed only when you check it.
- `off`: never listed, never touched.

| Setting | What is listed | Default |
|---|---|---|
| `docker_dangling` | Docker images without a tag, older than `docker_age_days` | auto |
| `docker_build_cache` | Docker build cache older than `docker_age_days` | auto |
| `docker_stopped` | Stopped Docker containers (never volumes) | ask |
| `docker_tagged` | Tagged Docker images (Docker itself refuses one in use) | ask |
| `cargo_targets` | Cargo `target/` folders not built for `target_age_days` | auto |
| `node_modules` | `node_modules` folders untouched for `node_modules_age_days` | ask |
| `cargo_registry` | The Cargo registry cache | ask |
| `gradle` | Gradle caches | ask |
| `go_cache` | The Go build cache | ask |
| `pip_cache` | The pip cache | ask |
| `npm_cache` | The npm cache | auto |
| `pnpm_store` | The pnpm store | auto |
| `yarn_cache` | The Yarn cache | ask |

`code_roots` names the folders the project walk starts from (empty: the recent workspace folders
and their parents). `team` is the AI team's own janitor and is not part of this view: in a
repository that holds `.ai-dev-team/` (the ai-dev-team plugin's project folder) it removes by
itself (a) the `target*` folders of the plugin's merged task worktrees under
`.claude/worktrees/`, (b) the `target*` folders under `.ai-dev-team/workspace/qa-artifacts/`
older than 2 hours, and (c) a merged worktree once nothing else is left in it
(`git worktree remove`, never forced). `team = "off"` turns it off.

## The list

Every row shows its age when it is known (Docker's creation time, the newest change in a project
folder or a cache; for the dangling-images row, its youngest image), its size, and under it the
exact command that removes it. Docker rows whose size Docker does not report say "size unknown".
(A stopped container's size is left out when `docker ps --size` takes longer than the probe limit.)

While the scan runs, each category it has not reached yet shows "measuring…". A total line under
the list sums what every row that can be checked would free, checked or not (blocked rows never
count); it reads "up to …" when a part is an estimate or unknown.

Project folders (`target/`, `node_modules`) are removed by vr-ide itself, with no tool command:
the row says "move aside, then remove <path>" (the folder is renamed first, then deleted). A
stale cargo `target/` is checked from the start (`auto`); `node_modules` starts unchecked
(`ask`). A folder that must not be removed now (open in a vr-ide window, in use, changed within
24 hours, not stale yet, …) is shown `blocked: <reason>` and can never be checked; the same holds
for any other row the tool marks blocked. Folders a previous run moved aside and did not finish
show under "Pending removal"; the next cleanup run removes them.

When the list is longer than the window, the rule above it says how many items are above
("↑ 2 more") and the rule below how many are below ("↓ 5 more"). With nothing that can be
checked, the view has no **Clean selected…** or **Clean all** button.

## Confirm and run

**Clean selected…** (or `Enter`) opens a dialog with the number of items and their size;
**Cancel** is selected, so a stray `Enter` removes nothing. Every item you checked that is not
checked by default is named in the dialog, however many there are; when the message is taller
than the screen it scrolls (`up` / `down`, `PageUp` / `PageDown`, the wheel) and a `↑↓` line
shows which part you see. Sizes that are estimates read "up to …" here, in the title row and in
the result. Only the items in the dialog are removed, one by one, each row showing its result
(`✓` removed, `✗` failed, `!` stopped or out of time). `s` (or **Stop**) ends the run at once:
the command of the item in progress is stopped (TERM, then KILL) and the items after it are not
run. The run slows down while the system is busy and pauses while you type. One notice gives
the result when it ends.

**Clean all** (or `c`) takes every row that can be checked, whatever is checked. Rows checked by
default (`auto`, regenerable) run first, then the rest (`ask`, may hold data). It always asks
once first: one dialog with the number of rows and their total size, **Remove all** or
**Cancel** (selected, so a stray `c` and `Enter` remove nothing). When some rows may hold data,
the dialog also names each of them with its size and offers **Only the regenerable ones**
between the two. The per-row **Clean selected…** stays.

What each item freed is measured around its removal, never taken from the estimate: the free
space of the disk that holds a project folder or a tool cache (the reading after the removal is
taken once that file system was asked to commit, since btrfs and ZFS give space back only at a
commit; vr-ide waits for that at most 5 s, and not at all once you stop), and Docker's own
`docker system df` for Docker rows (read only; both readings must come from the same Docker
endpoint). A measured size is never more than the row's own size (exact or "up to"), so space
something else frees on the same disk or daemon meanwhile is not counted;
only a Docker row of unknown size has no such bound. It can still be smaller than what went when
a file system frees space later than its commit, or something else writes meanwhile. A row whose
command did not run (refused, out of time) shows no freed size. Stop and quitting never wait for
a reading: once you stop, the running item is not measured. When a `docker system df` reading
fails, the run takes no more Docker readings, so a slow daemon cannot use up the run's time.
Each row of the run shows "removed · freed …" (or "freed size not measured"), a failed row its
reason; the total line, the title row and the notice give the measured total, "at least …" when
some item could not be measured.

`Esc` during the scan stops it and closes the view. The stopped scan needs a moment to let go of
the cleanup lock; opening the view again meanwhile shows "finishing the last scan…" and then
scans.

Only one cleanup runs at a time on this machine (the AI team's janitor or another vr-ide
window): while another holds the lock, the view says so and removes nothing.

## Log

Every command, with its exact arguments, is written to `<state>/cleanup/log-YYYYMMDD.txt`
before it runs, followed by its result. Old logs are pruned.

## Low free space

When the free space of the disk shown on the welcome screen drops below `cleanup.disk_floor_gb`
(20 GiB by default; an older `team.disk_floor_gb` is carried over), vr-ide shows one notice per
session that points to Disk Cleanup… (this machine only), and the janitor also runs while the
machine is busy or on battery and takes (b) at any age.
