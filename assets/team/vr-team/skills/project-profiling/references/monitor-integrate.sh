#!/usr/bin/env bash
# Lands a monitor agent's rule change as a commit on its own `team-rules/<date>-<slug>` branch of the vr-ide
# repository (the team content lives in its `assets/team/`). The change is made in a private worktree, checked
# under one machine-wide lock and left on that branch. This script never merges, pushes, resets or rebases the
# main branch and never writes the copy a session runs: the user reviews the branch, merges it and rebuilds
# vr-ide, which is the approval. Projects other than vr-ide have no rules source; the monitor writes proposals.
#
# Usage: $TEAM_BIN/monitor-integrate.sh source <repo root>          print the rules source (the repo root when it
#                                                                   holds assets/team/vr-team) or `none`
#        $TEAM_BIN/monitor-integrate.sh start <repo root> <slug>     create a worktree on a new team-rules/ branch
#                                                                   from the main branch, print its path
#        $TEAM_BIN/monitor-integrate.sh land <worktree> "<message>"  commit, rebase the branch on the main branch,
#                                                                   run the static check, remove the worktree, keep
#                                                                   the branch
#        $TEAM_BIN/monitor-integrate.sh drop <worktree>              discard an unfinished worktree and its branch
#        $TEAM_BIN/monitor-integrate.sh pending <repo root>          list team-rules/ branches whose land passed and
#                                                                   that are not merged yet, with their commits
#                                                                   (the proposal summary)
#        $TEAM_BIN/monitor-integrate.sh permissions <repo root>      let the monitor work unattended: merge into
#                                                                   <repo root>/.claude/settings.local.json the
#                                                                   monitor state folder as an additional directory,
#                                                                   read access to this project's transcripts, and
#                                                                   allow rules for this copy's monitor scripts
# `land` runs no code from the tree it lands: only `claude plugin validate` (static). The executable checks
# (check-team.py, `cargo test team_content`) run on the user's review before the merge; `land` and `pending` say so.
# Exit:  0 done; 2 usage, not a vr-ide checkout, not a monitor worktree on a team-rules/ branch, a main branch that
#        changed since `start`, or nothing to land; 3 the static check failed (worktree kept, fix and run `land`
#        again); 4 a commit on the branch touches files outside assets/team/ (worktree kept; `drop` it and start
#        again); 5 rebase conflict (rebase aborted, worktree kept); 75 lock wait timed out.
set -u

state="${XDG_STATE_HOME:-$HOME/.local/state}/ai-dev-team/monitor"
lock="$state/team-rules.lock"
cfg="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
here="$(cd "$(dirname "$0")" && pwd -P)"  # this copy's TEAM_BIN
unrun="check-team.py and cargo test team_content were NOT run (land runs no code from the branch): run them on review, before merging"
# No hook of the tree under test (or a hooks path it could point to) runs during land's commit and rebase.
nohooks="-c core.hooksPath=/dev/null"

is_source() {  # a git checkout whose assets/team/vr-team is the vr-team plugin tree
  [ -n "${1:-}" ] && [ -f "$1/assets/team/vr-team/.claude-plugin/plugin.json" ] \
    && [ -f "$1/assets/team/check-team.py" ] \
    && git -C "$1" rev-parse --show-toplevel >/dev/null 2>&1 \
    && grep -q '"name": *"vr-team"' "$1/assets/team/vr-team/.claude-plugin/plugin.json"
}

main_branch() {  # the branch the user merges into; never checked out, moved or written here
  b="$(git -C "$1" symbolic-ref -q --short refs/remotes/origin/HEAD 2>/dev/null)"
  b="${b#origin/}"
  [ -n "$b" ] && git -C "$1" rev-parse -q --verify "refs/heads/$b" >/dev/null && { echo "$b"; return 0; }
  for b in master main; do
    git -C "$1" rev-parse -q --verify "refs/heads/$b" >/dev/null && { echo "$b"; return 0; }
  done
  return 1
}

no_wt() { echo "not a monitor worktree: $1" >&2; exit 2; }

worktree() {  # $1 = a worktree made by `start`: under the state folder, on a team-rules/ branch
  wt="$(cd "${1:?worktree}" 2>/dev/null && pwd -P)" || { echo "no such worktree: $1" >&2; exit 2; }
  sreal="$(cd "$state" 2>/dev/null && pwd -P)" || no_wt "$wt"
  case "$wt" in "$sreal"/wt-*) ;; *) no_wt "$wt" ;; esac
  # src and base sit in the worktree's admin folder inside the source repo's .git (written by `start`), out of
  # reach of the files the monitor edits; the source repo must also list this worktree as its own.
  admin="$(git -C "$wt" rev-parse --absolute-git-dir 2>/dev/null)" || no_wt "$wt"
  [ -f "$admin/monitor-meta" ] || no_wt "$wt"
  src="$(sed -n 1p "$admin/monitor-meta")"; base="$(sed -n 2p "$admin/monitor-meta")"
  is_source "$src" || no_wt "$wt"
  common="$(cd "$src" && cd "$(git rev-parse --git-common-dir)" 2>/dev/null && pwd -P)" || no_wt "$wt"
  case "$admin" in "$common"/worktrees/*) ;; *) no_wt "$wt" ;; esac
  git -C "$src" worktree list --porcelain | grep -qxF "worktree $wt" || no_wt "$wt"
  now="$(main_branch "$src")"
  [ -n "$base" ] && [ "$now" = "$base" ] || { echo "main branch of $src is now '$now', not '$base' as at start: drop and start again" >&2; exit 2; }
  branch="$(git -C "$wt" symbolic-ref -q --short HEAD)" || { echo "worktree not on a branch: $wt" >&2; exit 2; }
  case "$branch" in team-rules/*) ;; *) echo "worktree branch is not team-rules/*: $branch" >&2; exit 2 ;; esac
}

case "${1:-}" in
source)
  root="$(cd "${2:?repo root}" 2>/dev/null && git rev-parse --show-toplevel 2>/dev/null)" || { echo none; exit 0; }
  if is_source "$root"; then echo "$root"; else echo none; fi
  ;;
start)
  src="$(cd "${2:?repo root}" 2>/dev/null && git rev-parse --show-toplevel)" || exit 2
  is_source "$src" || { echo "not a vr-ide checkout (no assets/team/vr-team): $src; write a proposal instead"; exit 2; }
  base="$(main_branch "$src")" || { echo "no main branch (master/main) in $src"; exit 2; }
  slug="$(printf '%s' "${3:?slug}" | tr 'A-Z' 'a-z' | tr -cs 'a-z0-9' '-' | sed 's/^-*//; s/-*$//' | cut -c1-40)"
  slug="${slug%-}"; [ -n "$slug" ] || slug=change
  branch="team-rules/$(date +%Y%m%d)-$slug"
  git -C "$src" rev-parse -q --verify "refs/heads/$branch" >/dev/null && branch="$branch-$(date +%H%M%S)"
  mkdir -p "$state"
  sreal="$(cd "$state" && pwd -P)" || exit 2
  wt="$sreal/wt-$(date +%Y%m%d-%H%M%S)-$$"
  git -C "$src" worktree add -q -b "$branch" "$wt" "refs/heads/$base" || exit 2
  admin="$(git -C "$wt" rev-parse --absolute-git-dir)" || exit 2
  printf '%s\n%s\n' "$src" "$base" > "$admin/monitor-meta"
  echo "$wt"
  ;;
land)
  worktree "${2:-}"; msg="${3:?message}"
  git -C "$wt" add -A -- .
  # Refused before it becomes a commit, so removing the stray file and running `land` again is enough.
  outside="$(git -C "$wt" diff --cached --no-renames --name-only | grep -v '^assets/team/')"
  [ -z "$outside" ] || { echo "not landed: the change touches files outside assets/team/: $outside; worktree kept: $wt"; exit 4; }
  git -C "$wt" diff --cached --quiet || git -C "$wt" $nohooks commit -q -m "$msg" || exit 2
  mkdir -p "$state"
  exec 9>"$lock"
  flock -w 900 9 || exit 75
  # Only the team-rules branch moves: it is replayed on the main branch's tip so the user's merge is clean.
  git -C "$wt" $nohooks rebase -q "refs/heads/$base" \
    || { git -C "$wt" rebase --abort; echo "rebase conflict on $base; worktree kept: $wt"; exit 5; }
  # Every commit since the real fork point counts, however it was made (commit, cherry-pick, an earlier failed
  # land); renames are split so a file moved in from outside assets/team/ shows its old path too.
  mb="$(git -C "$wt" merge-base "refs/heads/$base" HEAD)" || { echo "no merge base with $base; worktree kept: $wt"; exit 2; }
  outside="$(git -C "$wt" log --no-renames --format= --name-only "$mb..HEAD" | sort -u | grep -v -e '^assets/team/' -e '^$')"
  [ -z "$outside" ] || { echo "not landed: the branch touches files outside assets/team/: $outside; worktree kept: $wt"; exit 4; }
  [ -n "$(git -C "$wt" rev-list "$mb..HEAD")" ] || { echo "nothing to land; worktree kept: $wt"; exit 2; }
  ( cd "$wt" && claude plugin validate assets/team/vr-team >/dev/null ) \
    || { echo "static check failed (claude plugin validate); worktree kept: $wt"; exit 3; }
  # The mark says this exact tip passed `land`; `pending` lists a branch only while its tip carries it.
  git -C "$src" update-ref "refs/team-rules-landed/${branch#team-rules/}" "$(git -C "$wt" rev-parse HEAD)"
  git -C "$src" worktree remove --force "$wt"
  echo "landed on $branch (not merged; the user reviews and merges): $(git -C "$src" log --oneline -1 "refs/heads/$branch")"
  echo "static check passed (claude plugin validate); $unrun"
  ;;
drop)
  worktree "${2:-}"
  git -C "$src" worktree remove --force "$wt" && git -C "$src" branch -q -D "$branch"
  git -C "$src" update-ref -d "refs/team-rules-landed/${branch#team-rules/}" 2>/dev/null
  ;;
pending)
  src="$(cd "${2:?repo root}" 2>/dev/null && git rev-parse --show-toplevel)" || exit 2
  base="$(main_branch "$src")" || { echo "no main branch (master/main) in $src"; exit 2; }
  found=0
  for b in $(git -C "$src" for-each-ref --format='%(refname:short)' 'refs/heads/team-rules/*'); do
    log="$(git -C "$src" log --format='  %h %s' "$base..$b")"
    [ -n "$log" ] || continue
    mark="$(git -C "$src" rev-parse -q --verify "refs/team-rules-landed/${b#team-rules/}" 2>/dev/null)"
    [ "$mark" = "$(git -C "$src" rev-parse "refs/heads/$b")" ] || continue  # not landed, or changed after its land
    found=1; echo "$b (static check only; $unrun)"; echo "$log"
  done
  [ "$found" = 1 ] || echo "none"
  ;;
permissions)
  root="$(cd "${2:?repo root}" 2>/dev/null && pwd -P)" || { echo "no such folder: $2"; exit 2; }
  python3 - "$root/.claude/settings.local.json" "$state" "$cfg" "$here" "$root" <<'PY'
import json, os, re, sys
path, state, cfg, here, root = sys.argv[1:]
d = json.load(open(path)) if os.path.exists(path) else {}
p = d.setdefault("permissions", {})
dirs = p.setdefault("additionalDirectories", [])
allow = p.setdefault("allow", [])
added = []
# Rules this script wrote before: any script of that name anywhere, and every project's transcripts.
stale = [f"Read(/{cfg}/projects/**)", "Bash(*/monitor-integrate.sh *)", "Bash(*/monitor-scan.py *)"]
removed = [r for r in allow if r in stale]
allow[:] = [r for r in allow if r not in stale]
for x in [os.path.dirname(state)]:
    if x not in dirs: dirs.append(x); added.append(x)
# Claude Code keeps a project's transcripts under projects/<its path, every non-alphanumeric character as '-'>.
slug = re.sub(r"[^A-Za-z0-9]", "-", root)
for r in [f"Read(/{cfg}/projects/{slug}/**)", f"Bash({here}/monitor-integrate.sh *)", f"Bash({here}/monitor-scan.py *)"]:
    if r not in allow: allow.append(r); added.append(r)
os.makedirs(os.path.dirname(path), exist_ok=True)
json.dump(d, open(path, "w"), indent=2); open(path, "a").write("\n")
print("permissions: " + (", ".join(added) if added else "already set")
      + (" (removed: " + ", ".join(removed) + ")" if removed else "") + f" ({path})")
PY
  ;;
*)
  sed -n 2,29p "$0"; exit 2
  ;;
esac
