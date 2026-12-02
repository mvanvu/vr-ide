# Plan — ai-dev-team built into vr-ide, phase 1 (spec 01_spec-team.md; D100, D101, D103; threat model 02_threat-model-team.md)

## Components and contracts
1. **Team content (repo)** — `assets/team/vr-team/` is a Claude Code plugin tree named `vr-team` (`.claude-plugin/plugin.json`, `agents/`, `skills/`, `hooks/`, scripts under `skills/project-profiling/references/`). Import base: /home/rainy/DEV/ai-dev-team at the commit recorded in `assets/team/IMPORT` (`source-commit: <sha>`). Renamed: plugin name, `ai-dev-team:` prefix → `vr-team:`, guard message prefix → `vr-team guard`, plugin-cache path and plugin-src/marketplace/plugin-update logic (removed). Kept unchanged (D103): `.ai-dev-team/` state dir, `AI_DEV_TEAM_*` env names, heavy-lock path, `TEAM_TOOLS`. Licence and third-party notices carried over (required).
2. **Embedded copy** — `crates/vr-ide/src/ai/team.rs`:
   - `team::content() -> &'static [(path, mode, bytes)]` — the exact file set, generated at build time (build.rs walking `assets/team/vr-team`, no network crate; the build fails on symlinks or files outside the tree).
   - `team::hash() -> [u8; 32]` — sha256 over the sorted (path, mode, bytes) list.
   - `team::ensure(state_dir) -> Result<PathBuf, TeamError>` — returns `<state_dir>/team/<hex16 of hash>/vr-team`. If the dir exists and verifies (exact file set, modes, owner, no symlinks, no extra files, contents hash) → return it. Missing → write into `<state_dir>/team/.tmp-<pid>-<rand>/` (0700), fsync, rename to the hash dir (rename fails if another process won → verify theirs). A dir that fails verification is renamed to `<hash>.bad-<time>` and rewritten once; never edited in place. Files read-only after write (dirs 0500, files 0400, scripts 0500; `<state_dir>/team` itself 0700).
   - `team::cleanup(state_dir, running_dirs)` — at vr-ide start only: removes hash dirs that are not current and not passed in `--plugin-dir` by any running process of this user (read from /proc cmdline), and `<hash>.bad-*` dirs older than 7 days, plus `.tmp-*` dirs whose pid is not alive (SEC-T5).
3. **Launch** — command `ai.start_team` (palette "AI: Start Team", slash `/team [account]`):
   - needs a `claude` tool in `ai_tools` (else one notice); picks the account like `/ai claude`; cwd = current workspace root (no workspace → folder step as /ai).
   - spawns via the normal `start_program` with an extra session kind `Team`: prepends `--plugin-dir <ensure()>`; first prompt `/vr-team:dev-team` passed as the last argv word (claude's positional prompt, never typed into the terminal) when a **new** conversation starts, fallback-to-new included (never on resume by id).
   - `Team` kind is kept in the AI session state: switch.rs (resume on the next account), restore.rs + session.rs (`kind = "team"`, never a path; the path is recomputed by `ensure()`), the Enter-restart path (mod.rs ~1292), the fallback-to-new path; "fresh" restart starts a new team conversation and passes the first prompt again.
4. **Content test** — `crates/vr-ide/tests/team_content.rs` runs the kept Python checker `assets/team/check-team.py` (port of check-plugin.py incl. its guard behaviour sections 7–11) on the tree and on seeded bad copies, plus Rust checks that `team::content()` matches the tree.
5. **Docs** — README section, `docs/team.md`.
6. **Removal** (T7) — leader action per D101/D103.

## Decisions with reasons
- `--plugin-dir` over an installed plugin: per session, installs nothing, works for every account (each has its own CLAUDE_CONFIG_DIR).
- Hash-named, write-once dirs: two vr-ide builds can run at once; a live session's files never change under it.
- Python checker kept: it already tests the guard's behaviour; a Rust port would lose sections 7–11.
- Monitor in P1 commits to `team-rules/*` branches only (D103).

## Critical path
T1a → T3 → T4a → T4b → T6 → T7 (T1b, T2, T5 beside it).

## Risks
Claude CLI drift (pin 2.1.332 behaviour in tests with a fake claude that logs argv); a team session and the old plugin loading together until T7 (proofs use vr-team-only names); token cost of a team session (unchanged from today).
