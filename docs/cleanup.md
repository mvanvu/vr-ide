# Disk Cleanup

vr-ide lists and removes what builds and tools leave on disk. Open it with "Disk Cleanup…" in
the command palette or the **Disk Cleanup** button on the welcome screen
([commands](commands.md#disk-cleanup)). It works on this machine only, never on a server.

## Categories

Set each one in the `[cleanup]` table of settings.toml:

- `auto`: listed and checked.
- `ask`: listed unchecked. Removed only if you check it.
- `off`: never listed or touched.

| Setting | What is listed | Default |
|---|---|---|
| `docker_dangling` | Untagged Docker images older than `docker_age_days` | auto |
| `docker_build_cache` | Docker build cache older than `docker_age_days` | auto |
| `docker_stopped` | Stopped containers (never volumes) | ask |
| `docker_tagged` | Tagged Docker images (in-use ones are refused) | ask |
| `cargo_targets` | Cargo `target/` folders unused for `target_age_days` | auto |
| `node_modules` | `node_modules` unused for `node_modules_age_days` | ask |
| `cargo_registry` | Cargo registry cache | ask |
| `gradle` | Gradle caches | ask |
| `go_cache` | Go build cache | ask |
| `pip_cache` | pip cache | ask |
| `npm_cache` | npm cache | auto |
| `pnpm_store` | pnpm store | auto |
| `yarn_cache` | Yarn cache | ask |

`code_roots` lists the folders searched for projects. Empty means your recent folders and their
parents.

## The list

Each row shows its age, its size and the command that removes it. The total line shows what
every row that can be checked would free ("up to …" when it is an estimate).

- Project folders are renamed, then deleted by vr-ide itself.
- `blocked: <reason>` rows (open in a window, changed in the last 24 hours, in use) cannot be
  checked.
- Leftovers from an unfinished run show under "Pending removal" and go on the next run.

## Clean

- **Clean selected…** (`Enter`) asks first. **Cancel** is selected, so a stray `Enter` removes
  nothing. Items you checked by hand are named in the dialog.
- **Clean all** (`c`) takes every row that can be checked. It asks once. If some rows may hold
  data, you can choose **Only the regenerable ones**.
- `s` (or **Stop**) ends the run at once. Each row shows `✓` removed, `✗` failed or `!` stopped.
- The freed size is measured, not estimated. The result notice shows the total.
- `Esc` stops a scan and closes the view.
- Only one cleanup runs at a time on this machine. If another window holds the lock, nothing is
  removed.

## Log

Every command is written to `<state>/cleanup/log-YYYYMMDD.txt` before it runs, with its result.
Old logs are pruned.

## Low free space

When free space on the welcome-screen disk drops below `cleanup.disk_floor_gb` (default 20 GiB),
vr-ide shows one notice per session pointing to Disk Cleanup….
