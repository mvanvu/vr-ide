# DOC-A
Files (before -> after lines): usage.md 266->212, install.md 129->112, configuration.md 79->73, troubleshooting.md 44->33, roadmap.md 28->23.
Checks: vr-config config test 28 passed (it reads only keymap.md and README.md; the keymap.toml block in configuration.md is unchanged). tests/get/run.sh PASS under umask 022 (fails under umask 0077 on dpkg-deb permissions, environment). Anchors kept: recovery, terminal-notes, requirements, window-font, window-and-terminal, ssh-connections-in-the-explorer.
## Rule compliance
| Rule | Status |
|---|---|
| USER-25 | pass |
| USER-21 | pass |
| English only | pass |
| Links/anchors | pass |
| BASE-54 | n-a |
