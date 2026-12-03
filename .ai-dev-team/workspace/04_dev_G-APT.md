# G-APT packaging gate follow-ups (worktree /home/rainy/DEV/vr-ide/.claude/worktrees/apt)
- Files changed: tests/apt/run.sh; 110 `.snap` files under crates/vr-ide/src/**/snapshots (version text only).

## 1. apt harness
Problem: the fake installed vr-ide had only Depends, the real .deb has Recommends, so `apt-get -s upgrade` kept it back.
Change (tests/apt/run.sh):
- `fake_deb` takes optional Depends/Recommends; the previous release (0.0.1~test-1) is built with the newest .deb's Depends and Recommends.
- The dpkg status of the throwaway root now lists the installed vr-ide with the same Depends/Recommends and every package named there (Depends and Recommends) as installed stand-ins.
- Needed both: with status carrying the fields but the repo's old deb without them, apt saw "same version, different metadata" and the "installed = latest release: nothing to do" check failed.
Not loosening: the assertion `apt-get -s upgrade upgrades vr-ide <old> -> <new>` (Inst line match) is unchanged; the nothing-to-upgrade check is unchanged and passes; no check removed or weakened. The harness now models a real install of the previous version.
New-recommend check: not added. It needs a second built release with an extra Recommends plus a decision about apt's intended behaviour (apt-get upgrade holds back when a new package would be pulled); noted as a follow-up, not cheap.

Output tail (`bash tests/apt/run.sh .../gate-apt/vr-ide_0.1.0-1_amd64.deb`):
```
ok    installed = latest release: apt-get -s upgrade has nothing to do
ok    apt-cache policy: installed 0.0.1~test-1, candidate 0.1.0-1
ok    apt-get -s upgrade upgrades vr-ide 0.0.1~test-1 -> 0.1.0-1
ok    apt-get download fetches the newest .deb unchanged
...
skip  release.yml checks (.github/workflows/release.yml does not exist yet)
PASS
```
shellcheck tests/apt/run.sh: clean.

## 2. Snapshots
110 collected: accepted 110, rejected 0. Each differs from its .snap only by "vr-ide v0.1.0" -> "vr-ide v0.0.0-test" (padding adjusted); the `assertion_line:` header dropped. 106 verified by script, 4 (orch_agent_{dark,light}_{80x24,120x40}) by a manual line diff (script false-rejected them; diff shows one changed line each, the version). `git diff` outside tests/apt/run.sh shows no changed line without "vr-ide v0.".

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-24 | pass | nothing staged or committed |
| COST-8 | pass | Edit tool for edits; one scratch script in scratchpad for real logic (snapshot compare) |
| COST-15 | pass | only the apt shell test and shellcheck ran |
| USER-20 | pass | no cargo command run |
Nothing left running (no servers/background tasks; throwaway apt root is under /tmp/vr-ide-apt.*, the failed-run leftover was from a VR_IDE_APT_KEEP run).
