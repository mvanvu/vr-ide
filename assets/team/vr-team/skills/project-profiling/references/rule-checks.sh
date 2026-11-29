#!/usr/bin/env bash
# Mechanical checks for ai-dev-team rules that a script can decide.
# Each violation is printed as "<RULE-ID> <file>:<line>: <text>"; the output is the
# evidence for that rule in the task notes (## Rule compliance) and in rule checks.
#
# Usage: $TEAM_BIN/rule-checks.sh <check> [args...]
#   arch [dir...]           ARCH-1    feature/page code importing headless or interaction libraries, or a template pack
#   list-storage [dir...]   LIST-4    list state (filters, sort, page, search) kept in web storage
#   commits [base]          BASE-7    AI attribution in commit messages of base..HEAD (default: upstream, else the
#                                     merge-base with the default branch), only when the project forbids it
#                                     (CLAUDE.md says so, or .claude/settings.json sets attribution to ""); an unknown
#                                     base exits 64
#   prerelease              TOOL-2    pre-release versions in package.json / pubspec.yaml dependencies
#   flutter-overflow <log>  COMPACT-6 "overflowed" in saved flutter test / run output
#   ai-look [dir...]        REAL-2/4  placeholder copy (lorem ipsum, John Doe, Acme) and gradient text (candidates)
#   all [base]              every check above except flutter-overflow
#   staged-media            BASE-7    images or video staged under .vr-team/ (they must stay git-ignored), and staged
#                                     media over ~200 KB elsewhere (a kept mockup);
#                                     run before every commit that includes team files
#   tracked-media           BASE-7    images or video already tracked under .vr-team/ (committed by an older
#                                     ignore file); `--fix` removes them from the index, the files stay on disk
#   env-drift [file]        not a check: keys of the example env file (.env.example, .env.dist, .env.sample)
#                           missing from .env (or [file]), keys only .env has, and non-secret keys whose value
#                           differs (names with PASS, SECRET, TOKEN, KEY, SALT, PRIVATE are skipped); prints
#                           key names, never values
#   build-id                not a check: prints one id of the working tree (HEAD + uncommitted changes +
#                           untracked files), equal for every agent on the same tree; screenshots record it
#   stray-team-files        not a check: team or third-party skill files left outside .vr-team/ (.superpowers/,
#                           _workspace*/, .claude/team/, mockup folders in the source tree); move them to $TEAM_WS
#   task-base <id>          not a check: records the tree as it is now (tracked + untracked, ignored files and
#                           .vr-team/ left out) as the start of task <id>, in .vr-team/workspace/.task-base/;
#                           uses a copy of the index, so the real index and the working tree are untouched
#   resolve [dir]           not a check: Phase 0 in one call: migrate-state, creates .vr-team/workspace, completes
#                           .vr-team/.gitignore, tracked-media --fix, env-drift, stray-team-files, then prints
#                           TEAM_BIN= / TEAM_STATE= / TEAM_WS= / TEAM_TOOLS= / REPO= (absolute) and a `plugin` line
#   restore-team-file <worktree> <path>
#                           not a check: resets a team file of a task worktree to the main tree's HEAD content (deletes
#                           it when the main HEAD lacks it); verdict gate 28
#   task-diff <id> [git diff options] [-- paths]
#   agent-context [project dir] [minutes]
#                           COST-16   context size (input + cache tokens of the last turn) and turn count of every
#                           agent of the newest leader session of the project (default: current dir) whose
#                           transcript changed in the last <minutes> (default 30); `HANDOVER` past 300k
#                           not a check: the diff from task <id>'s start to the tree now (new untracked files
#                           included); limit it to the task's files with `-- <paths>` when tasks run in parallel
#   related-tests <id> | -- <files...>
#                           not a check: test files that import or name a changed source file of task <id> (or of
#                           the files given after --), found by the file's name stem across every test file of the
#                           repository, not only the feature's test folder (COST-10); the developer runs this set
#                           and the notes show the list; with no task base recorded for <id> it warns on stderr
#                           and uses the uncommitted changes against HEAD (git diff HEAD + untracked files)
#   guard-coverage [profile]
#                           BASE-25: meta tests (test files that walk or glob the source tree, or are named like
#                           *guard*, *no_raw*, *lint*_test*, *convention*) that no line of the profile's
#                           "## Guard map" or guard command names by path or basename; profile defaults to
#                           $TEAM_STATE/project-profile.md, else .vr-team/project-profile.md
#   guard-line <notes> [profile]
#                           BASE-25: the task notes quote every part (split at && || ;) of the profile's guard
#                           command as written (a Commands row whose first cell starts with "guard", or a "guard:"
#                           line); a wrapper prefix is fine, a run narrowed to some files or one package is not
#   disk [repo] [min GB] [scratchpad]
#                           COST-22, USER-8: free space of the repository's filesystem (below <min GB>, default 20: no
#                           new worktree task) and what to remove, each with its exact command: linked worktrees whose
#                           branch is merged and have no uncommitted tracked changes, detached worktrees under
#                           .claude/worktrees or the scratchpad whose HEAD is merged (plain `git worktree remove`, no
#                           --force), >100 MB target / target-* / dist / build dirs of other merged clean worktrees, and
#                           target / target-* dirs in the scratchpad; never a worktree with untracked or uncommitted files,
#                           changed in the last 30 minutes, locked by a live agent pid, or on an unmerged branch; read
#                           only, it never deletes
#   worktree-base <worktree> [base ref]
#                           BASE (verdict gate 27): first-parent commits of the base (default: the main tree's HEAD)
#                           missing from the worktree's HEAD, oldest first with their commit dates; empty means the
#                           worktree starts on (or already merged) the current main branch; read only
#   worktree-team-files <worktree> [base ref]
#                           BASE (verdict gate 28): files under .vr-team/ (and the old .ai-dev-team/) that the branch changed since
#                           its merge-base with the base (default: the main tree's HEAD), plus uncommitted or untracked
#                           (not ignored) ones in the worktree; empty means no team file rides on the branch; read only
#   migrate-state [repo]    not a check (D110): renames the old state folder .ai-dev-team/ to .vr-team/ when only the
#                           old one exists (git mv when it holds tracked files, else mv; ignored files such as
#                           local.md move with it) and prints one line for the user; prints nothing when there is
#                           no old folder; exits 1 without moving anything when both exist or the old one is a link
#                           or a file (the leader asks the user, never merges; with both it lists the old folder's files), 2 when
#                           tracked files under the old folder are deleted on disk (named) or the move itself failed
#   review-coverage <id> <review file>
#                           BASE (verdict gate): changed files of task <id> that the review's "## Files read" table
#                           does not mark read (rows marked part or grep only do not count)
#   notes-table <notes> [ID | PACK-m..n ...]
#                           BASE (rule-packs.md §6, verdict gate 18): "## Rule compliance" rows whose first cell is not
#                           exactly one rule ID (a pack name, a list), a status other than pass / n-a, or no evidence;
#                           IDs that appear twice across rows and "n-a:" lines; each expected ID given (AC-3, AC-R11, or
#                           a range such as BASE-1..52) that is missing; a rule ID is PACK-n or PACK-<letter>n
# Exit: 0 no violation (or the check does not apply here), 1 violations found, 64 usage error.
# Portable to bash 3.2 (macOS): no mapfile, empty arrays expanded with ${a[@]+"${a[@]}"}.
set -u

SRC_EXT=(--include='*.ts' --include='*.tsx' --include='*.js' --include='*.jsx' --include='*.vue' --include='*.mjs')
SKIP_DIRS=(--exclude-dir=node_modules --exclude-dir=dist --exclude-dir=build --exclude-dir=.git --exclude-dir=coverage --exclude-dir=.vr-team)

# Prints grep hits prefixed with the rule ID; returns 1 when there were any.
report() {
  local rule="$1" hits="$2"
  if [ -n "$hits" ]; then
    printf '%s\n' "$hits" | sed "s|^|$rule |"
    return 1
  fi
  echo "$rule ok"
}

feature_dirs() {
  find . \( -name node_modules -o -name .git -o -name dist -o -name build -o -name .vr-team \) -prune -o \
    -type d \( -path '*/src/features' -o -path '*/src/pages' \) -print
}

source_dirs() {
  find . \( -name node_modules -o -name .git -o -name dist -o -name build -o -name .vr-team \) -prune -o \
    -type d -name src -print
}

check_arch() {
  local dirs=(${@+"$@"}) d
  if [ "${#dirs[@]}" -eq 0 ]; then
    while IFS= read -r d; do dirs+=("$d"); done < <(feature_dirs)
  fi
  if [ "${#dirs[@]}" -eq 0 ]; then echo "ARCH-1 n-a: no src/features or src/pages directory"; return 0; fi
  local libs="reka-ui|radix-ui|@radix-ui/[^'\"]+|react-aria-components|motion|motion/[^'\"]+|motion-v|vaul|vaul-vue|sonner|vue-sonner|@use-gesture/[^'\"]+|@tanstack/(vue|react)-(virtual|table)"
  # App template packs only, not any path that happens to contain /templates/.
  local templates="@/templates(/[^'\"]*)?|([^'\"]*/)?src/templates(/[^'\"]*)?"
  local hits
  # Comment lines and type-only imports carry no runtime dependency.
  hits=$(grep -rnE "${SRC_EXT[@]}" "${SKIP_DIRS[@]}" \
    "(from|import|require\()[[:space:]]*\(?['\"]($libs|$templates)['\"]" "${dirs[@]}" 2>/dev/null \
    | grep -vE '^[^:]+:[0-9]+:[[:space:]]*(//|\*|/\*|<!--|#)' \
    | grep -vE '^[^:]+:[0-9]+:[[:space:]]*import[[:space:]]+type[[:space:]{]')
  report ARCH-1 "$hits"
}

check_list_storage() {
  local dirs=(${@+"$@"}) d
  if [ "${#dirs[@]}" -eq 0 ]; then
    while IFS= read -r d; do dirs+=("$d"); done < <(source_dirs)
  fi
  if [ "${#dirs[@]}" -eq 0 ]; then echo "LIST-4 n-a: no src directory"; return 0; fi
  # Storage access on a line that names list state; column visibility is allowed in localStorage.
  local hits
  hits=$(grep -rnEi "${SRC_EXT[@]}" "${SKIP_DIRS[@]}" \
    "(localStorage|sessionStorage|useLocalStorage|useSessionStorage|useStorage)[^;]*(filter|sort|search|order|query|page|offset)" \
    "${dirs[@]}" 2>/dev/null | grep -viE "column|\.(spec|test)\.")
  report LIST-4 "$hits"
}

# The default branch: origin/HEAD, else main, else master; empty when none exists.
default_branch() {
  local ref
  ref=$(git symbolic-ref -q --short refs/remotes/origin/HEAD 2>/dev/null || true)
  for ref in $ref main master; do
    if git rev-parse --verify --quiet "$ref^{commit}" >/dev/null; then echo "$ref"; return 0; fi
  done
}

attribution_forbidden() {
  # The project forbids AI attribution when its settings blank the commit attribution or its CLAUDE.md says so.
  if [ -f .claude/settings.json ] && grep -Eq '"(commit|attribution)"[[:space:]]*:[[:space:]]*""' .claude/settings.json; then return 0; fi
  [ -f CLAUDE.md ] && grep -Eiq 'no ai attribution|without ai attribution|no .?co-authored-by|never .*co-authored-by' CLAUDE.md
}

check_commits() {
  git rev-parse --git-dir >/dev/null 2>&1 || { echo "BASE-7 n-a: not a git repository"; return 0; }
  attribution_forbidden || { echo "BASE-7 n-a: the project does not forbid AI attribution (its CLAUDE.md and settings say nothing against it)"; return 0; }
  local base="${1:-}" branch
  if [ -n "$base" ]; then
    if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null; then
      echo "BASE-7 error: unknown base $base"
      return 64
    fi
  else
    base=$(git rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null || true)
    if [ -z "$base" ]; then
      branch=$(default_branch)
      [ -n "$branch" ] && base=$(git merge-base HEAD "$branch" 2>/dev/null || true)
      # On the default branch itself the merge-base is HEAD: there is nothing to compare against.
      if [ -n "$base" ] && [ "$base" = "$(git rev-parse HEAD 2>/dev/null)" ]; then base=""; fi
    fi
    if [ -z "$base" ]; then echo "BASE-7 n-a: no base — pass one"; return 0; fi
  fi
  local hits
  # One output line per message line, prefixed with the commit's short hash.
  hits=$(git log "$base..HEAD" --format='%x1e%h%n%B' 2>/dev/null \
    | awk 'BEGIN { RS = "\036" } NF { n = split($0, l, "\n"); for (i = 2; i <= n; i++) if (l[i] != "") print l[1] ": " l[i] }' \
    | grep -Ei \
    "co-authored-by:.*(claude|anthropic|copilot|chatgpt|openai|cursor|gemini)|generated (with|by).*(claude|copilot|chatgpt|gemini|\bai\b)|noreply@anthropic\.com|🤖")
  report BASE-7 "$hits"
}

check_prerelease() {
  local files=() f hits=""
  while IFS= read -r f; do files+=("$f"); done < <(find . \( -name node_modules -o -name .git -o -name dist \
    -o -name build -o -name Pods -o -name .dart_tool -o -name vendor -o -path '*/android/app/build' -o -path '*/ios/Pods' \) -prune -o \
    -type f \( -name package.json -o -name pubspec.yaml \) -print)
  if [ "${#files[@]}" -eq 0 ]; then echo "TOOL-2 n-a: no package.json or pubspec.yaml"; return 0; fi
  # A pre-release tag anywhere in the version string: plain, after >=, <, ~, ^, or in an npm: alias.
  # The project's own top-level "version" (package.json) is not a dependency; a top-level
  # pubspec.yaml version has no indent and is never matched.
  local tags="(alpha|beta|rc|canary|next|nightly|dev|pre)"
  hits=$(grep -nEi "(\"[@a-z0-9_./-]+\":[[:space:]]*\"[^\"]*|^[[:space:]]+[a-z0-9_]+:[[:space:]]*[^#]*)[0-9]+\.[0-9]+\.[0-9]+-$tags" \
    "${files[@]}" /dev/null 2>/dev/null | grep -vE '^[^:]+:[0-9]+:[[:space:]]*"version"[[:space:]]*:')
  report TOOL-2 "$hits"
}

check_ai_look() {
  local dirs=(${@+"$@"}) d
  if [ "${#dirs[@]}" -eq 0 ]; then
    while IFS= read -r d; do dirs+=("$d"); done < <(source_dirs)
  fi
  if [ "${#dirs[@]}" -eq 0 ]; then echo "REAL n-a: no src directory"; return 0; fi
  local status=0 hits
  # Mocks, stories, tests and fixtures may hold placeholder data; example.com is the reserved
  # placeholder domain (RFC 2606) and is correct in placeholders.
  hits=$(grep -rnEi "${SRC_EXT[@]}" --include='*.html' --include='*.json' --include='*.dart' "${SKIP_DIRS[@]}" \
    --exclude-dir=__mocks__ --exclude-dir=__tests__ --exclude-dir=tests --exclude-dir=test --exclude-dir=fixtures \
    --exclude-dir=e2e --exclude='*.stories.*' --exclude='*.spec.*' --exclude='*.test.*' --exclude='*fixtures*' \
    "lorem ipsum|john doe|jane doe|acme (inc|corp)" "${dirs[@]}" 2>/dev/null \
    | grep -viE '(^|/)(__mocks__|__tests__|tests?|fixtures|e2e)/|\.(spec|test|stories)\.|fixtures')
  report REAL-2 "$hits" || status=1
  hits=$(grep -rnE "${SRC_EXT[@]}" --include='*.css' --include='*.scss' "${SKIP_DIRS[@]}" \
    "bg-clip-text[^\"']*text-transparent|text-transparent[^\"']*bg-clip-text|background-clip:[[:space:]]*text" "${dirs[@]}" 2>/dev/null)
  report REAL-4 "$hits" || status=1
  return "$status"
}

check_flutter_overflow() {
  local log="${1:-}"
  if [ -z "$log" ] || [ ! -f "$log" ]; then echo "usage: $0 flutter-overflow <log file>" >&2; return 64; fi
  report COMPACT-6 "$(grep -nE "overflowed by" "$log" /dev/null)"
}

sha1_stdin() {
  if command -v sha1sum >/dev/null 2>&1; then sha1sum | awk '{ print $1 }'
  elif command -v shasum >/dev/null 2>&1; then shasum -a 1 | awk '{ print $1 }'
  else openssl sha1 | awk '{ print $NF }'
  fi
}

# Same tree, same id: HEAD, the diff of tracked files against it and every untracked,
# non-ignored file (name and content, sorted). Outside git: the newest 200 file mtimes.
# The team's own output (.vr-team/, _workspace*, .claude/) is left out, so writing screenshots or
# notes does not change the id of the code under test.
build_id() {
  local top
  if top=$(git rev-parse --show-toplevel 2>/dev/null) && [ -n "$top" ]; then
    (
      cd "$top" || exit 1
      local listed=(--others)
      if git rev-parse --verify --quiet HEAD >/dev/null; then
        git rev-parse HEAD
        git -c core.quotepath=off diff --no-ext-diff --no-color --binary HEAD -- . ':(exclude)_workspace*' ':(exclude).claude' ':(exclude).vr-team'
      else
        echo "no-head"
        listed=(--cached --others)
      fi
      git ls-files -z "${listed[@]}" --exclude-standard -- . ':(exclude)_workspace*' ':(exclude).claude' ':(exclude).vr-team' | LC_ALL=C sort -z -u | while IFS= read -r -d '' f; do
        printf '%s\0' "$f"
        [ -f "$f" ] && cat "$f"
        printf '\0'
      done
    ) | sha1_stdin
  else
    local fmt=(-f '%m %N')
    if stat -c '%Y %n' . >/dev/null 2>&1; then fmt=(-c '%Y %n'); fi
    find . \( -name node_modules -o -name .git -o -name '_workspace*' -o -name .claude -o -name .vr-team \) -prune -o -type f -print0 \
      | xargs -0 stat "${fmt[@]}" 2>/dev/null | LC_ALL=C sort -k1,1nr -k2 | head -n 200 | sha1_stdin
  fi
}

check="${1:-}"
[ "$#" -gt 0 ] && shift
check_staged_media() {
  git rev-parse --git-dir >/dev/null 2>&1 || { echo "BASE-7 ok (not a git repository)"; return 0; }
  local hits
  hits=$(git diff --cached --name-only --diff-filter=AM -- .vr-team \
    | grep -iE '\.(png|jpe?g|webp|gif|mp4|webm)$' | sed 's|$|: staged image or video (git rm --cached it, fix .vr-team/.gitignore)|')
  # Elsewhere (a kept mockup, sample data), staged images and video over ~200 KB are reported for recompression.
  local f size big=""
  while IFS= read -r f; do
    [ -f "$f" ] || continue
    size=$(wc -c < "$f" | tr -d ' ')
    [ "$size" -gt 204800 ] && big="${big}${f}: staged media of $((size / 1024)) KB outside .vr-team (recompress to about 150 KB or reference an existing image)"$'\n'
  done < <(git diff --cached --name-only --diff-filter=AM | grep -v '^\.vr-team/' | grep -iE '\.(png|jpe?g|webp|gif|mp4|webm)$' || true)
  report BASE-7 "$(printf '%s\n%s' "$hits" "$big" | sed '/^$/d')"
}

check_tracked_media() {
  git rev-parse --git-dir >/dev/null 2>&1 || { echo "BASE-7 ok (not a git repository)"; return 0; }
  local hits
  hits=$(git ls-files -- .vr-team | grep -iE '\.(png|jpe?g|webp|gif|mp4|webm)$' || true)
  if [ -n "$hits" ] && [ "${1:-}" = "--fix" ]; then
    printf '%s\n' "$hits" | tr '\n' '\0' | xargs -0 git rm --cached -q --
    echo "BASE-7 fixed: $(printf '%s\n' "$hits" | wc -l | tr -d ' ') image/video file(s) removed from the index (kept on disk); commit the removal"
    return 0
  fi
  report BASE-7 "$(printf '%s' "$hits" | sed '/^$/d; s|$|: tracked image or video (tracked-media --fix)|')"
}

env_drift() {
  local env="${1:-.env}" example="" f
  for f in .env.example .env.dist .env.sample; do [ -f "$f" ] && { example="$f"; break; }; done
  if [ -z "$example" ]; then echo "env-drift n-a: no .env.example / .env.dist / .env.sample"; return 0; fi
  if [ ! -f "$env" ]; then echo "env-drift: $env missing; copy $example and fill in the secrets"; return 1; fi
  keys() { sed -n 's/^[[:space:]]*\(export[[:space:]]\{1,\}\)\{0,1\}\([A-Za-z_][A-Za-z0-9_]*\)=.*/\2/p' "$1" | LC_ALL=C sort -u; }
  pairs() { sed -n 's/^[[:space:]]*\(export[[:space:]]\{1,\}\)\{0,1\}\([A-Za-z_][A-Za-z0-9_]*\)=\(.*\)$/\2=\3/p' "$1" \
    | grep -viE '^[^=]*(PASS|SECRET|TOKEN|KEY|SALT|PRIVATE)[^=]*=' | LC_ALL=C sort -u; }
  local missing extra differs
  missing=$(LC_ALL=C comm -23 <(keys "$example") <(keys "$env"))
  extra=$(LC_ALL=C comm -13 <(keys "$example") <(keys "$env"))
  differs=$(LC_ALL=C comm -23 <(pairs "$example") <(pairs "$env") | sed 's/=.*//' \
    | LC_ALL=C comm -12 - <(keys "$env"))
  if [ -z "$missing" ] && [ -z "$extra" ] && [ -z "$differs" ]; then echo "env-drift ok: $env matches the keys of $example"; return 0; fi
  [ -n "$missing" ] && printf '%s\n' "$missing" | sed "s|^|env-drift missing in $env (present in $example): |"
  [ -n "$extra" ] && printf '%s\n' "$extra" | sed "s|^|env-drift only in $env: |"
  [ -n "$differs" ] && printf '%s\n' "$differs" | sed "s|^|env-drift value differs from $example (may be a local choice): |"
  [ -n "$missing" ] && return 1
  return 0
}

stray_team_files() {
  local hits="" d
  for d in .superpowers _workspace .claude/team; do [ -e "$d" ] && hits="$hits$d/: move to \$TEAM_WS (team-paths.md §4)"$'\n'; done
  for d in _workspace_*; do [ -e "$d" ] && hits="$hits$d/: move to \$TEAM_STATE"$'\n'; done
  # Mockup code inside a source tree (lib/mockup*, src/mockup*, apps/*/lib/mockup*): stage-1 drafts belong in $TEAM_WS/mockups.
  while IFS= read -r d; do [ -n "$d" ] && hits="$hits$d: mockup code in the source tree (DESIGN-14)"$'\n'; done \
    < <(find . -path ./node_modules -prune -o -path ./.git -prune -o -path ./.vr-team -prune -o -type d \
        \( -path '*/lib/mockup*' -o -path '*/src/mockup*' \) -print 2>/dev/null | head -20)
  if [ -z "$hits" ]; then echo "stray-team-files ok"; return 0; fi
  printf '%s' "$hits" | sed '/^$/d; s|^|stray-team-files |'
  return 1
}

task_tree() {
  # Writes the current tree (tracked + untracked, ignored files and .vr-team/ excluded) to the object store
  # through a copy of the index, and prints its id. The real index and the working tree are not changed.
  local idx tmp tree
  idx=$(git rev-parse --git-path index)
  tmp=$(mktemp "${TMPDIR:-/tmp}/ai-dev-team-index.XXXXXX") || return 2
  if [ -f "$idx" ]; then cp "$idx" "$tmp"; else rm -f "$tmp"; fi
  GIT_INDEX_FILE="$tmp" git add -A -- . ':(exclude).vr-team' >/dev/null 2>&1
  tree=$(GIT_INDEX_FILE="$tmp" git write-tree)
  rm -f "$tmp"
  echo "$tree"
}

task_base() {
  local id="${1:-}" dir=.vr-team/workspace/.task-base tree
  [ -n "$id" ] || { echo "usage: $0 task-base <task id>" >&2; return 64; }
  git rev-parse --git-dir >/dev/null 2>&1 || { echo "task-base n-a: not a git repository"; return 0; }
  mkdir -p "$dir"
  tree=$(task_tree) || return 2
  echo "$tree" > "$dir/$id"
  echo "task-base $id $tree"
}

agent_context() {
  local dir="${1:-$PWD}" minutes="${2:-30}"
  python3 - "$dir" "$minutes" <<'PY'
import json, os, sys, time, glob
d, minutes = os.path.abspath(sys.argv[1]), float(sys.argv[2])
base = os.path.expanduser(os.environ.get("CLAUDE_CONFIG_DIR", "~/.claude"))
proj = os.path.join(base, "projects", d.replace("/", "-").replace(".", "-"))
sessions = sorted(glob.glob(proj + "/*.jsonl"), key=os.path.getmtime)
if not sessions:
    print(f"agent-context: no sessions under {proj}"); sys.exit(64)
sub = os.path.join(sessions[-1][:-6], "subagents")
now, rows = time.time(), 0
for f in sorted(glob.glob(sub + "/agent-*.jsonl"), key=os.path.getmtime):
    if now - os.path.getmtime(f) > minutes * 60:
        continue
    ctx = turns = 0; desc = ""
    meta = f[:-6] + ".meta.json"
    if os.path.exists(meta):
        try: desc = json.load(open(meta)).get("description", "")
        except Exception: pass
    for line in open(f):
        try: m = json.loads(line).get("message") or {}
        except Exception: continue
        if isinstance(m, dict) and m.get("role") == "assistant" and m.get("usage"):
            u = m["usage"]; turns += 1
            ctx = u.get("input_tokens", 0) + u.get("cache_read_input_tokens", 0) + u.get("cache_creation_input_tokens", 0)
    flag = " HANDOVER" if ctx >= 300000 else ""
    age = int((now - os.path.getmtime(f)) / 60)
    print(f"agent-context {os.path.basename(f)[6:-6]} {ctx // 1000}k turns={turns} idle={age}m {desc}{flag}")
    rows += 1
print(f"agent-context summary: {rows} agent(s) active in the last {int(minutes)} min")
PY
}

task_diff() {
  local id="${1:-}" dir=.vr-team/workspace/.task-base base
  [ -n "$id" ] || { echo "usage: $0 task-diff <task id> [git diff options] [-- paths]" >&2; return 64; }
  shift
  base=$(cat "$dir/$id" 2>/dev/null) || { echo "task-diff: no base for $id; the leader records it with task-base when the task starts" >&2; return 64; }
  git diff "$base" "$(task_tree)" ${@+"$@"}
}

related_tests() {
  local files f stem tests
  if [ "${1:-}" = "--" ]; then shift; files=$(printf '%s\n' "$@")
  elif [ -n "${1:-}" ] && [ -f ".vr-team/workspace/.task-base/$1" ]; then files=$(task_diff "$1" --name-only) || return 64
  elif [ -n "${1:-}" ]; then
    git rev-parse --git-dir >/dev/null 2>&1 || { echo "related-tests: not a git repository and no task base for $1" >&2; return 64; }
    # On stderr: written before the sorted list, and the list on stdout stays file paths only.
    echo "related-tests: no task base for $1 — using uncommitted changes against HEAD" >&2
    files=$( { git diff --name-only HEAD 2>/dev/null; git ls-files --others --exclude-standard; } | grep -v '^\.vr-team/' | sort -u)
  else echo "usage: $0 related-tests <task id> | -- <files...>" >&2; return 64; fi
  tests=$( { git ls-files; git ls-files --others --exclude-standard; } 2>/dev/null |
    grep -v '^\.vr-team/' |
    grep -E '(^|/)(test|tests|spec|__tests__|integration_test)/|_test\.[a-z]+$|\.(test|spec)\.[a-z]+$|Test\.[a-z]+$|(^|/)test_[^/]+\.py$' |
    sort -u)
  [ -n "$tests" ] || return 0
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    printf '%s\n' "$tests" | grep -qxF "$f" && { echo "$f"; continue; }
    stem=$(basename "$f"); stem=${stem%.*}
    [ ${#stem} -ge 3 ] || continue
    printf '%s\n' "$tests" | while IFS= read -r t; do
      [ -f "$t" ] && grep -qwF "$stem" "$t" 2>/dev/null && echo "$t"
    done
  done <<EOF_FILES
$files
EOF_FILES
}

# Test files of the repository (tracked + untracked, or every file outside git), team and build folders left out.
test_files() {
  local all
  if git rev-parse --git-dir >/dev/null 2>&1; then
    all=$( { git ls-files; git ls-files --others --exclude-standard; } 2>/dev/null)
  else
    all=$(find . \( -name node_modules -o -name vendor -o -name .git -o -name dist -o -name build -o -name coverage \
      -o -name .dart_tool -o -name .vr-team -o -name Pods \) -prune -o -type f -print 2>/dev/null | sed 's|^\./||')
  fi
  printf '%s\n' "$all" |
    grep -vE '(^|/)(\.vr-team|node_modules|vendor|dist|build|coverage|\.dart_tool|Pods)/' |
    grep -E '(^|/)(test|tests|spec|__tests__|integration_test)/|_test\.[a-z]+$|\.(test|spec)\.[a-z]+$|Test\.[a-z]+$|(^|/)test_[^/]+\.py$' |
    sort -u
}

guard_coverage() {
  # Meta tests (tests that scan the source tree instead of exercising code) that neither the profile's
  # "## Guard map" nor its guard command names, by path or basename (BASE-25).
  local profile="${1:-}" text tests t base hits="" count=0 total=0
  if [ -z "$profile" ]; then
    if [ -n "${TEAM_STATE:-}" ] && [ -f "$TEAM_STATE/project-profile.md" ]; then profile="$TEAM_STATE/project-profile.md"
    else profile=.vr-team/project-profile.md; fi
  fi
  [ -f "$profile" ] || { echo "usage: $0 guard-coverage [profile]  (no profile at $profile)" >&2; return 64; }
  # Guard text: the "## Guard map" section, a front-matter "guard:" line and Commands rows whose purpose starts with guard.
  text=$(awk '
    /^## Guard map/ { g = 1; print; next }
    /^## / { g = 0 }
    g { print; next }
    /^[[:space:]]*guard[[:space:]]*:/ { print; next }
    /^\|[[:space:]]*`?guard/ { print }' "$profile")
  tests=$(test_files)
  local walkers='listSync\([^)]*recursive|Directory\([^)]*\)\.(list|listSync)\(|readdirSync|readdir\(|globSync|fast-glob|\bglob\(|os\.walk\(|\.rglob\(|glob\.glob\(|RecursiveDirectoryIterator|scandir\(|filepath\.Walk|WalkDir|Files\.walk\('
  while IFS= read -r t; do
    [ -n "$t" ] && [ -f "$t" ] || continue
    base=$(basename "$t")
    if ! printf '%s\n' "$base" | grep -qiE 'no_raw|guard|lint.*_test|convention' &&
       ! grep -qE "$walkers" "$t" 2>/dev/null; then continue; fi
    total=$((total + 1))
    printf '%s\n' "$text" | grep -qF -e "$t" -e "$base" && continue
    hits="${hits}guard-coverage uncovered: $t"$'\n'
    count=$((count + 1))
  done <<EOF_T
$tests
EOF_T
  printf '%s' "$hits"
  if [ "$count" -gt 0 ]; then
    echo "guard-coverage: $count of $total meta test(s) not named in the Guard map or guard command of $profile"
    return 1
  fi
  echo "guard-coverage ok: $total meta test(s), all named in $profile"
}

guard_line() {
  # The guard counts only when the notes quote every part of the profile's guard command as written (BASE-25):
  # parts split at && / || / ; may sit on separate lines or behind a wrapper such as run-heavy.sh, but a part
  # narrowed to some files or one package does not match.
  local notes="${1:-}" profile="${2:-}" cmds c part missing
  if [ -z "$profile" ]; then
    if [ -n "${TEAM_STATE:-}" ] && [ -f "$TEAM_STATE/project-profile.md" ]; then profile="$TEAM_STATE/project-profile.md"
    else profile=.vr-team/project-profile.md; fi
  fi
  [ -f "$notes" ] && [ -f "$profile" ] || { echo "usage: $0 guard-line <notes> [profile]" >&2; return 64; }
  cmds=$(awk -F'`' '
    /^\|[[:space:]]*guard/ && NF >= 3 { print $2; next }
    /^[[:space:]]*guard[[:space:]]*:/ { sub(/^[[:space:]]*guard[[:space:]]*:[[:space:]]*/, ""); gsub(/`/, ""); if ($0 != "") print }' "$profile")
  [ -n "$cmds" ] || { echo "BASE-25 n-a: no guard command in $profile"; return 0; }
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    missing=""
    while IFS= read -r part; do
      [ -n "$part" ] || continue
      grep -qF -- "$part" "$notes" || missing="${missing}  ${part}"$'\n'
    done <<EOF_P
$(printf '%s\n' "$c" | awk '{ gsub(/[[:space:]]*(&&|\|\||;)[[:space:]]*/, "\n"); print }' | sed 's/^[[:space:]]*//; s/[[:space:]]*$//')
EOF_P
    [ -z "$missing" ] && { echo "BASE-25 ok: $c"; return 0; }
  done <<EOF_G
$cmds
EOF_G
  echo "BASE-25 $notes: the profile guard is not quoted as written (narrowed or not run); parts missing:"
  printf '%s' "$missing"
  return 1
}

disk_check() {
  # COST-22 / USER-8, read only: free space of the repository's filesystem and what may be deleted to get it back:
  # build output of merged worktrees, merged clean worktrees, detached install / post-merge scratch worktrees and
  # target dirs in the session scratchpad. It prints the removal command per item; it never deletes anything.
  local repo="${1:-.}" min_gb="${2:-20}" scratch="${3:-}" free_kb free_gb status=0 line
  local wt="" head="" branch="" detached=0 locked=0 lockmsg="" have=0
  git -C "$repo" rev-parse --git-dir >/dev/null 2>&1 || { echo "usage: $0 disk [repo] [min free GB] [scratchpad]" >&2; return 64; }
  repo=$(git -C "$repo" rev-parse --show-toplevel)
  if [ -n "$scratch" ]; then
    scratch=$(cd "$scratch" 2>/dev/null && pwd -P) || scratch=""
    # Never the filesystem root, the repository or a parent of it.
    case "$scratch" in ''|/) scratch="" ;; esac
    [ -n "$scratch" ] && case "$repo/" in "$scratch"/*) scratch="" ;; esac
  fi
  free_kb=$(df -Pk "$repo" 2>/dev/null | awk 'NR == 2 { print $4 }')
  case "$free_kb" in ''|*[!0-9]*) free_gb="" ;; *) free_gb=$((free_kb / 1048576)) ;; esac
  DISK_TOTAL_KB=0
  while IFS= read -r line; do
    case "$line" in
      "worktree "*)
        [ "$have" -eq 1 ] && { disk_worktree "$repo" "$wt" "$head" "$branch" "$detached" "$locked" "$lockmsg" "$scratch" || status=1; }
        wt="${line#worktree }"; head=""; branch=""; detached=0; locked=0; lockmsg=""; have=1 ;;
      "HEAD "*) head="${line#HEAD }" ;;
      "branch "*) branch="${line#branch refs/heads/}" ;;
      detached) detached=1 ;;
      locked*) locked=1; lockmsg="${line#locked}" ;;
    esac
  done <<EOF_W
$(git -C "$repo" worktree list --porcelain)
EOF_W
  [ "$have" -eq 1 ] && { disk_worktree "$repo" "$wt" "$head" "$branch" "$detached" "$locked" "$lockmsg" "$scratch" || status=1; }
  disk_scratch_targets "$scratch" || status=1
  [ "$DISK_TOTAL_KB" -gt 0 ] && echo "COST-22 removable output and worktrees hold $((DISK_TOTAL_KB / 1024)) MB"
  if [ -z "$free_gb" ]; then
    echo "COST-22 disk: unknown free space (df printed no number for $repo) — check it by hand"
  elif [ "$free_gb" -lt "$min_gb" ]; then
    echo "COST-22 disk: ${free_gb}G free (below ${min_gb}G) — waiting: start no new worktree task"
    status=1
  else
    echo "COST-22 disk: ${free_gb}G free — ok"
  fi
  return "$status"
}

# disk_scratch_targets <scratchpad>: target / target-* directories (compiled output) in the scratchpad that no
# process wrote to in the last 5 minutes; returns 1 when it printed any.
disk_scratch_targets() {
  local scratch="$1" d kb shown=0
  [ -n "$scratch" ] || return 0
  while IFS= read -r d; do
    [ -n "$d" ] || continue
    [ -z "$(find "$d" -mmin -5 -print -quit 2>/dev/null)" ] || continue
    kb=$(du -sk "$d" 2>/dev/null | awk '{ print $1 }')
    [ -n "$kb" ] && [ "$kb" -gt 0 ] || continue
    echo "COST-22 scratchpad build output: $d $((kb / 1024)) MB — remove: rm -rf -- $(printf '%q' "$d")"
    DISK_TOTAL_KB=$((DISK_TOTAL_KB + kb)); shown=1
  done <<EOF_T
$(find "$scratch" -maxdepth 4 -type d \( -name target -o -name 'target-*' \) -prune -print 2>/dev/null)
EOF_T
  [ "$shown" -eq 0 ]
}

# disk_worktree <main tree> <worktree> <HEAD> <branch> <detached 0|1> <locked 0|1> <lock text> <scratchpad>:
# lists a linked worktree that is safe to remove whole (merged branch, or a detached scratch worktree under
# .claude/worktrees or the scratchpad whose HEAD is merged), else the build-output directories (target, target-*,
# dist, build) over 100 MB of a merged one. Never listed: a worktree with any uncommitted change or untracked file
# (ignored build output excepted), one locked by a live agent, or one whose HEAD or index changed in the last 30
# minutes (a task just started). The whole-worktree command has no --force, so git itself refuses on dirty files.
# Returns 1 when it printed any.
disk_worktree() {
  local repo="$1" wt="$2" head="$3" branch="$4" detached="$5" locked="$6" lockmsg="$7" scratch="$8" d kb shown=0 pid unlock="" gd qwt qrepo
  [ -n "$wt" ] && [ "$wt" != "$repo" ] && [ -d "$wt" ] && [ -n "$head" ] || return 0
  git -C "$repo" merge-base --is-ancestor "$head" HEAD 2>/dev/null || return 0
  qwt=$(printf '%q' "$wt"); qrepo=$(printf '%q' "$repo")
  if [ "$locked" -eq 1 ]; then
    # Locked by an agent: only a lock naming a pid that is gone is stale; any other lock stays.
    pid=$(printf '%s' "$lockmsg" | sed -n 's/.*pid[[:space:]:=]*\([0-9][0-9]*\).*/\1/p' | head -n 1)
    if [ -z "$pid" ] || kill -0 "$pid" 2>/dev/null; then
      echo "COST-22 skipped $wt: locked (agent running or lock owner unknown)"
      return 0
    fi
    unlock="git -C $qrepo worktree unlock $qwt && "
  fi
  # Uncommitted changes or untracked (not ignored) files: a running task, or work not saved anywhere else.
  if [ -n "$(git --no-optional-locks -C "$wt" status --porcelain --untracked-files=normal 2>/dev/null | head -n 1)" ]; then
    echo "COST-22 skipped $wt: uncommitted or untracked files (a running task)"
    return 0
  fi
  gd=$(git -C "$wt" rev-parse --absolute-git-dir 2>/dev/null)
  if [ -z "$gd" ] || [ -n "$(find "$gd/HEAD" "$gd/index" -mmin -30 -print -quit 2>/dev/null)" ]; then
    echo "COST-22 skipped $wt: HEAD or index changed in the last 30 minutes (a task just started)"
    return 0
  fi
  if [ "$detached" -eq 1 ]; then
    d=""
    case "$wt" in "$repo"/.claude/worktrees/*) d=scratch ;; esac
    [ -n "$scratch" ] && case "$wt" in "$scratch"/*) d=scratch ;; esac
    if [ "$d" = scratch ]; then
      kb=$(du -sk "$wt" 2>/dev/null | awk '{ print $1 }')
      echo "COST-22 detached worktree: $wt $(( ${kb:-0} / 1024 )) MB — remove: ${unlock}git -C $qrepo worktree remove $qwt"
      DISK_TOTAL_KB=$((DISK_TOTAL_KB + ${kb:-0}))
      return 1
    fi
  elif [ -n "$branch" ]; then
    # A branch that never got a commit (only its creation in the reflog) is a task that has just started.
    if [ "$(git -C "$repo" reflog show --format=%gs "refs/heads/$branch" 2>/dev/null | wc -l | tr -d ' ')" -gt 1 ]; then
      kb=$(du -sk "$wt" 2>/dev/null | awk '{ print $1 }')
      echo "COST-22 merged worktree: $wt (branch $branch) $(( ${kb:-0} / 1024 )) MB — remove: ${unlock}git -C $qrepo worktree remove $qwt && git -C $qrepo branch -d $(printf '%q' "$branch")"
      DISK_TOTAL_KB=$((DISK_TOTAL_KB + ${kb:-0}))
      return 1
    fi
  fi
  while IFS= read -r d; do
    d="${d%/}"
    case "${d##*/}" in target|target-*|dist|build) ;; *) continue ;; esac
    kb=$(du -sk "$wt/$d" 2>/dev/null | awk '{ print $1 }')
    [ -n "$kb" ] && [ "$kb" -ge 102400 ] || continue
    echo "COST-22 merged worktree build output: $wt/$d $((kb / 1024)) MB — remove: rm -rf -- $(printf '%q' "$wt/$d")"
    DISK_TOTAL_KB=$((DISK_TOTAL_KB + kb)); shown=1
  done <<EOF_D
$(git -C "$wt" ls-files -o -i --exclude-standard --directory 2>/dev/null | grep '/$')
EOF_D
  [ "$shown" -eq 0 ]
}

worktree_base() {
  # Verdict gate 27, read only: a worktree task must start on the main branch's current HEAD (a worktree made by
  # the agent tool can start at the session's start commit). Prints the base's first-parent commits the worktree
  # lacks, oldest first, so the leader can tell a stale start from merges made after the task began.
  local wt="${1:-}" base="${2:-}" main label head missing n
  [ -n "$wt" ] && git -C "$wt" rev-parse --git-dir >/dev/null 2>&1 ||
    { echo "usage: $0 worktree-base <worktree> [base ref]" >&2; return 64; }
  if [ -z "$base" ]; then
    main=$(git -C "$wt" worktree list --porcelain | awk 'NR == 1 { sub(/^worktree /, ""); print; exit }')
    base=$(git -C "$main" rev-parse HEAD) || return 64
    label="the main tree's HEAD ($(git -C "$main" rev-parse --abbrev-ref HEAD) $(git -C "$main" rev-parse --short HEAD))"
  else
    label="$base"
    base=$(git -C "$wt" rev-parse --verify "$base^{commit}" 2>/dev/null) ||
      { echo "usage: $0 worktree-base <worktree> [base ref]: unknown ref $label" >&2; return 64; }
  fi
  head=$(git -C "$wt" rev-parse HEAD)
  missing=$(git -C "$wt" log --first-parent --reverse --format='  %h %cI %s' "$head..$base")
  if [ -z "$missing" ]; then
    echo "BASE worktree-base $wt: contains $label — ok"
    return 0
  fi
  n=$(printf '%s\n' "$missing" | wc -l | tr -d ' ')
  echo "BASE worktree-base $wt: $n first-parent commit(s) of $label missing (merge-base $(git -C "$wt" merge-base "$head" "$base" | cut -c1-7)), oldest first:"
  printf '%s\n' "$missing"
  return 1
}

worktree_team_files() {
  # Verdict gate 28, read only: team files (task notes, capabilities.md) belong to the main tree; one committed or
  # left in a worktree collides with the main tree's copy when the branches are merged either way.
  # The old state folder name (D110) is checked too: a branch made before the rename can still carry files there.
  local wt="${1:-}" base="${2:-}" main label committed working all legacy=.ai-dev-team
  [ -n "$wt" ] && git -C "$wt" rev-parse --git-dir >/dev/null 2>&1 ||
    { echo "usage: $0 worktree-team-files <worktree> [base ref]" >&2; return 64; }
  if [ -z "$base" ]; then
    main=$(git -C "$wt" worktree list --porcelain | awk 'NR == 1 { sub(/^worktree /, ""); print; exit }')
    base=$(git -C "$main" rev-parse HEAD) || return 64
    label="the main tree's HEAD"
  else
    label="$base"
    base=$(git -C "$wt" rev-parse --verify "$base^{commit}" 2>/dev/null) ||
      { echo "usage: $0 worktree-team-files <worktree> [base ref]: unknown ref $label" >&2; return 64; }
  fi
  committed=$(git -C "$wt" diff --name-only "$(git -C "$wt" merge-base HEAD "$base")" HEAD -- .vr-team "$legacy" |
    sed 's/^/  committed  /')
  working=$(git -C "$wt" status --porcelain --untracked-files=all -- .vr-team "$legacy" | sed 's/^\(..\) /  working \1 /')
  all=$(printf '%s\n%s\n' "$committed" "$working" | sed '/^$/d')
  if [ -z "$all" ]; then
    echo "BASE worktree-team-files $wt: no team file on the branch (vs $label) — ok"
    return 0
  fi
  echo "BASE worktree-team-files $wt: team files on the branch (vs $label) — move them to the main tree, then reset them here:"
  printf '%s\n' "$all"
  return 1
}

migrate_state() {
  # D110: the team state folder was renamed from .ai-dev-team/ to .vr-team/. Runs before the resolve snippet
  # creates .vr-team/, so an old folder is renamed whole (local.md and other ignored files go with it) and two
  # folders are never merged: when both exist the leader stops and asks the user which one to keep.
  local repo="${1:-.}" old=.ai-dev-team new=.vr-team tracked deleted
  [ -d "$repo" ] || { echo "usage: $0 migrate-state [repo]: no such directory $repo" >&2; return 64; }
  if [ ! -e "$repo/$old" ] && [ ! -L "$repo/$old" ]; then
    return 0
  fi
  if [ -L "$repo/$old" ] || [ ! -d "$repo/$old" ]; then
    echo "migrate-state $repo: $old is not a plain directory (a link or a file); ask the user, nothing was moved" >&2
    return 1
  fi
  if [ -e "$repo/$new" ] || [ -L "$repo/$new" ]; then
    # After a migration the old folder usually comes back only through a stale path (a profile command, a config
    # line, an old note); naming its files lets the user see that and decide. Never merged here.
    echo "migrate-state $repo: both $old/ and $new/ exist; ask the user which one to keep, nothing was moved or merged" >&2
    echo "  files in $old/ (often recreated by a stale $old/ path; find it with: git -C '$repo' grep -n -F '$old/'):" >&2
    (cd "$repo" && find "$old" -type f 2>/dev/null | LC_ALL=C sort | head -n 20 | sed 's/^/    /') >&2
    [ "$(cd "$repo" && find "$old" -type f 2>/dev/null | wc -l | tr -d ' ')" -gt 20 ] && echo "    ..." >&2
    return 1
  fi
  tracked=$(git -C "$repo" ls-files -- "$old" 2>/dev/null | wc -l | tr -d ' ')
  if [ "${tracked:-0}" -gt 0 ]; then
    # git mv refuses a tracked file already gone from disk ("bad source"); name them instead of a bare failure.
    deleted=$(git -C "$repo" ls-files --deleted -- "$old" 2>/dev/null)
    if [ -n "$deleted" ]; then
      echo "migrate-state $repo: tracked files under $old/ are deleted on disk but not in git; nothing was moved:" >&2
      printf '%s\n' "$deleted" | head -n 20 | sed 's/^/    /' >&2
      echo "  ask the user to commit those deletions (git rm --cached <file>) or restore the files, then start again" >&2
      return 2
    fi
    # git mv renames the directory on disk as a whole, so untracked and ignored files move with the tracked ones.
    git -C "$repo" mv -- "$old" "$new" ||
      { echo "migrate-state $repo: git mv $old $new failed; ask the user, nothing else was moved" >&2; return 2; }
    echo "moved $old/ to $new/ in $repo (git mv, $tracked tracked files staged as renames; untracked and ignored files moved with them)"
  else
    mv -- "$repo/$old" "$repo/$new" ||
      { echo "migrate-state $repo: mv $old $new failed; ask the user" >&2; return 2; }
    echo "moved $old/ to $new/ in $repo (mv, no tracked files)"
  fi
}

review_coverage() {
  # A changed file is covered when the review's "## Files read" table has a row whose first cell is its path
  # (or a path suffix of it) and whose second cell starts with "read", or "skipped" for generated, lock or
  # binary files. "part" and "grep" rows do not count.
  local id="${1:-}" review="${2:-}" files status=0 f
  [ -n "$id" ] && [ -f "$review" ] || { echo "usage: $0 review-coverage <task id> <review file>" >&2; return 64; }
  files=$(task_diff "$id" --name-only) || return 64
  local rows
  rows=$(awk '/^## Files read/{f=1; next} /^## /{f=0} f && /^\|/' "$review" |
    awk -F'|' '{p=$2; s=$3; gsub(/^[ `]+|[ `]+$/, "", p); gsub(/^ +| +$/, "", s); s=tolower(s);
      if (s ~ /^read/ && s !~ /part|grep/) print p;
      else if (s ~ /^skipped/ && s ~ /generated|lock|binary/) print p }')
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    if ! printf '%s\n' "$rows" | awk -v f="$f" 'NF && (f == $0 || (length(f) > length($0) && substr(f, length(f) - length($0)) == "/" $0)) {found=1} END {exit !found}'; then
      echo "BASE review-coverage $f: changed by $id, not marked read in $review"
      status=1
    fi
  done <<EOF
$files
EOF
  return "$status"
}

notes_table() {
  # The task notes' "## Rule compliance" section as rule-packs.md §6 writes it: each table row's first cell is
  # exactly one rule ID (never a pack name or a list), its status is pass / n-a / fail with evidence, every ID
  # appears once across the rows and the "n-a:" lines, and every expected ID given as an argument (an ID such as
  # AC-3 or AC-R11, or a range such as BASE-1..52) is present. Reasons in parentheses on n-a lines are not read as IDs.
  # A rule ID is PACK-n or PACK-<letter>n (task boards write criteria such as AC-R11, SEC-R10); a bare pack never is.
  local notes="${1:-}" want="" a pack lo hi i
  [ -f "$notes" ] || { echo "usage: $0 notes-table <notes> [ID | PACK-m..n ...]" >&2; return 64; }
  shift
  for a in ${@+"$@"}; do
    if [[ "$a" =~ ^([A-Z][A-Z0-9]*-[A-Z]?)([0-9]+)\.\.([0-9]+)$ ]]; then
      pack="${BASH_REMATCH[1]}"; lo="${BASH_REMATCH[2]}"; hi="${BASH_REMATCH[3]}"
      i="$lo"; while [ "$i" -le "$hi" ]; do want="$want $pack$i"; i=$((i + 1)); done
    elif [[ "$a" =~ ^[A-Z][A-Z0-9]*-[A-Z]?[0-9]+$ ]]; then
      want="$want $a"
    else
      echo "usage: expected IDs are rule IDs (AC-3, AC-R11) or PACK-m..n ranges, not '$a'" >&2; return 64
    fi
  done
  awk -v want="$want" -v file="$notes" '
    function trim(s) { gsub(/^[[:space:]]+|[[:space:]]+$/, "", s); return s }
    function bad(msg) { print "BASE notes-table " file ":" NR ": " msg; status = 1 }
    function count(id) { if (id in seen) bad(id " appears more than once (first at line " seen[id] ")"); else seen[id] = NR }
    /^## Rule compliance/ { sec = 1; found = 1; next }
    sec && /^## / { sec = 0 }
    !sec { next }
    /^[[:space:]]*\|/ {
      n = split($0, c, "|"); id = trim(c[2]); gsub(/[`*]/, "", id)
      if (id == "Rule" || id ~ /^:?-+:?$/) next
      st = tolower(trim(c[3])); gsub(/[`*]/, "", st); ev = (n >= 5) ? trim(c[4]) : ""
      if (id !~ /^[A-Z][A-Z0-9]*-[A-Z]?[0-9]+$/) { bad("row \"" id "\" is not one rule ID: one row per rule ID, never one per pack or a list"); next }
      count(id)
      if (st !~ /^(pass|n-a|fail)$/) bad(id " status \"" st "\" is not pass, n-a or fail")
      else if (st == "fail") bad(id " is fail: the task is not done")
      if (ev == "") bad(id " has no evidence or reason")
      next
    }
    /^[[:space:]]*(- )?n-a:/ {
      s = $0; sub(/^[^:]*:/, "", s)
      while (gsub(/\([^()]*\)/, "", s)) {}
      while (match(s, /[A-Z][A-Z0-9]*-[A-Z]?[0-9]+/)) { count(substr(s, RSTART, RLENGTH)); s = substr(s, RSTART + RLENGTH) }
    }
    END {
      if (!found) { print "BASE notes-table " file ": no ## Rule compliance section"; exit 1 }
      k = split(want, w, " ")
      for (j = 1; j <= k; j++) if (!(w[j] in seen)) { print "BASE notes-table " file ": " w[j] " missing (no row and not on an n-a: line)"; status = 1 }
      if (!status) print "BASE notes-table ok: " file
      exit status
    }' "$notes"
}

resolve() {
  # Phase 0 path resolution in one call (the leader runs no shell snippet): migrates the old state folder, creates
  # the workspace, completes .vr-team/.gitignore, untracks tracked media, then prints the absolute values every later
  # command and brief uses. [dir] is any folder of the project (default: the current directory).
  local dir="${1:-.}" common root bin plugin ver hash line rc p
  [ -d "$dir" ] || { echo "usage: $0 resolve [dir]: no such directory $dir" >&2; return 64; }
  common=$(git -C "$dir" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
  if [ -n "$common" ]; then root=$(dirname "$common"); else root=$(cd "$dir" && pwd -P); fi
  bin=$(cd "$(dirname "$0")" && pwd -P)
  if [ -L "$root/.vr-team" ] || [ -L "$root/.vr-team/.gitignore" ]; then
    echo "STOP: $root/.vr-team or its .gitignore is a link; resolve writes through no link — ask the user" >&2
    return 1
  fi
  migrate_state "$root" || {
    rc=$?
    echo "STOP: migrate-state above says why; ask the user before going on (never merge two state folders)" >&2
    return "$rc"
  }
  mkdir -p "$root/.vr-team/workspace" || return 2
  for p in '**/qa-artifacts/' '**/sheets/' '**/*.png' '**/*.jpg' '**/*.jpeg' '**/*.webp' '**/*.gif' '**/*.mp4' '**/*.webm' '/local.md' '**/.task-base/'; do
    grep -qxF "$p" "$root/.vr-team/.gitignore" 2>/dev/null || printf '%s\n' "$p" >> "$root/.vr-team/.gitignore"
  done
  ( cd "$root" && check_tracked_media --fix )
  ( cd "$root" && env_drift )
  ( cd "$root" && stray_team_files )
  plugin=$(cd "$bin/../../.." && pwd -P)
  ver=$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$plugin/.claude-plugin/plugin.json" 2>/dev/null | head -n 1)
  hash=$(basename "$(dirname "$plugin")")
  case "$plugin" in */team/*/vr-team) line="plugin vr-team ${ver:-?} hash $hash" ;; *) line="plugin vr-team ${ver:-?} checkout $plugin" ;; esac
  echo "TEAM_BIN=$bin"
  echo "TEAM_STATE=$root/.vr-team"
  echo "TEAM_WS=$root/.vr-team/workspace"
  echo "TEAM_TOOLS=${XDG_STATE_HOME:-$HOME/.local/state}/ai-dev-team/qa-tools"
  echo "REPO=$root"
  echo "$line"
  return 0
}

restore_team_file() {
  # Verdict gate 28: resets one team file of a task worktree to the main tree's HEAD content (a file the main HEAD
  # lacks is deleted); the leader has moved its content into the main tree first. Replaces a shell redirect.
  local wt="${1:-}" path="${2:-}" main
  case "$path" in
    .vr-team/*|.ai-dev-team/*) ;;
    *) echo "usage: $0 restore-team-file <worktree> <path under .vr-team/>" >&2; return 64 ;;
  esac
  case "/$path/" in */../*|*/./*|*//*) echo "restore-team-file: no .., . or empty part in the path" >&2; return 64 ;; esac
  [ -n "$wt" ] && git -C "$wt" rev-parse --git-dir >/dev/null 2>&1 ||
    { echo "usage: $0 restore-team-file <worktree> <path>" >&2; return 64; }
  wt=$(cd "$wt" && pwd -P) || return 64
  [ "$(git -C "$wt" rev-parse --show-toplevel 2>/dev/null)" = "$wt" ] ||
    { echo "restore-team-file: $wt is not the top folder of a worktree" >&2; return 64; }
  main=$(git -C "$wt" worktree list --porcelain | awk 'NR == 1 { sub(/^worktree /, ""); print; exit }')
  main=$(cd "$main" && pwd -P) || return 64
  [ "$main" != "$wt" ] || { echo "restore-team-file: $wt is the main tree, not a task worktree" >&2; return 64; }
  # no link in any part of the path, parents included, and the result stays inside the worktree's team folder
  local cur="$wt" part rest="$path"
  while [ -n "$rest" ]; do
    part=${rest%%/*}
    if [ "$part" = "$rest" ]; then rest=""; else rest=${rest#*/}; fi
    cur="$cur/$part"
    [ ! -L "$cur" ] || { echo "restore-team-file: $cur is a link; refused" >&2; return 64; }
  done
  if [ -d "$(dirname "$wt/$path")" ]; then
    case "$(cd "$(dirname "$wt/$path")" && pwd -P)/" in
      "$wt/.vr-team/"*|"$wt/.ai-dev-team/"*) ;;
      *) echo "restore-team-file: $path does not resolve inside the worktree's team folder" >&2; return 64 ;;
    esac
  fi
  if git -C "$main" cat-file -e "HEAD:$path" 2>/dev/null; then
    mkdir -p "$(dirname "$wt/$path")" || return 2
    git -C "$main" show "HEAD:$path" > "$wt/$path" || return 2
    echo "restore-team-file: $path reset to the main tree's HEAD content"
  else
    rm -f -- "$wt/$path" || return 2
    echo "restore-team-file: $path removed (the main tree's HEAD has none)"
  fi
}

case "$check" in
  arch) check_arch ${@+"$@"} ;;
  notes-table) notes_table ${@+"$@"} ;;
  guard-coverage) guard_coverage ${@+"$@"} ;;
  guard-line) guard_line ${@+"$@"} ;;
  review-coverage) review_coverage ${@+"$@"} ;;
  related-tests) related_tests ${@+"$@"} | sort -u ;;
  list-storage) check_list_storage ${@+"$@"} ;;
  commits) check_commits ${@+"$@"} ;;
  prerelease) check_prerelease ;;
  flutter-overflow) check_flutter_overflow ${@+"$@"} ;;
  ai-look) check_ai_look ${@+"$@"} ;;
  staged-media) check_staged_media ;;
  tracked-media) check_tracked_media ${@+"$@"} ;;
  env-drift) env_drift ${@+"$@"} ;;
  build-id) build_id ;;
  stray-team-files) stray_team_files ;;
  task-base) task_base ${@+"$@"} ;;
  task-diff) task_diff ${@+"$@"} ;;
  agent-context) agent_context ${@+"$@"} ;;
  disk) disk_check ${@+"$@"} ;;
  worktree-base) worktree_base ${@+"$@"} ;;
  worktree-team-files) worktree_team_files ${@+"$@"} ;;
  migrate-state) migrate_state ${@+"$@"} ;;
  resolve) resolve ${@+"$@"} ;;
  restore-team-file) restore_team_file ${@+"$@"} ;;
  all)
    status=0
    check_arch || status=1
    check_list_storage || status=1
    check_commits ${@+"$@"}
    rc=$?
    [ "$rc" -ne 0 ] && status=1
    check_prerelease || status=1
    check_ai_look || status=1
    [ "$rc" -eq 64 ] && status=64
    exit "$status"
    ;;
  *)
    sed -n '6,/^# Exit:/p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 64
    ;;
esac
