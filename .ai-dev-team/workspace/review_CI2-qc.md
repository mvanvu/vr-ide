# QC CI2 (side be) - commit 18654b77 (team/ci2p); first round on 967a0277 (team/ci2)

Binaries built by qc from 967a0277 in a detached tree (removed afterwards). Loads: 8 busy loops on CPUs 4-7,
one vr-ide test process at a time, COLORTERM unset. Scripts and logs: `$TEAM_WS/qa-artifacts/CI2/qc/`
(`qc.sh`, `all.sh`). Engine: cargo test binaries; no screen involved.

## Criteria
| Check | Status | Evidence |
|---|---|---|
| a. before: master test + 4 ms gap | pass | 9 of 40 runs failed, all 9 with "Helper environment never tried: [.../vr-server --stdio --allow-root ]" (`before/`) |
| a. after: 967a0277 test + the same gap | pass | 0 of 40 failed (`after/`) |
| b. delivered commit, no gap, under load | pass | 0 of 40 failed (`natural/`) |
| c. canary in the helper's environment | pass | sshd `SetEnv LEAK=<canary>`: sweep red, "Server environment holds CANARY-PW" (launch shell, whose environment the helper gets); `nocrossed` mutant turns `a_secret_in_a_helper_s_environment_is_reported` red |
| c. askpass variable in the helper's environment | pass | sshd `SetEnv VR_IDE_ASKPASS_SOCK`: sweep red, "Server has askpass variables" |
| c. helper whose environment is never read (even marked passed) | pass | sweep red, 3 x "Helper environment never tried" |
| c. helper not a child of a sampled helper excused | pass | `anyparent`: `a_helper_never_read_is_reported` red |
| c. unread parent helper accepted | pass | `parentunread`: `a_helper_never_read_is_reported` red |
| c. extra: `passed` dropped; one-command-line condition dropped | pass | `nopassed`, `manycmds`: `a_helper_never_read_is_reported` red |
| d. `sampler_bookkeeping` repeated under load | pass | on 18654b77: 0 of 30 runs failed, 8 tests each (`unit2/`); earlier on 967a0277: 0 of 20, 7 tests each (`unit/`) |

## Repeats on the final commit 18654b77
It differs from 967a0277 only by one added test and one added case in `sampler_bookkeeping` (`git diff team/ci2 team/ci2p`), so the
mutant results above apply to it. Built by qc in a fresh detached tree (`more.sh`).

| Batch | Commit | Runs | Failed | Total with the first round |
|---|---|---|---|---|
| a before: master test + 4 ms gap (`before2/`) | master test, tree 18654b77 | 20 | 7, all "Helper environment never tried" | 16 of 60 |
| a after: fixed test + the same gap (`after2/`) | 18654b77 | 20 | 0 | 0 of 60 |
| b: fixed test, no gap (`natural2/`) | 18654b77 | 10 | 0 | 0 of 50 |
| d: `sampler_bookkeeping` (`unit2/`) | 18654b77 | 30 | 0 | see d above |

The leader's run of all vr-ide tests on 18654b77, log `$TEAM_WS/qa-artifacts/CI2P/gate.log` read by qc: 2464 passed,
0 failed. The full CI command below was also the leader's run; qc read its logs.

## Full CI command (read, not run by qc)
`$TEAM_WS/qa-artifacts/CI2/full-test.log` and `full-guard.log`, from `ci-full.sh` started after the commit
(commit 12:43:17, build log 12:43:39): 95 result lines, 4191 passed, 0 failed, no panic line.

## Observations (no defect)
- The delivered test prints nothing when it excuses a fork, so the after batch cannot count how often the race was hit.
  The evidence is the before rate (9 of 40) against 0 of 40 with the same gap.
- A helper's fork first seen after its helper has died (another parent) would still be reported. It fails closed and no
  run here showed it.

## Rule check CI2
| Rule | Result | Evidence |
|---|---|---|
| BASE-23 | pass | both sampler paths (tree walk and machine scan) go through `record` and `read_env`, where the change is; the sweep runs both |
| BASE-26 | pass | nothing re-implemented: `git diff --stat master...team/ci2` is one test file |
| BASE-53 | pass | no stored outside value with a reset or expiry in the diff |
| BASE-37 | pass | the failing sweep test replayed before and after with the same gap: 9/40 red with the CI message, then 0/40 |
| BASE-46 | pass | qc runs on binaries built from 967a0277 and, for the repeats, 18654b77 (the final commit); the full CI logs are later than 967a0277, gate.log later than 18654b77 |
| USER-24 | pass | cause handled in the test's bookkeeping with no retry, time or tolerance raised (diff); full CI logs 4191 passed, 0 failed with `--no-fail-fast` |

## Not run
- Not run: full test suite by qc (the brief forbids it; logs of the leader's run read above).

QC_PASS CI2
