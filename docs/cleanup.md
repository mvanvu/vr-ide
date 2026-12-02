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
and their parents). `team` is the AI team's own janitor and is not part of this view.

## The list

Every row shows its age when it is known (Docker's creation time, the newest change in a project
folder or a cache; for the dangling-images row, its youngest image), its size, and under it the
exact command that removes it. Docker rows whose size Docker does not report say "size unknown".

Project folders (`target/`, `node_modules`) are removed by vr-ide itself, with no tool command:
the row says "move aside, then remove <path>" (the folder is renamed first, then deleted). A
stale cargo `target/` is checked from the start (`auto`); `node_modules` starts unchecked
(`ask`). A folder that must not be removed now (open in a vr-ide window, in use, changed within
24 hours, not stale yet, …) is shown `blocked: <reason>` and can never be checked; the same holds
for any other row the tool marks blocked. Folders a previous run moved aside and did not finish
show under "Pending removal"; the next cleanup run removes them.

When the list is longer than the window, the rule above it says how many items are above
("↑ 2 more") and the rule below how many are below ("↓ 5 more"). With nothing that can be
checked, the view has no **Clean selected…** button.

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

`Esc` during the scan stops it and closes the view. The stopped scan needs a moment to let go of
the cleanup lock; opening the view again meanwhile shows "finishing the last scan…" and then
scans.

Only one cleanup runs at a time on this machine (the AI team's janitor or another vr-ide
window): while another holds the lock, the view says so and removes nothing.

## Log

Every command, with its exact arguments, is written to `<state>/cleanup/log-YYYYMMDD.txt`
before it runs, followed by its result. Old logs are pruned.

## Low free space

When the free space of the disk shown on the welcome screen drops below `team.disk_floor_gb`,
vr-ide shows one notice per session that points to Disk Cleanup… (this machine only).
