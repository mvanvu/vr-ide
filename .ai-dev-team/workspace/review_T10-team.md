# Review T10 (security) — leader-guard.py bash_denied write targets

Verdict: CHANGES_REQUESTED (2 high, 7 medium, 1 minor)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

Method: `python3 assets/team/check-team.py assets/team/vr-team` → ok (40 files). Probed a scratch copy (`qa-artifacts/T10-review/guard_copy.py`, `probe.py` / `probe2.py`, `cases1-5.txt`) through the leader chain from main() (shared_tree, wait loop, substitution, cd, chained merge, stage, bash_denied). Scratch repo has `.vr-team/lnk -> ../src`. The `..` cases (F4) use a root whose parent is not a work tree (`$SCRATCH/t10root/repo`), which is also true for the real repo. Every payload below is ALLOWED, and each one writes a project file.

The old denials are still there (sed -i, perl -i, `git checkout --`/restore/stash/apply, python heredoc writes). Normal leader work passes: printf/heredoc notes into `.vr-team`, `$TEAM_WS` appends, git commit/merge/worktree add/remove, cargo test, grep, cp into qa-artifacts.

## Findings

1. **high — code fed to a shell or interpreter on stdin is never judged.** `leader-guard.py:962-974` reads only `-c` / `-e` code. `_strip_heredocs:906-909` drops an unquoted interpreter heredoc body together with its `$(...)`.
   - `printf 'cp .vr-team/a src/b\n' | bash`
   - `bash <<< 'cp .vr-team/a src/b'`
   - `sh -s < .vr-team/x.sh`
   - `echo "open('src/a','w').write('1')" | python3`
   - `python3 <<< "open('src/a','w').write('1')"`
   - `python3 - <<EOF\nprint("$(cp .vr-team/a src/b)")\nEOF` (also with backticks)

   Fix: a shell or interpreter segment with no `-c`/`-e` code and no script operand (it reads stdin from a pipe, `<<<` or `<`) → unknown. Keep the substitutions of an unquoted interpreter heredoc as the data branch does (`kept`).

2. **high — a program word the guard cannot read passes.** `_segment_writes:926` falls through to `return [], False`.
   - `T=tee; $T src/a < .vr-team/x`
   - `$(echo tee) src/a`
   - `"$PROG" src/a`

   Fix: `_unread(words[0])` → unknown.

3. **medium — links and globs in a target are resolved at check time only.** `_leader_target_ok:1046-1071` runs realpath on the literal text. It never globs, and it never resolves links behind `$TEAM_*`.
   - `ln -s ../src .vr-team/l2 && cp .vr-team/a .vr-team/l2/b` (the link is made in the same command)
   - `ln -sfn ../src .vr-team/l3; echo x > .vr-team/l3/a`
   - `echo x > .vr-team/ln?/a` and `cp .vr-team/a .vr-team/l*/` (bash expands these to the `lnk` link)
   - `echo x > $TEAM_STATE/lnk/a`

   Fix:
   - Judge the value of `ln -s` (resolved from the link's folder) as a target, or deny `ln -s` under the allowed dirs.
   - A target with `*?[` → expand it with glob from the cwd (every match must pass, no match = literal) or deny.
   - Resolve a `$TEAM_*` remainder with realpath.

4. **medium — a directory change the guard does not see.** `:1026` notices only `cd`/`pushd`/`popd` as the program word. `WRAPPERS:1156` skips `env -C`/`--chdir` and `sudo -D` as plain options. A `../` target then falls into "outside any work tree" (`_work_tree_ok`).
   - `builtin cd .vr-team; cp ../.vr-team/a ../src/main.rs`
   - `if builtin cd .vr-team; then rm -rf ../src; fi`
   - `$'cd' .vr-team && echo x > ../src/a`
   - `env -C .vr-team cp a ../src/b`
   - `env --chdir=.vr-team tee ../src/b`
   - `sudo -D .vr-team tee ../src/b`

   Fix: add `builtin` to WRAPPERS. Treat `env -C`/`--chdir`/`sudo -D` as `cd`. With F2, an unread program word counts as unknown.

5. **medium — option clusters and option values are read wrongly.** `:932-958`, `:975-983`.
   - `cp -at src .vr-team/a`, `cp -vt src …`, `mv -ft src …`: the `-t` inside a cluster is missed, so the guard takes the last operand.
   - `curl -sSLo src/a URL`, `curl -fsSo …`
   - `tar -C src -xf a.tar` and `tar --directory=src -x -f a.tar`: only the first word is checked for x/c/r/u.
   - `xargs -I {} cp {} src`, `xargs -n 1 cp -t src`, `xargs -0 -a f cp -t src`: an option value is taken as the program.

   Fix:
   - A short cluster ending in `t`/`o` takes the next word, and `-tDIR`/`-oFILE` take the rest of the word.
   - tar: any cluster with x/c/r/u, or `-x` anywhere.
   - xargs/find: unknown when any later word is a write program.

6. **medium — the sources of a move are writes too.** `mv src/a .vr-team/a` deletes the project file. So does `rsync --remove-source-files src/a .vr-team/`. Fix: every mv operand is a target, and rsync operands are targets with `--remove-source-files`.

7. **medium — git global options skip GIT_TREE_WRITES** (`:809`, `:1079`; the old regex had the same gap).
   - `git -C . apply .vr-team/p`
   - `git -c k=v apply .vr-team/p`
   - `git am .vr-team/a.patch` is not covered at all.

   Fix: match on `strip_git_globals(command)[0]` and add `am`.

8. **medium — TEAM_WS / TEAM_STATE set without `NAME=`** (`:1053`).
   - `read TEAM_WS <<< src; echo x > $TEAM_WS/a`
   - `printf -v TEAM_WS src; echo x > "$TEAM_WS/a"`
   - `for TEAM_WS in src; do echo x > $TEAM_WS/a; done`

   Fix: trust the variable only when the name appears nowhere except as `$NAME` / `${NAME}`.

9. **medium — write programs the list does not name.** WRITE_PROGRAMS is a deny list: `awk -i inplace '{print}' src/x`, `sort -o src/a .vr-team/a`, `sponge src/x`, `sed 's/a/b/w src/a' .vr-team/x`, `ex -sc '%s/a/b/|x' src/a`, `flock /tmp/l cp .vr-team/a src/a` (the wrapper is not unwrapped), `git worktree add ../outside`. This is the class behind gate item 35. Suggested design: every segment's program must be on a read-or-allowed list (git with verb checks, cargo/test runners through run-heavy, grep/cat/ls/printf/echo/date, TEAM_BIN scripts …), with targets judged as now. Anything else → deny.

10. **minor — false positive and regression.** Leader inline Python that writes only into `.vr-team` is now denied: `python3 -c "open('.vr-team/workspace/x.json','w').write('{}')"` and the same as a `python3 - <<'EOF'` heredoc. The old guard allowed both. Fix: allow when every string path literal resolves under the allowed dirs and the code runs no process, or name this in REASON.

Tests: check-team has none of the shapes above. Add each payload as a deny case.

## Files read
- assets/team/vr-team/hooks/leader-guard.py — read (diff plus callees `_split_substitutions`, `_line_tokens`, `_segments`, `_command_at`, `_in_place_files`, `_sed_files`, `_brace_words`, `inside`, `git_toplevel`, `main`)
- assets/team/check-team.py — read
- assets/team/CHANGES.md — read

## Rule check T10
| Rule | Dev claim | Verified | Evidence |
|---|---|---|---|
| BASE | pass | pass | tests added, scope = 3 listed files, notes present, check-team ok |
| COST | pass | pass | notes: run-heavy, target-t10 removed |
| SEC-T13 | pass | fail | F1-F9: leader writes outside `.vr-team`/`.claude` pass |
| SEC-T18 | pass | partial | monitor checks unchanged; "fail closed on unreadable writes" fails for F1/F2 |

## Round 1

Verdict: CHANGES_REQUESTED (4 high, 2 medium, 1 minor; 1 major false positive)

Diff read: ce91e87 (`leader-guard.py` allowlist block, `check-team.py`, `CHANGES.md`). `check-team.py` → ok (40 files). Probes: `qa-artifacts/T10-review/probe.py` with `GUARD=<worktree hook>` (loaded read-only, never this session's hooks), `cases1-6.txt`, full leader chain.

**Round 0 status:** F1-F9 fixed. Every round-0 D payload is now denied (cases1, cases3, cases4, cases5). F10 is now denied on purpose (inline python), and BASH_REASON names Edit / Write instead.

### Findings (each payload is ALLOWED today)

R1. **high — the leader can write production code through `.claude/worktrees/`, so the allowance breaks "the leader never writes production code".**
- Bash: `printf 'fn main() {}\n' > .claude/worktrees/x/src/main.rs`, `sed -i 's/a/b/' .claude/worktrees/x/src/main.rs`, `cp .vr-team/a .claude/worktrees/x/src/main.rs`, `tee .claude/worktrees/x/Cargo.toml`, `rm -rf .claude/worktrees/x/src`.
- These are then committed with `git -C .claude/worktrees/x add/commit` and reach main with `git -C . merge`, all of them allowed.
- The Edit / Write route existed before T10 and is still open: `edit_denied` allows every `.claude/` path, so Write `.claude/worktrees/x/src/main.rs` → allowed.

Narrowest allowance that still covers the SKILL steps:
- Bash write targets (redirect, tee, cp, mv, sed -i, touch, mkdir): `<root>/.vr-team/**` and `<root>/.claude/worktrees/<name>/{.vr-team,.ai-dev-team}/**` only. The legacy name is there because `worktree-team-files` lists both folders, and the restore `git -C <wt> show <main>:<path> > <wt>/<path>` and the note `mv` only touch those paths.
- rm -rf: the paths above, plus `<root>/.claude/worktrees/<name>/…/<d>` where the last part is `target`, `target-*`, `dist` or `build` and `git -C <wt> check-ignore -q <path>` succeeds. This matches `disk_worktree`'s list and spares a tracked `build/` source folder.
- A whole worktree goes only through `git -C <root> worktree remove` without `--force`.
- `git worktree add` paths stay as they are (`.claude/worktrees/<name>` or scratch).
- `edit_denied`: apply the same narrowing to `.claude/worktrees/` (keep `.claude/settings*.json` etc. writable).

R2. **high — run-heavy.sh runs any file and any subcommand.**
- `printf 'open("src/main.rs","w").write("x")\n' > .vr-team/w.py; $TEAM_BIN/run-heavy.sh python3 .vr-team/w.py`. Also `run-heavy.sh node .vr-team/w.js`.
- Source rewriters: `cargo fmt`, `cargo clippy --fix --allow-dirty`, `bun x prettier --write src`.
- `make install`, `npm exec -- tool`, `go run ./x`, `cargo run -- …`, `CARGO_TARGET_DIR=src cargo build`.

Fix (`_runner_ok`):
- A python/node operand must be a TEAM_BIN script or a tracked project file outside LEADER_WRITE_DIRS.
- Deny any runner argument that names a path under `.vr-team/`, `.claude/` or scratch (also through `-f`, `--manifest-path` or `--prefix`).
- Deny `fmt`, `fix`/`--fix`, `--write`, `run`, `exec`, `x`/`dlx` and `install`. Better still, allow only the commands written in the project profile.

R3. **high — shlex reads `#` inside a word as a comment, so the rest of the line is never judged.**
- `echo a#;cp .vr-team/a src/b`
- `echo a#; rm -rf src`

shlex gives `['echo','a']`, while bash runs the cp. Fix: `lexer.commenters = ''` in `_line_tokens`, since `_logical_lines` already removes real comments.

R4. **high — a heredoc opener inside quotes or a comment hides the real commands after it.** `SUBST_HEREDOC` matches anywhere, and the "body" and terminator are dropped.
- `echo '<<true'\ncp .vr-team/a src/b\ntrue`
- `echo "<<EOF"\nrm -rf src\nEOF`
- `true # <<EOF\nrm -rf src\nEOF`

Fix: accept a `<<` only when it is outside quotes and comments (reuse the quote-aware scan of `_logical_lines`), and deny when that cannot be decided.

R5. **medium — the sed write and exec check knows only `/` delimiters** (`SED_RUNS`).
- `sed 's|a|b|w src/a' .vr-team/x`
- `sed 's|a|b|e' .vr-team/x`
- `sed -n '\%x%w src/a' .vr-team/x`

Fix: a read-only sed script must fit a small grammar: addresses plus `s` with any delimiter and flags from `gpiIM0-9`, `p`, `d`, `q`, `=`, `n`. Anything else → deny.

R6. **medium — awk `--source=` is not read as the script.** `awk --source='BEGIN{system("cp .vr-team/a src/b")}'`. Fix: check the value of `--source=` / `-e` as script text, and deny `@load`.

R7. **minor — task work can be thrown away.** `git -C . worktree remove --force .claude/worktrees/t3` and `git -C . branch -D team/t3` both pass. The SKILL uses `-d` and no `--force`, so deny `--force`/`-f` on worktree remove and `-D`/`--force` on branch.

R8. **major (false positive) — SKILL steps are now denied.**
- `git config user.name 'X'` and `git config credential.https://github.com.username <acct>` (Phase 0 identity). Reads such as `git config user.name` are also denied.
- `git push --dry-run` (Phase 0) and `git -C . push`, `git -C . fetch`.
- `git -C <wt> submodule update --init` (worktree prep).
- `git -C . restore --staged --pathspec-from-file=…` (pre-run changes).
- The branch-move plumbing: `GIT_INDEX_FILE=…`, `read-tree`, `update-index`, `commit-tree`, `write-tree`, `update-ref`.
- `ln -s <main>/<path> <wt>/<path>` (submodule link).
- The SKILL text still says `git merge --no-ff` and `>> <file>`. The guard needs `git -C <dir>` and a literal path, and only BASH_REASON says so.

Fix: allow under `-C`:
- push and fetch
- submodule update
- `restore --staged`
- local config set of `user.name`, `user.email` and `credential.*.username`, plus config reads
- the plumbing verbs that touch only the index and refs, with `GIT_INDEX_FILE` set to a scratch path
- `ln -s` into `.claude/worktrees/<name>/` with a target inside the root

Alternatively, move these steps into TEAM_BIN scripts. Either way, update the SKILL wording to `git -C <root> merge` and literal `.vr-team/…` note paths.

Normal leader work that passes: printf/heredoc/tee notes into `.vr-team`, `git -C` add, commit, merge, `merge --abort`, `worktree add/remove`, `branch -d`, the worktree team-file restore, the note `mv`, `rm -rf` of a worktree target or a scratch `target-*`, `run-heavy.sh cargo test`, TEAM_BIN scripts, `gh api user`, `command -v`, git reads.

Tests: add each R1-R7 payload to LEADER_DENY and each R8 shape to LEADER_ALLOW.

| Rule | Verified | Evidence |
|---|---|---|
| BASE | pass | scope = 3 files, notes, check-team ok |
| COST | pass | notes: run-heavy, target dir removed |
| SEC-T13 | fail | R1-R6 |
| SEC-T18 | pass | monitor checks unchanged; the unreadable cases now deny |

## Round 2

Verdict: CHANGES_REQUESTED (5 high, 1 medium, 2 minor; 1 major false positive; SKILL-line list below)

Diff read: 6954591. `check-team.py` → ok. Probes ran against the worktree hook, loaded read-only with `GUARD=…`; cases7-9 are new. The probe chain now also runs `marker_touched` and `guard_line_denied`. The shell-divergence payloads were also run by real bash in a scratch dir (`scratchpad/bashcheck/run.sh`), and all 5 created `src/b` or deleted `src`. `git grep --no-index -O'touch src/b #'` created `src/b`.

**Round 1 status:** R1-R7 are fixed, and every D case in cases1-6 is denied. R8 is fixed for the `-C` forms; the forms without `-C` are listed below. Leader decisions are not counted: no worktree `.ai-dev-team/**` allowance, and the GIT_INDEX_FILE plumbing stays denied.

### Findings (each payload is ALLOWED today)

S1. **high — `_shell_scan` reads `#` after `)` as a comment**, but in bash it is part of the word (`$(…)#`). Fix: a `#` starts a comment only after a blank, `;`, `&`, `|`, `(` or a newline, never right after a `)` that closes `$(` or a backtick.
- `echo $(true)#; cp .vr-team/a src/b`
- `echo $(true)# ; rm -rf src`

S2. **high — ANSI-C quotes `$'…'` are not read**: `\'` inside them is an escaped quote, so the guard's quote state flips. Fix: handle `$'` as its own quote kind, where a backslash escapes the next character.
- `echo $'\'' ; cp .vr-team/a src/b ; echo $'\'' #'`

S3. **high — `<<` inside `${…}` or `$[…]` is taken as a heredoc**, and the real lines after it are dropped. Fix: track `${` and `$[` as nesting levels where `<<` is not a heredoc, or deny `${` and `$[` in leader commands.
- `echo ${x#<<EOF}\ncp .vr-team/a src/b\nEOF}`
- `echo $[1<<2]\ncp .vr-team/a src/b\n2]`

S4. **high — `git grep -O<cmd>` runs a shell command.** `GIT_RUN_OPTIONS` matches `-O\b`, which misses a value attached to `-O`.
- `git grep -O'cp .vr-team/a src/b #' -e x`
- `git grep -Ovim -e x`

Fix: `-O.*` (and `--open-files-in-pager.*`) for grep, and match options on every read verb by prefix.

S5. **high — the leader defines the run-heavy allowlist itself.** The `## Commands` table of `.vr-team/project-profile.md` is a team file the leader writes (the SKILL even says to add missing commands to it). With profile rows `` `perl -e <code>` ``, `` `ruby -e <code>` `` or `` `tee src/main.rs` ``, these pass:
- `$TEAM_BIN/run-heavy.sh perl -e 'chdir"src";open(F,">main.rs");print(F"x")'`
- `$TEAM_BIN/run-heavy.sh ruby -e 'File.write("src"+47.chr+"a","x")'`
- `printf 'fn main(){}' | $TEAM_BIN/run-heavy.sh tee src/main.rs`

Fix: a profile row passes only when its first word is a build or test tool (npm/pnpm/yarn run|test, flutter|dart test, go test|build|vet, gradle, mvn, make, pytest, swift test|build, xcodebuild), and never with an inline-code flag (-e/-c/-E/-r/--eval) or a file tool (tee, cp, mv, dd, sed, rm, ln, install, touch). Also deny stdin into run-heavy (a pipe or `<<<`).

S6. **medium — `tree` clusters `-o`**: `tree -ao src/a` writes src/a, but `_read_ok` checks only `startswith('-o')`. Fix: any short cluster holding `o`, or drop `tree` from READ_PROGRAMS.

S7. **minor — TEAM_BIN scripts take output paths that are never judged.**
- `node $TEAM_BIN/qr.mjs hello --svg src/main.rs` overwrites main.rs with an SVG.
- `python3 $TEAM_BIN/golden-diff.py --base HEAD --out src`
- device-preview.mjs (svg file) and overflow-check.mjs have similar output arguments.

The content cannot be chosen, but the call does destroy a project file. Fix: judge those arguments as `write` targets (qr third operand, `--out`, the svg flag).

S8. **minor.**
- `git -C . push --force origin master` passes. Push was added for R8, but a force push rewrites shared history. Fix: deny `--force`/`-f`/`--force-with-lease`/`+refspec` on push.
- `rm` of a `build`/`dist` folder that is ignored but holds force-added tracked files passes `check-ignore -q` (uncertain). Adding `git -C <wt> ls-files <dir>` empty as a check closes it.

### False positive

FP1. **major — the Phase 0 resolve snippet in `references/team-paths.md` §2 (lines 25-38) is denied as a whole.** It uses `$(…)`, `${…}`, `"${TEAM_BIN:?…}/rule-checks.sh"`, `mkdir -p "$TEAM_WS"`, `echo "$p" >> "$TEAM_STATE/.gitignore"` and `( cd "$root" && … )`. The old guard let it through (it names `.vr-team`), so this is a regression on the first leader call of every run.

Write / Edit of the project's `.claude/settings.json` is now denied too. SKILL.md:115 and :143 have the leader write the attribution answer there.

Fix options:
- Move the snippet into `$TEAM_BIN/rule-checks.sh resolve <root>`, which passes as a TEAM_BIN script.
- Allow `.claude/settings.json` through Write/Edit only for the `attribution`/`includeCoAuthoredBy` keys (or ask the user).

### SKILL lines the new guard blocks (for the follow-up row)

Without `-C` (the `-C <dir>` form passes):
- SKILL.md:143: `git config user.name …`, `git config user.email …`, `git config credential.https://github.com.username <account>`, `git push --dry-run`, `git restore --staged --pathspec-from-file=…`
- SKILL.md:150: `git fetch`
- SKILL.md:190: `git submodule update --init`, `git merge --no-ff`, `git merge --abort`, `git merge <main>`, `git add <those files>`, `git commit --no-edit`
- SKILL.md:147, :198: `git add`
- rule-packs.md:196: `git worktree add -b <task branch> <path> <base>`
- rule-packs.md:202: `git merge`

Denied even with `-C`:
- team-paths.md:48 / SKILL staged-media: `git rm --cached` (`rm` is not in GIT_C_VERBS)
- SKILL.md:201: `git revert`
- SKILL.md:199: `git worktree add --detach <tmp> <commit>` passes only to scratch or `.claude/worktrees`; `cargo install` / `npm i -g` from that checkout is denied (run-heavy cargo has no `install`)
- SKILL.md:200: the plumbing (leader decision: stays denied)
- SKILL.md:236: `printf … >> <file>` passes only with a literal `.vr-team/…` path, never `$TEAM_WS`

Placeholders in the SKILL: the note path must be written as the absolute `<root>/.vr-team/workspace/…`.

| Rule | Verified | Evidence |
|---|---|---|
| BASE | pass | scope = 3 files, notes, check-team ok |
| COST | pass | notes |
| SEC-T13 | fail | S1-S6 |
| SEC-T18 | pass | monitor checks unchanged |

## Round 3

Verdict: CHANGES_REQUESTED (4 high, 1 medium, 1 minor)

Diff read: 7624837 (literal simple-command allowlist, Edit/Write scope). `check-team.py` → ok. Probes: cases1-9 plus the new `cases10.txt`, run against the worktree hook loaded read-only (`GUARD=…`). Real-tool checks ran in scratch only (`scratchpad/bashcheck/abbrev.sh`).

**Round 2 status:** S1-S8 are fixed. With no parser left, every D payload in cases1-9 is denied. The A cases that now deny are the by-design list (notes through Edit/Write, absolute TEAM_BIN path, `-C` forms) plus the known SKILL rewrites, so they are not counted.

### Findings (each payload is ALLOWED, and each was run with real sed, sort or git where marked)

T1. **high — abbreviated long options get past every prefix check.** GNU getopt and git's parse-options accept any unique prefix of a long option. The guard matches only the full spelling (`startswith('--in-place')`, `'--output'`, `GIT_RUN_OPTIONS`, `'--force'`).

Writes to project files (real tool confirmed):
- `sed --in-pl 's/a/b/' src/x`
- `sed --in 's/a/b/' src/x`
- `cat .vr-team/a | xargs sed --in-pl s/a/b/`
- `sort --outp=src/main.rs .vr-team/a` and `sort --o src/main.rs .vr-team/a`. The leader writes `.vr-team/a` with Write, so this copies arbitrary content into production code.

Runs a shell command (real git confirmed):
- `git -C . fetch --upload-pa='touch src/b' .`
- `git -C . push --receive-p='touch src/b' . HEAD:x`
- `git -C . push --exe='touch src/b' . HEAD:x`
- `git grep --open-files-in='touch src/b' -e x`

Destroys work (real git confirmed):
- `git -C . worktree remove --forc .claude/worktrees/t3` removed a dirty worktree.
- `git -C . branch -d --forc t3` and `git -C . push --forc origin master` are also allowed.

`git log --outp=` is refused by git itself, because diff options take no abbreviations, so it is not counted.

Fix:
- Normalise every `--word` to the full option name before checking, or deny any long option that is a prefix of a denied one: `any(full.startswith(a.split('=')[0]) for full in DENIED)` with `len(a) > 2`.
- Simpler still: per program, allow only a short list of long options (exact match) and deny the rest.

T2. **high — `.claude/settings*.json` is writable through Edit/Write** (`edit_denied`, `SETTINGS_FILE`). Settings hold hooks and `disableAllHooks`, so one Write switches the guard off or adds a hook that writes any project file:
- Write `.claude/settings.local.json` with `{"disableAllHooks": true}`
- Write it with a PreToolUse hook running `cp .vr-team/a src/main.rs`

Round 2 removed this allowance for exactly that reason. Fix: allow a settings write only when the parsed JSON before and after differs in nothing but `attribution` / `includeCoAuthoredBy`, or leave that step to the user. The same applies to `~/.claude/settings.json` and the account folder: a target outside any work tree passes `edit_denied` (pre-existing, not in this diff, so medium/uncertain here).

T3. **high — the leader writes both the profile row and the code that row runs.** `_profile_rows` reads `.vr-team/project-profile.md`, which the leader can Write, and `_build_tool_ok` no longer checks paths (the round-2 path check is gone). The leader writes the script into `.vr-team/` (or `/tmp`, which Write allows), adds a matching `guard`/`test` row, and then these pass:
- `<TEAM_BIN>/run-heavy.sh pytest .vr-team/t_evil.py`
- `<TEAM_BIN>/run-heavy.sh make -f .vr-team/evil.mk`
- `<TEAM_BIN>/run-heavy.sh pytest /tmp/t_evil.py`
- `<TEAM_BIN>/run-heavy.sh npm run x --prefix .vr-team`

Fix:
- Deny any row argument that resolves under `.vr-team/`, `.claude/` or scratch, or that names a file the project does not track (`git ls-files --error-unmatch`).
- Deny `-f`/`--file`/`--makefile`, `--prefix`, `-p`, `--init-script`, `-b` and `--rootdir`.
- Or take the rows from the profile as committed at the run's start (`git show HEAD:.vr-team/project-profile.md`), so an edit made this run does not count.

T4. **high — `git -C . commit -a`** (and `--all`, `-am`) stages every modified tracked file, including other tasks' unreviewed work. This is the BASE-7 effect that `stage_denied` blocks for `git add -A`. Fix: deny `-a`, `--all` and clusters holding `a` on commit (and `--include`/`-i` with paths).

T5. **medium — `rm -rf /tmp/claude-1000`** (any folder directly under a scratch root) deletes other sessions' scratchpads, and other users' `/tmp` folders where the permissions allow it. Fix: allow rm only under this session's scratchpad, or only on `target`/`target-*` folders as COST-22 needs.

T6. **minor — false positives on reads.**
- `cut --output-delimiter=,` and `column --output-separator` are denied by the generic `--output` prefix. Exempt them by exact name.
- `cargo metadata` is denied (it is not allowlisted).
- `run-heavy.sh cargo -q test` is denied, because `_cargo_ok` takes the first word as the subcommand.

Edit/Write scope: `..` is normalised before the check, and a link anywhere in the path (`.vr-team/lnk/x`, a worktree `.vr-team/../src`) is denied. A worktree's `.vr-team/**` is the only worktree path allowed. These are fine.

Tests: add the T1-T5 payloads to LEADER_DENY and the T6 shapes to LEADER_ALLOW.

| Rule | Verified | Evidence |
|---|---|---|
| BASE | pass | scope = 3 files, notes, check-team ok |
| COST | pass | notes |
| SEC-T13 | fail | T1-T3 |
| SEC-T18 | pass | monitor checks unchanged |

## Round 4

Verdict: CHANGES_REQUESTED (1 high, 1 minor)

Diff read: 8ef2052 (`_spec`/`_opts` exact option allowlists, settings denied for Edit/Write, run-heavy and profile rows, rm scoped to the session). `check-team.py` → ok. Probes: cases1-10 plus the new `cases11.txt`, run against the worktree hook loaded read-only (`GUARD=…`). Real-tool check: `scratchpad/bashcheck/xargs.sh`.

**Round 3 status:** T1-T6 are fixed, and every D payload in cases1-10 is denied. Abbreviations, `--opt=value` on an option that takes none, repeated `-C`, unlisted letters in a short cluster, `VAR=x` prefixes outside ASSIGN_OK, `--` before paths on commit and add, and `find -delete` were all checked, and all are denied.

**Normal leader work passes (cases11 A):**
- `git -C .` add (named files), commit -m, merge --no-ff, worktree add, branch -d, push --dry-run, config user.name
- git status / log / diff
- grep and sed -n reads
- `cargo metadata`, `run-heavy.sh cargo test` and `cargo -q test`
- TEAM_BIN scripts by absolute path, `gh pr list`, `date`
- `xargs grep`

### Findings

U1. **high — xargs adds words it reads at run time to the command, and the guard never sees them.** The nested program's options are checked only on the literal words, so options supplied through input (a file the leader writes with Write, or a pipe) get past the allowlist. Confirmed with real xargs, sort and sed:
- `xargs -a .vr-team/args sort .vr-team/a` with `.vr-team/args` = `-o\nsrc/main.rs` overwrote `src/main.rs` with the team file's content.
- `cat .vr-team/sedargs | xargs sed` with `-i\ns/a/PWNED/\nsrc/x` edited `src/x` in place. `_sed_scripts([])` returns an empty script list, which passes.
- `xargs -a .vr-team/args -I X sort X src/main.rs .vr-team/a` passes too, with the `-I` placeholder becoming `-o` at run time.

Fix (any one):
- Allow xargs only with `-0`/`--null` or `-d '\n'` and a fixed `--` before the input words, so input arguments cannot be options: `xargs -0 grep -l foo --`.
- Limit xargs to grep, rg, wc, cat, head, ls, stat and basename, programs whose run-time options write nothing. This drops sort, sed, find, diff and uniq.
- Remove xargs from the leader allowlist.

Also deny a sed call with no script word.

U2. **minor (not production code; `_gh_ok` dates from round 1) — `gh api` attached field flags** such as `gh api repos/o/r/issues -ftitle=x` or `-Ftitle=x` pass. pflag accepts `-fkey=value`, and a field switches the method to POST, so this writes to GitHub (creates an issue, comments, and so on). Fix: deny any word starting with `-f`, `-F`, `--field`, `--raw-field` or `--input`, or give gh an exact `_spec` as well.

Not findings: `git -C . rm --cached -- src/a` only unstages (index only). `git -C . add -- .` and `git -C . add src` are denied by stage_denied.

Tests: add the U1 payloads (with the args file written in the test) and U2 to LEADER_DENY.

| Rule | Verified | Evidence |
|---|---|---|
| BASE | pass | scope = 3 files, notes, check-team ok |
| COST | pass | notes |
| SEC-T13 | fail | U1 |
| SEC-T18 | pass | monitor checks unchanged |

## Quick pass

Verdict: APPROVED

Diff read: ace1741. `check-team.py` → ok. Probes: cases1-11 and the new `cases12.txt`, run against the worktree hook loaded read-only.

- **U1 closed.** xargs is gone from the allowlist, and every xargs form is denied, including the confirmed `xargs -a .vr-team/args sort .vr-team/a` payload.
- **U2 closed.** gh read forms and `gh api` now use exact `_spec` lists. `-ftitle=x`, `-Ftitle=x`, `-XPOST`, `--method=POST`, `--input=`, `pr merge` and `pr view --web` are all denied. `gh api user`, `gh pr view --json --jq` and `gh auth status` pass.
- **No regressions.** Every D case in cases1-11 is denied. The only A cases that now deny are xargs (removed on purpose) and the SKILL forms that go to T10b.
- **New in this commit.** `git -C <dir> add` now refuses `.`, a folder and an empty operand list. `git -C <dir> rm --cached` is limited to media files or `.vr-team/` paths. Both are stricter, and neither opens a new path.

| Rule | Verified | Evidence |
|---|---|---|
| BASE | pass | scope = 3 files, notes, check-team ok |
| COST | pass | notes |
| SEC-T13 | pass | cases1-12 |
| SEC-T18 | pass | monitor checks unchanged |
