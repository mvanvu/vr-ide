# Review S6 quick pass 1 (6950204)
Verdict: APPROVED. No findings.
1. Minors 1-5 fixed: same_link rebind (git.rs:676,744), git_watcher place check, reset_place uses settings_of, served_place (git.rs:929), red.log kept. Tests assert real behaviour. `git show 6950204 | grep -E '\|\| true|&& false'` empty.
2. served_place maps LOCAL to the window place only when window_place() is non-LOCAL, i.e. the old single-place remote window, where no LOCAL git exists and App.git served every doc before S6. In a LOCAL window (or one with places, window_place() is LOCAL) it is the identity, so no local doc is misrouted. Restores B5 exactly.
