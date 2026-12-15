# DOC-B notes

Files: docs/commands.md (226 -> 150), docs/keymap.md (311 -> 246), docs/languages.md (97 -> 73).

Checks:
- vr-config `documented_keymap_examples_are_valid`: ok.
- vr-ide `docs_table_matches_the_registry`: see the report (build ran in the background).
- Link check: every `file.md#anchor` target resolves (commands.md#disk-cleanup, #calendar, keymap.md#terminal, in-file anchors).
- The generated table in commands.md is byte-identical (lines copied unchanged).
- Default-key list in keymap.md keeps every command and key; only wording shortened.

## Rule compliance

| Rule | Result |
|---|---|
| USER-25 | pass |
| USER-21 | pass |
| English only | pass |
| Links and anchors | pass |
| BASE-54 (scratch only in qa-artifacts/DOC-B) | pass |
