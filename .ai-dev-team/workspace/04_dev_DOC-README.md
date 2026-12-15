# DOC-README notes (final state)

README.md is a ~95-line plain-language landing page: two-sentence intro, one-line Features, Requirements, Install (the exact wget / vr-ide-update / sudo apt remove lines tests/get/run.sh checks, plus source install), Quick start (command block, 3 key lines, one keymap.toml block the vr-config test needs), Documentation links, License.

Detail moved into docs/, rewritten in short plain sentences with internals and edge cases dropped (not moved):
| Old README section | Now |
|---|---|
| Requirements, Install, Which vr-ide runs | docs/install.md |
| Quick start, no-folder start, Folder picker, Workspace, Using vr-ide, Clipboard, Window and terminal | docs/usage.md |
| Configuration, Window font, Syntax highlighting, env vars | docs/configuration.md |
| Troubleshooting, Recovery, Safety model, Terminal notes | docs/troubleshooting.md |
| Scope and roadmap, Benchmark | docs/roadmap.md |
| Disk Cleanup | docs/cleanup.md, docs/commands.md (existing) |

docs/remote.md and docs/keymap.md: only README links updated.
Checks: no broken relative links; tests/get/run.sh README checks ok; cargo test -p vr-config --test config --locked: 28 passed.

## Rule compliance
| Rule | Result |
|---|---|
| BASE-16 | pass |
| USER-21 | pass |
| Plain-language rule (user) | pass for README and the five new docs; older docs untouched |
| English only | pass |
