# CI-HOOK notes

## Root cause
post-index-change fires only when git writes the index. The control ran `git status` after rewriting a.txt with same-size content ("one\n" -> "two\n"). status writes the index only when its opportunistic refresh changes an entry; for a genuinely modified file nothing needs refreshing, so no write and no hook. Locally the commit's index was racily clean (same-timestamp entry), so status smudged/refreshed and wrote the index; on the CI runner filesystem timestamps differ and the refresh was not needed. Timing/filesystem dependent. Evidence: CI log ci1.log line ~1169. The guard hook denied `git add` in a scratch repo, so this is from git's read-cache behaviour, not a git experiment.

## Change
crates/vr-git/tests/security.rs `hooks_never_run`: control now rewrites a.txt and runs `git add a.txt`, which always writes the index for changed content. Removed the redundant update-index/add/status steps. The core.hooksPath half gained its own control (plain `add` fires the hooksPath hook, marker removed) before the unchanged "vr-git never runs it" assertion. Security assertions unchanged.

## Gate
`cargo test -p vr-git --test security hooks_never_run` - not run (project rule: one build+test per batch; no cargo).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | control made deterministic; gate runs at batch end |
| BASE-11 | pass | no checkout/restore/stash/switch |
| BASE-38 | pass | rustfmt on security.rs only |
| BASE-51 | pass | no experiment files changed |
| BASE-54 | pass | scratch only under qa-artifacts/CI-HOOK |
| COST-8 | pass | Edit tool used for the changes |
