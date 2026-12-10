# vr-ide

- Commits: author `mvanvu <mvanvu@gmail.com>` (repo `.git/config` only); no AI attribution anywhere (no co-author trailer, "Generated with" line, session URL or 🤖).
- Build and test once per batch: finish every task, then one build + full test run; fix each failure in its own task, then rebuild and retest once.
- vr-ide code makes every decision it can (next task, retry, merge, defaults); the model only handles what code cannot (text, code, design), and vr-ide validates its answer.
