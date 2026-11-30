# T8 notes (team/t8)
Changes: rule-checks.sh `disk [repo] [min] [scratchpad]` (merged clean worktrees, detached scratch worktrees, >100MB ignored dirs of other merged clean worktrees, scratchpad target*/target-* dirs; removal command per item; live-pid-locked, unmerged, dirty, just-created (reflog only creation) and outside paths never listed); run-heavy.sh floor AI_DEV_TEAM_DISK_MIN_GB (default 5), exit 75, test override AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST; COST-22 text (resource-budget.md), SKILL.md watchdog + Phase 0 `disk` step, rule-packs COST row; USER-9 away-stays paragraph in SKILL.md (no hook touches presence); check-team.py cases 12 (disk, run-heavy) and 13 (USER-9); CHANGES.md two rows.
Evidence: `python3 assets/team/check-team.py assets/team/vr-team` -> ok: 40 files, 21 rule packs.
Real repo `rule-checks.sh disk /home/rainy/DEV/vr-ide 20 <scratchpad>` (read only), rc=0:
COST-22 skipped .../p2-6, r28e, r28w, t8: uncommitted changes (a running task)
COST-22 disk: 37G free — ok
(nothing listed; p2-2, p2-5 not listed)
cargo test -p vr-ide --test team_content (run-heavy, CARGO_TARGET_DIR=target-t8, deleted): 3 passed; 0 failed.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-25 | pass | guard line below |
| COST-22 | pass | disk run above |
| USER-8 | pass | disk/run-heavy/SKILL |
| USER-9 | pass | SKILL.md + check-team case 13 |
n-a: remaining BASE/COST (no Rust change, no commit)

BASE-25 ok: python3 assets/team/check-team.py assets/team/vr-team

## Round 1
Fixes: SKILL.md:110 no longer ends away on typing (USER-9; accented phrases added, only phrase list flips presence; no other place did). `disk`: no `--force` anywhere (plain `git worktree remove`, git refuses dirty files); skips worktrees with untracked/uncommitted files, a live-pid lock, or HEAD/index changed within 30 min (fresh detached too); paths via printf %q; ignored dirs limited to target/target-*/dist/build over 100 MB with their own rm command; df with no number -> "unknown free space" line (disk) / floor skipped (run-heavy). check-team case 12 extended for each (untracked, fresh, quote a'b, data/ vs dist/, --force absent, empty df), case 13 also checks "user types"/"(user typed".
Evidence: check-team.py -> ok: 40 files, 21 rule packs; cargo test -p vr-ide --test team_content: 3 passed (run-heavy, target-t8 deleted); real-repo disk lists nothing active.

BASE-25 ok: python3 assets/team/check-team.py assets/team/vr-team
