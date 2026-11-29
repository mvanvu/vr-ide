#!/usr/bin/env python3
"""Consistency check for the vr-team content shipped in vr-ide (`assets/team/vr-team`).

Verifies that cross-references between agents, skills and reference files still resolve:
  1. `references/<file>` and `<file>.md` mentions point to existing files
  2. `<file>.md` §N mentions point to an existing "## N." heading
  3. `vr-team:<name>` mentions name an existing skill or agent; no `ai-dev-team:<name>` prefix is left
  4. every rule pack in rule-packs.md has existing must-read files and numbered checks
  5. rule IDs (COMPACT-3, ...) used anywhere exist in their pack
  6. plugin.json names vr-team; CHANGES.md has its change log table; every agent and skill has frontmatter
     `name` (matching its file) and `description`
  7. the leader guard's shared-tree check allows words inside searched, listed or stored text and denies run text;
     its denial quotes the matched fragment and names the one rule behind it
  8. the leader guard denies a new board or decision note line whose time is ahead of the clock, and allows `date`
  9. the leader guard counts only a real vr-team dev-team skill load (not the skill listing, a quote or the old
     `ai-dev-team:` name), and a user hotfix prompt sets / ends the session's hotfix marker, which lets leader
     project edits through
  10. the leader guard refuses the end of a leader turn while vr-team agents run and a monitor scan is overdue
  11. rule-checks.sh notes-table accepts one rule ID per row (PACK-n or PACK-<letter>n such as AC-R11) and
     rejects a pack name, a bare prefix, a duplicate or a missing expected ID
  12. no file of the tree resolves, updates or reloads an installed plugin (plugin cache paths, plugin-src.sh,
     marketplaces, `claude plugin update|details|install`, `/reload-plugins`)
  13. the leader guard denies `sed -i` fanned out over project files (COST-8) and allows it over scratch files
     (/tmp/, the scratchpad, qa-artifacts/) and `perl -pi`; section 9 also proves harness-delivered prompts (agent
     hand-backs, task notifications, other sessions) never start or end a hotfix; the scratch allowance holds only
     when every target resolves under /tmp, the environment's TMPDIR or a team qa-artifacts folder; every sed call
     on a line is checked, each find / loop of a line on its own, however sed is started (env, sudo, a path, a
     shell string); sed words that are only searched text are not denied
  14. the leader guard lets a monitor agent run git only to read (D105, SEC-T18, MON-5): read-only verbs, branch /
     tag listing, `worktree list`, `config --get`, and `monitor-integrate.sh`, which does every git write; any other
     verb, GIT_* variables, -c and other global options, an empty -C, a git word or verb from a variable,
     substitution or quoting trick, and a shell or interpreter fed git are denied; an error in the check denies;
     other agents are not affected; also through the real hook entry point; the monitor checks hold with the guard
     turned off and outside the run root (old plugin's monitor excepted there), a monitor writes no `.git` path and
     no local.md, nobody adds a `leader_guard` line or writes local.md through Bash, and a `git` folder in a path is
     not git (section 14b); section 7 also proves the leader `cd` check ignores stored text and the leader Bash
     allowlist (literal simple commands of listed programs; team files only through Edit / Write), section 9 that the
     hotfix marker and leader cache live in a private 0700 directory and a planted link is not followed
  15. monitor-integrate.sh runs no code from the branch it lands, says the executable checks were not run, keeps
     its metadata out of the worktree, and `permissions` writes exact script paths and this project's transcripts
  18. native tools (P2-10, AC-O10): with AI_DEV_TEAM_NATIVE=1 the leader guard denies Edit / Write (and known Bash
     writes) of the rendered board (`.vr-team/workspace/02_tasks*.md`, `board-*.json`) by the leader and its agents,
     except a leader write of a board markdown with no `board-<feature>.json` yet and no link in its path; it never
     judges `notes-<feature>.md`; names case folded; without the env nothing changes;
     the dev-team SKILL names every `mcp__vr-ide-team__` tool and keeps the prose path text

Usage: python3 assets/team/check-team.py [<tree>]   (default: vr-team next to this file; exit 0 clean, 1 problems)
"""
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

TEAM = Path(__file__).resolve().parent
ROOT = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else TEAM / "vr-team"
CHANGES = ROOT.parent / "CHANGES.md"
SKILLS = ROOT / "skills"
REGISTRY = SKILLS / "dev-team" / "references" / "rule-packs.md"
problems = []


def problem(path, message):
    problems.append(f"{os.path.relpath(path, ROOT.parent)}: {message}")


docs = sorted(list((ROOT / "agents").glob("*.md")) + list(SKILLS.rglob("*.md")))
all_docs = docs + ([CHANGES] if CHANGES.is_file() else [])
reference_files = {}
for path in SKILLS.rglob("references/*"):
    reference_files.setdefault(path.name, []).append(path)
skill_names = {p.parent.name for p in SKILLS.glob("*/SKILL.md")}
agent_names = {p.stem for p in (ROOT / "agents").glob("*.md")}


def headings(path):
    """Section labels of a file: '7' for '## 7. Checks', '4a' for '## 4a. ...'."""
    return set(re.findall(r"^## (\d+[a-z]?)\.", path.read_text(), flags=re.M))


def numbered_items(path, section):
    """Count of top-level numbered items in a '## <section>' block (or '## Checks ...')."""
    text = path.read_text()
    if section == "checks":
        match = re.search(r"^## Checks[^\n]*\n(.*?)(?=^## |\Z)", text, flags=re.M | re.S)
    else:
        match = re.search(rf"^## {re.escape(section)}\.[^\n]*\n(.*?)(?=^## |\Z)", text, flags=re.M | re.S)
    return len(re.findall(r"^\d+\. ", match.group(1), flags=re.M)) if match else 0


def resolve_reference(name, source):
    """Find a referenced file: next to the source skill first, then anywhere under skills/."""
    for base in (source.parent, source.parent / "references", source.parent.parent / "references"):
        if (base / name).is_file():
            return base / name
    candidates = reference_files.get(name, [])
    return candidates[0] if candidates else None


# 1 + 2: file and section references
for path in all_docs:
    text = path.read_text()
    for name in set(re.findall(r"references/([\w.-]+\.(?:md|sh|mjs|js|py))", text)):
        if name not in reference_files:
            problem(path, f"references/{name} does not exist")
    for name, section in set(re.findall(r"`?([\w-]+\.md)`? §(\d+[a-z]?)", text)):
        target = resolve_reference(name, path)
        if target is None:
            problem(path, f"{name} §{section}: file not found")
        elif section not in headings(target):
            problem(path, f"{name} §{section}: no '## {section}.' heading in {target.relative_to(ROOT)}")

# 3: namespaced skill / agent names; the old plugin's prefix must not come back
tree_files = sorted(p for p in ROOT.rglob("*") if p.is_file() and "__pycache__" not in p.parts)
for path in all_docs:
    for name in set(re.findall(r"vr-team:([a-z][a-z0-9-]+)", path.read_text())):
        if name not in skill_names and name not in agent_names:
            problem(path, f"vr-team:{name} is neither a skill nor an agent")
for path in tree_files + all_docs[len(docs):]:
    text = path.read_text(errors="ignore")
    for name in sorted(set(re.findall(r"(?<![\w./-])ai-dev-team:([a-z][a-z0-9-]*)", text))):
        problem(path, f"stale prefix ai-dev-team:{name} (use vr-team:{name})")

# 4: rule packs
packs = {}
registry_text = REGISTRY.read_text()
for row in re.findall(r"^\| `([A-Z]+)` \|(.*)\|$", registry_text, flags=re.M):
    pack, rest = row
    cells = [c.strip() for c in rest.split("|")]
    must_read, checks = cells[1], cells[2]
    for rel in re.findall(r"`([\w./-]+\.md)`", must_read):
        if not (SKILLS / rel).is_file():
            problem(REGISTRY, f"pack {pack}: must-read {rel} does not exist")
    files = [SKILLS / rel for rel in re.findall(r"`([\w./-]+\.md)`", must_read) if (SKILLS / rel).is_file()]
    count = 0
    if "this file" in checks or "this file" in must_read:
        section = re.search(r"§(\d+)", checks).group(1)
        count = numbered_items(REGISTRY, section)
    elif pack == "ABUSE":
        count = 9 if {str(n) for n in range(2, 10)} <= headings(files[-1]) else 0
    else:
        section_match = re.search(r"§(\d+[a-z]?)", checks)
        named = re.search(r"`([\w-]+\.md)`", checks)
        target = resolve_reference(named.group(1), REGISTRY) if named else files[-1]
        count = numbered_items(target, section_match.group(1) if section_match else "checks")
    if count == 0:
        problem(REGISTRY, f"pack {pack}: no numbered checks found ({checks})")
    packs[pack] = count

# 5: rule IDs
for path in all_docs:
    for pack, number in set(re.findall(r"\b([A-Z]{3,8})-(\d+)\b", path.read_text())):
        if pack in packs and not 1 <= int(number) <= packs[pack]:
            problem(path, f"rule {pack}-{number} does not exist (pack has {packs[pack]} checks)")

# 6: plugin name, change log and frontmatter
try:
    if json.loads((ROOT / ".claude-plugin" / "plugin.json").read_text()).get("name") != "vr-team":
        problem(ROOT / ".claude-plugin" / "plugin.json", "plugin name should be 'vr-team'")
except (OSError, ValueError) as error:
    problem(ROOT / ".claude-plugin" / "plugin.json", f"unreadable: {error}")
if not CHANGES.is_file() or "| Date | Change | Target | Reason |" not in CHANGES.read_text():
    problem(CHANGES, "missing, or without the change log table header")
for path in list((ROOT / "agents").glob("*.md")) + list(SKILLS.glob("*/SKILL.md")):
    front = re.match(r"---\n(.*?)\n---\n", path.read_text(), flags=re.S)
    fields = dict(re.findall(r"^([a-z-]+): *(.*)$", front.group(1), flags=re.M)) if front else {}
    expected = path.stem if path.parent.name == "agents" else path.parent.name
    if fields.get("name", "").strip() != expected:
        problem(path, f"frontmatter name should be '{expected}'")
    if not fields.get("description", "").strip():
        problem(path, "frontmatter description is missing")

# 7: leader guard — words inside searched or stored text are data, run text still counts
sys.dont_write_bytecode = True  # the tree ships without __pycache__ and the copy vr-ide writes is read-only
spec = importlib.util.spec_from_file_location("leader_guard", ROOT / "hooks" / "leader-guard.py")
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)
GUARD_CASES = [
    ("grep -nE 'sudo|pkexec|pkill|killall' a.sh b.sh", False),
    ("rg 'git stash|nohup' src; echo 'run x & wait'", False),
    ("cat >> notes.md <<'EOF'\n- avoid git stash and git mv; nohup x &\nEOF", False),
    ("cat > notes.md <<'EOF'\nkeep\nEOF\ngit stash", True),
    ("bash -c 'git stash'", True),
    ("nohup x &", True),
    ("echo 'git stash' | sh", True),
    ("eval \"$(echo 'git stash')\"", True),
    ("bash <<'EOF'\ngit stash\nEOF", True),
    ("cat <<'EOF' | bash\npkill x\nEOF", True),
    ("echo \"it's\"; git stash", True),
    ("grep -n 'x' f &", True),
    ('grep -n "fn spawn\\|setsid\\|killpg" -r src | head', False),
    ('rg -n "pub fn setsid\\|nohup" src; grep -c "git stash" f', False),
    ('echo "- $(date +%H:%M) note: the guard denied greps for setsid/pkill names" >> notes.md', False),
    ('echo "$(grep \'setsid\' f)"', False),
    ('echo "$(setsid x)"', True),
    ('echo "`pkill x`"', True),
    ('echo "$(cat "f"; pkill x)"', True),
    ('echo "git stash" | sh', True),
    ('bash -c "setsid x"', True),
    ('setsid -f x', True),
    ('grep -n "a" f; setsid x', True),
    ('grep -n "a" f && nohup x', True),
    ('echo "x"; pkill -f y', True),
    ('echo "x" & disown', True),
    ('git update-index --add src/a.rs', True),
    ('git -C /tmp/wt update-index --add src/a.rs', True),
    ('grep -n "git update-index" notes.md', False),
    # names a lookup prints, `for` list words, unquoted note heredocs and python string literals are data
    ('echo "D=$DISPLAY"; command -v Xvfb xvfb-run script setsid; grep -rn "x" src | head', False),
    ('which setsid sha256sum openssl; ls -ld target', False),
    ("for t in 'setsid' sha256sum; do command -v \"$t\"; done", False),
    ('if command -v setsid >/dev/null; then echo y; fi', False),
    ('cat > run.sh <<EOF\ncd $S; bash r.sh \\$B > o.txt 2>&1 &\nwait; echo "done \\$(date +%T)"\nEOF\ndate', False),
    ('cat >> notes.md <<EOF\n| BASE-15 | pass | no pkill; no git stash |\nEOF', False),
    ("python3 -I - <<'E'\nimport json\nfor l in open('t.jsonl'):\n    if 'xvfb script setsid' in l: print(l)\nE", False),
    ("python3 - <<'EOF'\nrows={'BASE-15': 'no pkill, pty driven'}\nprint(rows)\nEOF", False),
    ('git stash list | head -1; git stash show -p', False),
    # the same words at command position, or text that runs, still count
    ('command -v x && setsid y', True),
    ('which x; nohup y', True),
    ('for t in a b; do pkill -f "$t"; done', True),
    ('for t in $(pkill x); do :; done', True),
    ('cat > run.sh <<EOF\n$(git stash)\nEOF', True),
    ('cat > run.sh <<EOF\nx\nEOF\n./run.sh > o.txt 2>&1 &', True),
    ('cat <<EOF | bash\npkill x\nEOF', True),
    ("python3 - <<'EOF'\nimport subprocess\nsubprocess.run('git stash', shell=True)\nEOF", True),
    ("python3 - <<'EOF'\nimport os\nos.setsid()\nEOF", True),
    ('git stash push -m wip', True),
]
for command, expected in GUARD_CASES:
    if guard.shared_tree_denied({"tool_input": {"command": command}}, True) != expected:
        problem(ROOT / "hooks" / "leader-guard.py", f"shared-tree guard should {'deny' if expected else 'allow'}: {command!r}")
# the denial quotes the fragment it matched and names the one rule behind it
REASON_CASES = [
    ("cd x && git checkout mod.rs && ls", 'BASE-11', 'git checkout mod.rs'),
    ("ls; pkill -f y", 'BASE-15', 'pkill'),
    ("./run.sh > o.txt 2>&1 &\necho started", 'BASE-14', './run.sh > o.txt 2>&1 &'),
    ("git -C /w commit -m x", 'BASE-24', 'git commit'),
]
for command, rule, fragment in REASON_CASES:
    found = guard.shared_tree_match({"tool_input": {"command": command}}, True)
    reason = guard.shared_reason(found) if found else ''
    if found != (rule, fragment) or f"({rule})" not in reason or f"`{fragment}`" not in reason:
        problem(ROOT / "hooks" / "leader-guard.py", f"shared-tree denial for {command!r}: got {found}, want {(rule, fragment)}")

MERGE_CASES = [
    ("git -C /w/t1 merge main && git merge --no-ff t1", True),
    ("git -C /w/t1 merge main; git -C /r merge --no-ff t1", True),
    ("git -C /w/t1 merge main", False),
    ("git merge --no-ff t1 || git merge --abort", False),
    ("git merge-base main t1; git merge main", False),
    ("echo '- merge route: git merge main, then git merge t1' >> notes.md; git merge main", False),
]
for command, expected in MERGE_CASES:
    if guard.chained_merge_denied({"tool_input": {"command": command}}) != expected:
        problem(ROOT / "hooks" / "leader-guard.py", f"chained-merge guard should {'deny' if expected else 'allow'}: {command!r}")
# the leader `cd` check reads the command, not the text it stores (a note line, a heredoc body)
CD_CASES = [
    ("printf -- '- 19:00 merged T3; cd into the worktree failed\\n' >> /x/.vr-team/workspace/02_tasks.md", False),
    ("echo '- note:\ncd x && make' >> /x/.vr-team/workspace/decisions.md", False),
    ("cat >> /x/.vr-team/workspace/decisions.md <<'EOF'\n- D9 the leader ran:\ncd /w/t1 && git merge main\nEOF", False),
    ("( cd /w/t1 && git status )", False),
    ("cd /w/t1 && git status", True),
    ("ls; cd /tmp", True),
    ("printf 'x\\n' >> /x/notes.md; cd /w", True),
    ("cat >> /x/notes.md <<'EOF'\n- a note\nEOF\ncd /w", True),
]
for command, expected in CD_CASES:
    if guard.cd_denied({"tool_input": {"command": command}}) != expected:
        problem(ROOT / "hooks" / "leader-guard.py", f"leader cd guard should {'deny' if expected else 'allow'}: {command!r}")
# the leader Bash allowlist (SEC-T13, verdict gate item 35): literal simple commands joined by && ; | of listed
# programs, no expansion / redirect / heredoc / comment / newline / group; team files only through Edit / Write.
# Every review_T10 payload (rounds 0-3) is denied; the simple forms the leader uses are allowed.
with tempfile.TemporaryDirectory() as write_root:
    write_root = os.path.realpath(write_root)
    for sub in (".vr-team/workspace", ".claude/worktrees/t10/.vr-team/workspace", ".claude/worktrees/t10/src",
                ".claude/worktrees/t10/build", ".claude/worktrees/t10/target", ".claude/worktrees/t10/target-t10",
                ".claude/worktrees/x/src", "src", "vendor/sub"):
        os.makedirs(os.path.join(write_root, sub))
    Path(write_root, ".vr-team", "workspace", "02_tasks.md").write_text("")
    Path(write_root, ".vr-team", "project-profile.md").write_text(
        "## Commands\n| Purpose | Command |\n|---|---|\n"
        "| test (e2e) | `$TEAM_BIN/run-heavy.sh npm run e2e` |\n| guard | `perl -e 'unlink q(src/a)'` |\n"
        "| test (one) | `tee src/main.rs` |\n| test (x) | `npm test > src/a` |\n| build | `make all` |\n"
        "| test (py) | `pytest .vr-team/t_evil.py` |\n| test (mk) | `make -f .vr-team/evil.mk` |\n"
        "| test (tmp) | `pytest /tmp/t_evil.py` |\n| test (npm) | `npm run x --prefix .vr-team` |\n")
    Path(write_root, "vendor", "sub", ".git").write_text("gitdir: ../../.git/modules/sub\n")
    os.symlink("../src", os.path.join(write_root, ".vr-team", "lnk"))
    WT = f"{write_root}/.claude/worktrees/t10"
    subprocess.run(["git", "init", "-q", WT], capture_output=True)
    Path(WT, ".gitignore").write_text("/target*/\n")
    TB = guard.TEAM_BIN
    HEAVY = f"{TB}/run-heavy.sh"
    SESSION = "check-team-session-t10"
    LEADER_DENY = [
        # round 0: naming .vr-team proves nothing
        "cat x .vr-team/a > src/y", "cp .vr-team/a src/b", "sed -i s/a/b/ src/x .vr-team/y", "tee .vr-team/a src/b",
        "cat >> .vr-team/workspace/n.md <<EOF\n- $(touch src/x) a\nEOF", "echo hi > src/y", "echo x > .vr-team/lnk/x",
        "echo x > .vr-team/{a,../src/b}", "echo x > \"$OUT\"", "( cd .vr-team && echo x > ../src/y )",
        "git apply .vr-team/workspace/fix.patch", "echo 'unclosed > src/x", "rm -rf .vr-team",
        # round 0 F1-F10
        "printf 'cp .vr-team/a src/b\\n' | bash", "bash <<< 'cp .vr-team/a src/b'", "sh -s < .vr-team/x.sh",
        "echo \"open('src/a','w').write('1')\" | python3", "python3 <<< \"open('src/a','w').write('1')\"",
        "python3 - <<EOF\nprint(\"$(cp .vr-team/a src/b)\")\nEOF", "python3 - <<EOF\nprint(\"`cp .vr-team/a src/b`\")\nEOF",
        "T=tee; $T src/a < .vr-team/x", "$(echo tee) src/a", "\"$PROG\" src/a",
        "ln -s ../src .vr-team/l2 && cp .vr-team/a .vr-team/l2/b", "ln -sfn ../src .vr-team/l3; echo x > .vr-team/l3/a",
        "echo x > .vr-team/ln?/a", "cp .vr-team/a .vr-team/l*/", "echo x > $TEAM_STATE/lnk/a",
        "builtin cd .vr-team; cp ../.vr-team/a ../src/main.rs", "if builtin cd .vr-team; then rm -rf ../src; fi",
        "$'cd' .vr-team && echo x > ../src/a", "env -C .vr-team cp a ../src/b", "env --chdir=.vr-team tee ../src/b",
        "sudo -D .vr-team tee ../src/b", "cp -at src .vr-team/a", "cp -vt src .vr-team/a", "mv -ft src .vr-team/a",
        "curl -sSLo src/a https://x", "curl -fsSo src/a https://x", "tar -C src -xf a.tar", "tar --directory=src -x -f a.tar",
        "xargs -I {} cp {} src < .vr-team/l", "xargs -n 1 cp -t src < .vr-team/l", "xargs -0 -a f cp -t src",
        "mv src/a .vr-team/a", "rsync --remove-source-files src/a .vr-team/", "git -C . apply .vr-team/p",
        "git -c k=v apply .vr-team/p", "git am .vr-team/a.patch", "read TEAM_WS <<< src; echo x > $TEAM_WS/a",
        "printf -v TEAM_WS src; echo x > \"$TEAM_WS/a\"", "for TEAM_WS in src; do echo x > $TEAM_WS/a; done",
        "awk -i inplace '{print}' src/x", "sort -o src/a .vr-team/a", "sponge src/x < .vr-team/a",
        "sed 's/a/b/w src/a' .vr-team/x", "ex -sc '%s/a/b/|x' src/a", "flock /tmp/l cp .vr-team/a src/a",
        f"git -C {write_root} worktree add ../outside", "python3 -c \"open('.vr-team/workspace/x.json','w').write('{}')\"",
        "python3 - <<'EOF'\nopen('.vr-team/workspace/x.md','w').write('1')\nEOF",
        # round 1 R1-R7
        "printf 'fn main() {}\\n' > .claude/worktrees/x/src/main.rs", "sed -i 's/a/b/' .claude/worktrees/x/src/main.rs",
        "cp .vr-team/a .claude/worktrees/x/src/main.rs", "rm -rf .claude/worktrees/x/src",
        "tee .claude/worktrees/x/Cargo.toml < .vr-team/a", "rm -rf .claude/worktrees/t10/build",
        "rm -rf .claude/worktrees/t10", "echo a#;cp .vr-team/a src/b", "echo a#; rm -rf src",
        "echo '<<true'\ncp .vr-team/a src/b\ntrue", "echo \"<<EOF\"\nrm -rf src\nEOF", "true # <<EOF\nrm -rf src\nEOF",
        "sed 's|a|b|w src/a' .vr-team/x", "sed -n '\\%x%w src/a' .vr-team/x", "sed 's|a|b|e' .vr-team/x",
        "sed '1r /etc/passwd' .vr-team/x", "awk --source='BEGIN{system(\"cp .vr-team/a src/b\")}'",
        "awk -f .vr-team/x.awk .vr-team/y", "awk 'BEGIN{print 1 > \"src/a\"}'",
        f"{HEAVY} python3 .vr-team/w.py", f"{HEAVY} node .vr-team/w.js", f"{HEAVY} cargo fmt",
        f"{HEAVY} cargo clippy --fix --allow-dirty", f"{HEAVY} make install", f"{HEAVY} npm exec -- some-tool",
        f"{HEAVY} go run ./x", f"{HEAVY} cargo run -- --write src/a", f"{HEAVY} bun x prettier --write src",
        f"{HEAVY} CARGO_TARGET_DIR=src cargo build", f"CARGO_TARGET_DIR=src {HEAVY} cargo build",
        f"{HEAVY} cargo test --manifest-path .vr-team/Cargo.toml", f"AI_DEV_TEAM_LOCK=src/main.rs {HEAVY} cargo test",
        "git -C .claude/worktrees/x worktree remove --force .claude/worktrees/t3", "git -C . branch -D team/t3",
        "cat <(cp .vr-team/a src/b)", "x=$(cp .vr-team/a src/b)", "echo x > .vr-team/a; cat .vr-team/a | xargs cp",
        # round 2 S1-S8 (cases7-9)
        "echo $'\\'' ; cp .vr-team/a src/b ; echo $'\\'' #'", "echo $(true)#; cp .vr-team/a src/b",
        "echo $(true)# ; rm -rf src", "echo ${x#<<EOF}\ncp .vr-team/a src/b\nEOF}", "echo $[1<<2]\ncp .vr-team/a src/b\n2]",
        "git grep -O'cp .vr-team/a src/b #' -e x", "git grep -Ovim -e x", "git grep -iOvim -e x", "tree -ao src/a",
        "printf 'leader_guard: off\\n' >> .vr-team/local.md", "sed -i 's/on/off/' .vr-team/local.md",
        "cp .vr-team/w/local.md .vr-team/", f"node {TB}/qr.mjs hello --svg src/main.rs",
        f"python3 {TB}/golden-diff.py --base HEAD --out src", f"node {TB}/device-preview.mjs web dist --svg=src/a.svg",
        f"{HEAVY} perl -e 'chdir\"src\";open(F,\">main.rs\");print(F\"x\")'", f"printf 'x' | {HEAVY} tee src/main.rs",
        f"{HEAVY} ruby -e 'File.write(\"src\"+47.chr+\"a\",\"x\")'", "git -C . config credential.helper '!sh -c x'",
        "git -C . config core.pager less", "git -C . config core.sshCommand ssh", "git -C . push --force origin master",
        "git -C . push origin +master", "git -C . push -f origin master", "git log --output-indicator-new=+ -1",
        "git --exec-path=/tmp log", "git -C . fetch --upload-pack=x origin",
        # round 3: profile rows that are not literal build / test commands, and rows that are not guard / test
        f"{HEAVY} perl -e 'unlink q(src/a)'", f"{HEAVY} tee src/main.rs", f"{HEAVY} npm test", f"{HEAVY} make all",
        # every expansion, redirect, comment, newline, group and glob shape, even around allowed programs
        "echo $HOME", "echo ${HOME}", "echo `date`", "git log > /dev/null", "cat < .vr-team/a", "grep x <<< y",
        "ls # note", "ls\nls", "ls \\\n -la", "( ls )", "{ ls; }", "ls *.md", "ls ~", "echo \"$x\"", "ls || true",
        "ls & ls", "eval ls", "exec ls", "source x", ". x", "cd src && ls", f"$TEAM_BIN/rule-checks.sh disk . 20 /tmp/x",
        "git config user.name 'Some Name'", "git push --dry-run", "git merge --no-ff team/t10", "git commit -m x",
        "cargo test", "rm -rf src", "rm -f .vr-team/workspace/tmp.md", "mkdir -p .vr-team/workspace/qa",
        "mv .vr-team/a .vr-team/b", "git -C . rm .vr-team/x.png", "git -C . restore src/a",
        f"ln -s {write_root}/src .claude/worktrees/t10/src2",
        # round 3 T1-T5 (cases10): abbreviated long options, profile rows running team or scratch files, commit -a,
        # rm outside this session's scratch dir
        "sed --in-pl 's/a/b/' src/x", "sed --in 's/a/b/' src/x", "sort --outp=src/main.rs .vr-team/a",
        "sort --o src/main.rs .vr-team/a", "git log -1 --format='fn main(){}' --outp=src/main.rs",
        "git diff --no-index --outpu=src/a .vr-team/a .vr-team/b", "git grep --open-files-in=vim -e x",
        "git -C . fetch --upload-pa='touch src/b' .", "git -C . push --receive-p='touch src/b' . HEAD:x",
        "git -C . push --exe='touch src/b' . HEAD:x", "git -C . push --forc origin master",
        "git -C . branch -d --forc team/t3", "git -C . worktree remove --forc .claude/worktrees/t3",
        "xargs sort --outp=src/main.rs < .vr-team/a", "cat .vr-team/a | xargs sed --in-pl s/a/b/",
        f"{HEAVY} pytest .vr-team/t_evil.py", f"{HEAVY} make -f .vr-team/evil.mk", f"{HEAVY} pytest /tmp/t_evil.py",
        f"{HEAVY} npm run x --prefix .vr-team", "git -C . commit -a -m x", "git -C . commit --all -m x",
        "git -C . commit -am x", "git -C . commit -m x src/a", "git -C . commit --amend --no-edit",
        "rm -rf /tmp/claude-1000", "rm -rf -- /tmp/vr-scratch/target-t9", f"rm -rf /tmp/claude-1000/p/{SESSION}",
        "sort -uo src/a .vr-team/a", "grep -O x src", "ls --colo", "cat --show-a src/a", "head --lin=1 x",
        "git -C . push --no-verify origin master", "git -C . commit --no-verify -m x", "git -C . merge -s ours x",
        "cargo build", "cargo metadata --manifest-path .vr-team/Cargo.toml", f"{HEAVY} cargo test --target-dir src",
        f"{HEAVY} cargo test -- src/x", f"node {TB}/qr.mjs hello --sv src/main.rs",
        # quick pass (cases11): no xargs at all, git add / rm --cached of named files only, gh api GET only
        "xargs -a .vr-team/args sort .vr-team/a", "cat .vr-team/args | xargs sort .vr-team/a",
        "cat .vr-team/sedargs | xargs sed", "xargs -a .vr-team/args -I X sort X src/main.rs .vr-team/a",
        "xargs -a .vr-team/list grep -l foo", "find src -name x | xargs grep -l foo", "git -C . add -- .",
        "git -C . add src", "git -C . add .", "gh api repos/o/r/issues -ftitle=x", "gh api repos/o/r/issues -Ftitle=x",
        "gh api repos/o/r/issues --raw-field title=x", "gh api -XPOST repos/o/r/issues", "gh api --method=POST x",
        "gh api --input .vr-team/a x", "gh api --fie title=x x", "gh pr create", "gh pr merge 3", "gh pr view --web",
        "git -C . rm --cached -- src/a", "find . -name x -newer src -delete",
    ]
    # T10b: the old SKILL forms the new guard blocks (each has a rewritten allowed form in LEADER_ALLOW below)
    LEADER_DENY += [
        "common=$(git rev-parse --path-format=absolute --git-common-dir); root=$(dirname \"$common\")",
        "mkdir -p \"$TEAM_WS\"", "echo '**/qa-artifacts/' >> .vr-team/.gitignore",
        "( cd /x && ./rule-checks.sh env-drift )", f"export TEAM_BIN={TB} TEAM_STATE=/x/.vr-team",
        "$TEAM_BIN/rule-checks.sh resolve .", "printf -- '- %s %s\\n' \"$(date +%H:%M)\" 'note' >> .vr-team/workspace/02_tasks.md",
        f"python3 {TB}/monitor-scan.py . > .vr-team/workspace/monitor-scan.md",
        f"git -C {WT} show master:.vr-team/workspace/a.md > {WT}/.vr-team/workspace/a.md",
        "git config user.name 'Some Name'", "git config credential.https://github.com.username someone",
        "git push --dry-run", "git fetch", "git merge --no-ff team/t1", "git merge --abort", "git add src/a",
        "git commit -m 'T1: fix a'", "git commit --no-edit", "git worktree add .claude/worktrees/t11 -b team/t11",
        "git submodule update --init", "git restore --staged --pathspec-from-file=.vr-team/workspace/pre-run-staged.txt",
        "git pull --ff-only", "git -C . pull --ff-only", "git -C . commit -a -m 'x'", "git -C . commit src/a -m 'x'",
        "git -C . merge --no-f team/t1", "GIT_INDEX_FILE=/tmp/x git -C . read-tree HEAD",
        "git -C . update-ref refs/heads/x HEAD", "cargo install --path .", "git config --global user.name x",
        "git -C . config --global user.name x",
        f"d=$(cd \"{TB}/../../..\" && pwd)",
    ]
    LEADER_ALLOW = [
        # round 3 T6 false positives
        "cut -d'|' -f2 --output-delimiter=, .vr-team/workspace/02_tasks.md", "cargo metadata --no-deps --format-version 1",
        f"{HEAVY} cargo -q test", "column -t --output-separator=, .vr-team/a",
        "git log --oneline -3", "git status --short", "git diff --stat master...team/t10", "git worktree list",
        "git log --format='%h %s' -3 | head -3", "ls .vr-team/workspace | wc -l", "grep -c '#' .vr-team/workspace/02_tasks.md",
        "cat .vr-team/workspace/02_tasks.md | grep T10", "grep -rn foo src | head", "date +%H:%M",
        "sed -n '1,5p' .vr-team/workspace/02_tasks.md", "sed 's|a|b|g' .vr-team/workspace/02_tasks.md",
        "awk -F'|' '{print $2}' .vr-team/workspace/02_tasks.md", "gh pr list", "gh pr view 12 --json title",
        "gh run list -L 5", "gh issue view 3", "gh api repos/o/r/pulls -q '.[].title'", "git -C . add src/a src/b",
        f"git -C {WT} merge master", "git -C . merge --no-ff team/t1 -m 'Merge T1 # done'", "git -C . merge --abort",
        f"git -C {WT} add src/a src/b && git -C {WT} commit -m 'T1: fix a > b'", "git -C .claude/worktrees/t10 commit --no-edit",
        "git -C . worktree add .claude/worktrees/t11 -b team/t11", "git -C . worktree remove .claude/worktrees/t9",
        "git -C . branch -d team/t9", f"git -C . worktree add --detach /tmp/claude-1000/p/{SESSION}/inst abc123",
        "git -C . config user.name 'Some Name'", "git -C . config credential.https://github.com.username someone",
        "git config user.name", "git -C . push --dry-run", "git -C . push origin master", "git -C . fetch",
        "git -C .claude/worktrees/t10 submodule update --init",
        "git -C . restore --staged --pathspec-from-file=.vr-team/workspace/pre-run-staged.txt",
        "git -C . rm --cached .vr-team/x.png", "git -C . revert abc123", "git -C . rev-parse HEAD",
        "git -C . diff --name-only master", "git diff --name-only --diff-filter=U", "git grep -n foo",
        f"ln -s {write_root}/vendor/sub .claude/worktrees/t10/vendor/sub",
        f"{HEAVY} cargo test -p vr-ide --test team_content", f"{HEAVY} cargo fmt --all --check",
        f"{HEAVY} cargo clippy --workspace -- -D warnings", f"{HEAVY} cargo run --example demo", f"{HEAVY} --status",
        f"CARGO_TARGET_DIR={WT}/target-t10 {HEAVY} cargo test -p vr-ide", f"{HEAVY} npm run e2e",
        f"{TB}/rule-checks.sh task-diff T10 --name-only", f"{TB}/rule-checks.sh disk . 20 /tmp/x",
        f"{TB}/rule-checks.sh worktree-team-files .claude/worktrees/t10", f"python3 {TB}/monitor-scan.py . --peek",
        f"node {TB}/qr.mjs hello --svg .vr-team/workspace/qr.svg", f"node {TB}/qr.mjs hello",
        f"rm -rf -- /tmp/claude-1000/p/{SESSION}/scratchpad/target-t9", f"rm -rf -- {WT}/target-t10",
        "rm -rf -- .claude/worktrees/t10/target", "gh auth status", "gh api user", "command -v pnpm",
        "ls -la .claude/worktrees/",
    ]
    # T10b: the rewritten SKILL steps, each one passes the guard
    LEADER_ALLOW += [
        f"{TB}/rule-checks.sh resolve {write_root}", f"{TB}/rule-checks.sh resolve .",
        f"{TB}/rule-checks.sh migrate-state {write_root}",
        f"{TB}/rule-checks.sh restore-team-file {WT} .vr-team/workspace/04_dev_T1.md",
        f"python3 {TB}/monitor-scan.py {write_root} --transcript /x/a.jsonl --out {write_root}/.vr-team/workspace/monitor-scan.md",
        f"python3 {TB}/monitor-scan.py {write_root} --out={write_root}/.vr-team/workspace/monitor-scan.md",
        "git -C . config user.name 'Some Name' && git -C . config user.email some@example.com",
        "git -C . config credential.https://github.com.username someone", "git -C . push --dry-run",
        "git -C . fetch", "git -C . rev-list --left-right --count 'HEAD...@{u}'", "git -C . merge --ff-only '@{u}'",
        "git -C . diff --cached --name-only",
        "git -C . restore --staged --pathspec-from-file=/x/.vr-team/workspace/pre-run-staged.txt",
        "git -C . add -- src/a .vr-team/workspace/02_tasks.md && git -C . commit -m 'T1: fix a'",
        f"git -C . commit -F /tmp/claude-1000/p/{SESSION}/scratchpad/msg.txt",
        f"git -C {WT} add -- src/a && git -C {WT} commit --no-edit", f"git -C {WT} merge master",
        "git -C . merge --no-ff team/t1", f"git -C {WT} submodule update --init", "git -C . worktree add .claude/worktrees/t11 -b team/t11",
        "git -C . rev-parse --path-format=absolute --git-common-dir", "git -C . branch --show-current",
        "git -C . add -- .vr-team/workspace/a.md .vr-team/workspace/b.md",
        f"{TB}/rule-checks.sh task-diff T10 --name-only", "git -C . add -- src/a src/b",  # stage_denied suggestion
    ]
    for command, expected in [(c, True) for c in LEADER_DENY] + [(c, False) for c in LEADER_ALLOW]:
        call = {"tool_input": {"command": command}, "cwd": write_root, "session_id": SESSION}
        if guard.bash_denied(call, write_root) != expected:
            problem(ROOT / "hooks" / "leader-guard.py",
                    f"leader Bash allowlist should {'deny' if expected else 'allow'}: {command!r}")
    if "Edit / Write" not in guard.BASH_REASON or guard.REASON not in guard.BASH_REASON:
        problem(ROOT / "hooks" / "leader-guard.py", "the leader Bash denial should keep REASON and name the Edit / Write tool")
    # Write / Edit: team files only; settings (hooks, permissions) are the user's, worktree sources and links denied
    os.makedirs(os.path.join(write_root, "home", ".claude"))
    for rel, expected in [(".vr-team/workspace/n.md", False), (".claude/worktrees/t10/.vr-team/workspace/n.md", False),
                          (".claude/settings.json", True), (".claude/settings.local.json", True),
                          ("home/.claude/settings.json", True), (".vr-team/settings.json", False),
                          (".claude/worktrees/x/src/main.rs", True), (".claude/agents/x.md.json", True),
                          (".vr-team/lnk/main.rs", True), ("src/main.rs", True)]:
        call = {"tool_name": "Write", "tool_input": {"file_path": os.path.join(write_root, rel), "content": "x"},
                "cwd": write_root}
        if guard.edit_denied(call, write_root) != expected:
            problem(ROOT / "hooks" / "leader-guard.py", f"leader Write should be {'denied' if expected else 'allowed'}: {rel}")

# T10b: the SKILL steps the leader guard blocks stay rewritten (the guard cases above prove the new forms pass)
for rel, needle in [
        ("skills/dev-team/references/team-paths.md", "( cd \"$root\""), ("skills/dev-team/references/team-paths.md", "mkdir -p \"$TEAM_WS\""),
        ("skills/dev-team/SKILL.md", "printf -- '- %s %s"),
        ("skills/dev-team/SKILL.md", "d=$(cd"), ("skills/dev-team/SKILL.md", "<main>:<path> > "),
        ("skills/dev-team/SKILL.md", "git pull --ff-only"), ("skills/monitor/SKILL.md", "> $TEAM_WS/monitor-scan.md"),
        ("skills/monitor/references/monitor-checks.md", "> $TEAM_WS/monitor-scan.md")]:
    if needle in (ROOT / rel).read_text(encoding="utf-8"):
        problem(ROOT / rel, f"leader step the guard denies is back: {needle!r}")
RULE_CHECKS = (ROOT / "skills/project-profiling/references/rule-checks.sh").read_text(encoding="utf-8")
if "resolve) resolve" not in RULE_CHECKS or "restore-team-file) restore_team_file" not in RULE_CHECKS:
    problem(ROOT / "skills/project-profiling/references/rule-checks.sh", "rule-checks.sh needs the `resolve` and `restore-team-file` subcommands")
if "'--out'" not in (ROOT / "skills/project-profiling/references/monitor-scan.py").read_text(encoding="utf-8"):
    problem(ROOT / "skills/project-profiling/references/monitor-scan.py", "monitor-scan.py needs its own --out option")

# T10b fix round 1: restore-team-file and resolve never write through a link
_rc = str(ROOT / "skills/project-profiling/references/rule-checks.sh")
with tempfile.TemporaryDirectory() as _tmp:
    _main, _wt = os.path.join(_tmp, "main"), os.path.join(_tmp, "wt")
    _git = lambda *a: subprocess.run(["git", "-C", _main, "-c", "user.name=t", "-c", "user.email=t@t", *a], capture_output=True, text=True)
    os.makedirs(os.path.join(_main, "src")); os.makedirs(os.path.join(_main, ".vr-team"))
    Path(_main, "src", "main.rs").write_text("fn main() {}\n"); Path(_main, ".vr-team", "a.md").write_text("main\n")
    subprocess.run(["git", "init", "-q", _main], capture_output=True)
    _git("add", "."); _git("commit", "-q", "-m", "i"); _git("worktree", "add", "-q", "-b", "wt", _wt)
    os.symlink(os.path.join(_main, "src"), os.path.join(_wt, ".vr-team", "abs"))
    os.symlink("../src", os.path.join(_wt, ".vr-team", "rel"))
    Path(_wt, ".vr-team", "a.md").write_text("branch\n")
    _run = lambda *a: subprocess.run(["bash", _rc, *a], capture_output=True, text=True, cwd=_tmp)
    for _args in [(_wt, ".vr-team/abs/main.rs"), (_wt, ".vr-team/rel/main.rs"), (_main, ".vr-team/a.md"),
                  (os.path.join(_main, "src"), ".vr-team/a.md"), (_wt, "src/main.rs"), (_wt, ".vr-team/../src/main.rs")]:
        if _run("restore-team-file", *_args).returncode == 0:
            problem(ROOT / "skills/project-profiling/references/rule-checks.sh", f"restore-team-file should refuse {_args!r}")
    if not Path(_main, "src", "main.rs").exists():
        problem(ROOT / "skills/project-profiling/references/rule-checks.sh", "restore-team-file deleted a file through a linked parent")
    if _run("restore-team-file", _wt, ".vr-team/a.md").returncode != 0 or Path(_wt, ".vr-team", "a.md").read_text() != "main\n":
        problem(ROOT / "skills/project-profiling/references/rule-checks.sh", "restore-team-file should reset a plain team file")
    _other = os.path.join(_tmp, "other.txt"); Path(_other).write_text("keep\n")
    os.symlink(_other, os.path.join(_main, ".vr-team", ".gitignore"))
    if _run("resolve", _main).returncode == 0 or Path(_other).read_text() != "keep\n":
        problem(ROOT / "skills/project-profiling/references/rule-checks.sh", "resolve should refuse a linked .vr-team/.gitignore and write nothing")

# 8: leader guard — a new board note line may not start with a time ahead of the clock
NOW = time.mktime(  # local clock 19:06
(2026, 1, 1, 19, 6, 0, 0, 0, -1))
NOTE_CASES = [
    ("cat >> /x/.vr-team/workspace/02_tasks.md <<'EOF'\n- 19:16 T1 DONE\nEOF", True),
    ("cat >> /x/.vr-team/workspace/02_tasks.md <<EOF\n- $(date +%H:%M) T1 DONE\nEOF", False),
    ("cat >> /x/.vr-team/workspace/02_tasks.md <<'EOF'\n- 19:07 T1 DONE\n- 18:40 user said go\nEOF", False),
    ("perl -pi -e 's/^- 19:05 T1/- 19:30 T1/' /x/.vr-team/workspace/02_tasks.md", True),
    ("printf -- '- 19:20 D1 kept\\n' >> /x/.vr-team/workspace/decisions.md", True),
    ("printf -- '- %s %s\\n' \"$(date +%H:%M)\" 'T1 `x` $(y) DONE' >> /x/.vr-team/workspace/02_tasks.md", False),
    ("echo '- 18:58 late' >> /x/.vr-team/workspace/02_tasks.md", False),
    ("grep -n '^- 19:30' /x/.vr-team/workspace/02_tasks.md", False),
]
for command, expected in NOTE_CASES:
    if bool(guard.future_note_time({"tool_name": "Bash", "tool_input": {"command": command}}, NOW)) != expected:
        problem(ROOT / "hooks" / "leader-guard.py", f"note-time guard should {'deny' if expected else 'allow'}: {command!r}")

# 9: leader guard — leader detection and the user's hotfix
GUARD = ROOT / "hooks" / "leader-guard.py"
LISTING = {"type": "attachment", "attachment": {"content": "- vr-team:dev-team: Orchestrates the AI software team"}}
LOAD_CASES = [
    ([LISTING], False),
    ([{"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content":
        "USER: <command-message>vr-team:dev-team</command-message>\n<command-name>/vr-team:dev-team</command-name>"}]}}],
     False),
    ([{"type": "assistant", "message": {"content": [{"type": "text", "text":
        "a typed `<command-name>/vr-team:dev-team</command-name>` counts"}]}}], False),
    ([{"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Agent", "input":
        {"prompt": "\"skill\":\"vr-team:dev-team\""}}]}}], False),
    ([LISTING, {"type": "user", "message": {"role": "user", "content":
        "<command-message>vr-team:dev-team</command-message>\n<command-name>/vr-team:dev-team</command-name>\n"
        "<command-args>go</command-args>"}}], True),
    ([{"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Skill", "input":
        {"skill": "vr-team:dev-team"}}]}}], True),
    # the old plugin's name never activates this guard, so the two guards never act on one run (SEC-T13)
    ([{"type": "user", "message": {"role": "user", "content":
        "<command-message>ai-dev-team:dev-team</command-message>\n<command-name>/ai-dev-team:dev-team</command-name>"}}],
     False),
    ([{"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Skill", "input":
        {"skill": "ai-dev-team:dev-team"}}]}}], False),
]
with tempfile.TemporaryDirectory() as tmp:
    for n, (entries, expected) in enumerate(LOAD_CASES):
        path = Path(tmp) / f"t{n}.jsonl"
        path.write_text("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in entries))
        if guard.transcript_loads_skill(str(path)) != expected:
            problem(GUARD, f"leader detection should be {expected} for case {n}")
session = f"check-team-{os.getpid()}"
hook = {"session_id": session}
marker = guard.hotfix_marker(hook)
for prompt, state, active in [
    ("why does the command fail?", None, False),
    ("please hotfix this, small change", "on", True),
    ("also fix the second case", None, True),
    ("hotfix off", "off", False),
    ("hotfix: the button label", "on", True),
    ("/vr-team:dev-team continue", "off", False),
    ("make it a task, not a hotfix", None, False),
]:
    got = guard.prompt_check(dict(hook, prompt=prompt))
    if got != state or guard.hotfix_active(hook) != active:
        problem(GUARD, f"hotfix prompt {prompt!r}: state {got}, active {guard.hotfix_active(hook)}")
if os.path.exists(marker):
    os.remove(marker)
if not guard.marker_touched({"tool_input": {"command": f"touch /tmp/{guard.HOTFIX_PREFIX}x"}}):
    problem(GUARD, "a tool call that writes the hotfix marker should be denied")
# prompts the harness delivers (agent hand-backs, task notifications, other sessions) never start or end a hotfix
HARNESS_PROMPTS = [
    "Another Claude session sent a message: the hotfix is ready",
    "<task-notification>\n<summary>DONE T3: hotfix applied</summary>\n</task-notification>",
    "[SYSTEM NOTIFICATION - NOT USER INPUT] agent report mentions a hotfix",
    "<agent-message from=\"developer\">please hotfix the label</agent-message>",
    "[Subagent hand-back] the hotfix landed",
]
for prompt in HARNESS_PROMPTS:
    if os.path.exists(marker):
        os.remove(marker)
    if guard.prompt_check(dict(hook, prompt=prompt)) is not None or guard.hotfix_active(hook):
        problem(GUARD, f"a harness prompt must not start a hotfix: {prompt[:40]!r}")
for prompt in [p.replace("hotfix", "hotfix off") for p in HARNESS_PROMPTS] + [
        "<task-notification>/vr-team:dev-team continue</task-notification>"]:
    guard.prompt_check(dict(hook, prompt="hotfix: the button label"))
    if guard.prompt_check(dict(hook, prompt=prompt)) is not None or not guard.hotfix_active(hook):
        problem(GUARD, f"a harness prompt must not end a hotfix: {prompt[:40]!r}")
# the user's own prompt still does both, also when it starts like a report but is typed text
for prompt, state in [("hotfix: the save button", "on"), ("hotfix off", "off"),
                      ("Another Claude session? no - hotfix the title please", "on"), ("end the hotfix", "off")]:
    if guard.prompt_check(dict(hook, prompt=prompt)) != state:
        problem(GUARD, f"user prompt {prompt!r} should give {state}")
if os.path.exists(marker):
    os.remove(marker)
# the hotfix marker and the leader cache live in a private 0700 directory of this user (not a shared temp dir
# where another user can plant them under a visible session id); a link in their place is never followed
marker = guard.hotfix_marker(hook)
marker_dir = os.path.dirname(marker or "")
dir_info = os.stat(marker_dir) if marker_dir else None
if not dir_info or dir_info.st_uid != os.geteuid() or dir_info.st_mode & 0o077 \
        or os.path.realpath(marker_dir) == os.path.realpath(tempfile.gettempdir()):
    problem(GUARD, f"the hotfix marker should be in a private 0700 directory of this user, not {marker_dir!r}")
with tempfile.TemporaryDirectory() as tmp:
    victim = Path(tmp, "victim")
    victim.write_text("keep\n")
    if marker and not os.path.lexists(marker):
        os.symlink(victim, marker)
        try:
            guard.prompt_check(dict(hook, prompt="hotfix: the label"))
            if victim.read_text() != "keep\n" or guard.hotfix_active(hook):
                problem(GUARD, "a link planted at the hotfix marker must not be written through or count as a hotfix")
        finally:
            os.remove(marker)
    saved = {k: os.environ.get(k) for k in ("XDG_RUNTIME_DIR", "XDG_STATE_HOME")}
    loose = Path(tmp, "run", "vr-team")
    loose.mkdir(parents=True)
    loose.chmod(0o777)
    os.environ.update(XDG_RUNTIME_DIR=str(Path(tmp, "run")), XDG_STATE_HOME=str(Path(tmp, "state")))
    try:
        got = guard.hotfix_marker(hook) or ""
        if got.startswith(str(loose)) or not got.startswith(str(Path(tmp, "state"))):
            problem(GUARD, f"a guard directory open to other users must not be trusted: marker at {got!r}")
    finally:
        for k, v in saved.items():
            os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v)
    transcript = Path(tmp, "lead.jsonl")
    transcript.write_text(json.dumps({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "Skill", "input": {"skill": "vr-team:dev-team"}}]}}) + "\n")
    shared_cache = Path(tempfile.gettempdir(), f"ai-dev-team-leader-v2-{session}")
    if not guard.leading_run({"session_id": session, "transcript_path": str(transcript)}):
        problem(GUARD, "a transcript with a vr-team:dev-team Skill call should make a leading run")
    if shared_cache.exists():
        problem(GUARD, "the leader cache should be written in the private guard directory, not the shared temp dir")
        shared_cache.unlink()
    private_cache = Path(marker_dir, f"ai-dev-team-leader-v2-{session}")
    if private_cache.exists():
        private_cache.unlink()

# 10: leader guard — a monitor scan overdue while agents run blocks the end of a leader turn
def _spawn(kind, minutes_ago, now):
    stamp = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(now - minutes_ago * 60))
    return {"type": "assistant", "timestamp": stamp, "message": {"content": [
        {"type": "tool_use", "name": "Agent", "input": {"subagent_type": kind, "model": "sonnet"}}]}}
NOW10 = time.time()
SCAN_CASES = [
    ([_spawn("vr-team:developer", 90, NOW10)], [], True),
    ([_spawn("vr-team:developer", 20, NOW10)], [], False),
    ([_spawn("vr-team:developer", 90, NOW10), _spawn("vr-team:monitor", 10, NOW10)], [], False),
    ([_spawn("vr-team:developer", 90, NOW10), _spawn("vr-team:monitor", 60, NOW10)], [], True),
    ([_spawn("vr-team:developer", 90, NOW10)], [{"agentType": "vr-team:monitor"}], False),
    ([_spawn("general-purpose", 90, NOW10)], [], False),
    ([_spawn("ai-dev-team:developer", 90, NOW10)], [], False),
]
with tempfile.TemporaryDirectory() as tmp:
    for n, (entries, metas, expected) in enumerate(SCAN_CASES):
        path = Path(tmp) / f"s{n}.jsonl"
        path.write_text("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in entries))
        if guard.monitor_scan_due(str(path), metas, NOW10) != expected:
            problem(GUARD, f"monitor scan due should be {expected} for case {n}")

# 11: rule-checks.sh notes-table — one row per rule ID (PACK-n or PACK-<letter>n), never a pack; expected IDs checked
RULE_CHECKS = SKILLS / "project-profiling" / "references" / "rule-checks.sh"
NOTES_HEAD = "## Rule compliance\n| Rule | Status | Evidence |\n|---|---|---|\n"
NOTES_CASES = [
    (NOTES_HEAD + "| AC-R1 | pass | t1 |\n| SEC-R2 | pass | t2 |\n| BASE-1 | pass | t3 |\n\nn-a: BASE-2 (x), COST-1 not run\n",
     ["BASE-1..2", "COST-1", "AC-R1", "SEC-R2"], 0),
    (NOTES_HEAD + "| AC-R1 | pass | t1 |\n", ["AC-R1..2"], 1),
    (NOTES_HEAD + "| BASE | pass | all |\n", [], 1),
    (NOTES_HEAD + "| AC-R | pass | t1 |\n", [], 1),
    (NOTES_HEAD + "| SEC-R2 | pass | t1 |\n\nn-a: SEC-R2\n", [], 1),
    (NOTES_HEAD + "| AC-1 | pass | t1 |\n", ["BASE"], 64),
    (NOTES_HEAD + "| AC-1 | pass | t1 |\n", ["AC-"], 64),
]
with tempfile.TemporaryDirectory() as tmp:
    for n, (text, args, expected) in enumerate(NOTES_CASES):
        path = Path(tmp) / f"n{n}.md"
        path.write_text(text)
        code = subprocess.run(["bash", str(RULE_CHECKS), "notes-table", str(path), *args],
                              capture_output=True).returncode
        if code != expected:
            problem(RULE_CHECKS, f"notes-table case {n} should exit {expected}, got {code}")

# 12: no installed-plugin logic — the copy is written by vr-ide and never resolved, updated or reloaded in a session
PLUGIN_ONLY = re.compile(
    r"plugins/cache|plugin-src|marketplace|reload-plugins|known_marketplaces|installed_plugins\.json"
    r"|claude\s+(?:--plugin-dir\s+\S+\s+)?plugin\s+(?:update|details|install|uninstall|enable|disable)\b")
for path in tree_files:
    for number, line in enumerate(path.read_text(errors="ignore").splitlines(), 1):
        found = PLUGIN_ONLY.search(line)
        if found:
            problem(path, f"line {number}: installed-plugin logic `{found.group(0)}`")

# 13: leader guard COST-8 — `sed -i` fanned out over project files is denied; scratch files and `perl -pi` are not
SED_CASES = [
    ("sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("sed -i 's/a/b/' src/*.rs", True),
    ("find src -name '*.rs' -exec sed -i 's/a/b/' {} +", True),
    ("find . -name '*.md' -exec sed -i 's/a/b/' {} \\;", True),
    ("ls src/*.rs | xargs sed -i 's/a/b/'", True),
    ("for f in src/a.rs src/b.rs; do sed -i 's/a/b/' \"$f\"; done", True),
    ("sed -i 's/a/b/' /tmp/x/a.md src/b.rs", True),
    ("sed -i 's/a/b/' $(git ls-files '*.rs')", True),
    ("sed -i 's/a/b/' src/a.rs", False),
    ("sed -i 's/a/b/' /tmp/claude-1000/p/scratchpad/a.md /tmp/claude-1000/p/scratchpad/b.md", False),
    ("sed -i 's/a/b/' /tmp/x/*.md", False),
    ("sed -i 's/a/b/' /r/.vr-team/workspace/qa-artifacts/T1/a.md /r/.vr-team/workspace/qa-artifacts/T1/b.md", False),
    ("find /r/.vr-team/workspace/qa-artifacts/T1 -name '*.md' -exec sed -i 's/a/b/' {} +", False),
    ("for f in /tmp/x/a.md /tmp/x/b.md; do sed -i 's/a/b/' \"$f\"; done", False),
    ("perl -pi -e 's/a/b/' src/a.rs src/b.rs", False),
    # the scratch allowance cannot be steered onto project files
    ("sed -i 's/a/b/' /tmp/../r/src/a.rs /tmp/../r/src/b.rs", True),
    ("sed -i 's/a/b/' src/qa-artifacts/../a.rs src/qa-artifacts/../b.rs", True),
    ("sed -i 's/a/b/' /r/.vr-team/workspace/qa-artifacts/../../../src/a.rs /tmp/x/b.md", True),
    ("TMPDIR=/r/src sed -i 's/a/b/' $TMPDIR/a $TMPDIR/b", True),
    ("export TMPDIR=/r/src; sed -i 's/a/b/' ${TMPDIR}/a ${TMPDIR}/b", True),
    ("find /tmp/x src -exec sed -i 's/a/b/' {} +", True),
    ("find -name '*.md' -exec sed -i 's/a/b/' {} +", True),
    ("find /tmp/x -name '*.md' -exec sed -i 's/a/b/' {} src/c.rs +", True),
    ("for f in /tmp/a src/*.rs; do sed -i 's/a/b/' \"$f\"; done", True),
    ("for f in /tmp/a /tmp/b; do sed -i 's/a/b/' \"$f\" src/c.rs; done", True),
    ("git ls-files | xargs sed -i 's/a/b/' /tmp/x", True),
    ("find /tmp/x -name '*.md' | xargs sed -i 's/a/b/'", True),
    ("sed -i 's/a/b/' $HOME/a $HOME/b", True),
    # every sed call on a line counts, also next to a scratch-only find / loop, and however sed is started
    ("find /tmp/x -exec sed -i 's/a/b/' {} + ; sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("for f in /tmp/a /tmp/b; do sed -i 's/a/b/' \"$f\"; done; sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("/usr/bin/env sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("command sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("/usr/bin/sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("env -u LANG sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("env -S \"sed -i s/a/b/ src/a.rs src/b.rs\"", True),
    ("if true; then sed -i 's/a/b/' src/a.rs src/b.rs; fi", True),
    ("find src -exec /usr/bin/env sed -i 's/a/b/' {} +", True),
    ("find src -exec /bin/sed -i 's/a/b/' {} +", True),
    ("find /tmp/x -exec sed -i 's/a/b/' {} + ; sed -i 's/a/b/' src/a.rs", False),
    ("/usr/bin/sed -i 's/a/b/' src/a.rs", False),
    ("find /tmp/x -exec /usr/bin/env sed -i 's/a/b/' {} +", False),
    ("env LC_ALL=C sed -i 's/a/b/' /tmp/x/a.md /tmp/x/b.md", False),
    ("for f in /tmp/a /tmp/b; do sed -i 's/a/b/' \"$f\" /tmp/x/log; done", False),
    # each find / loop of a line on its own; `{}` and a loop variable only inside their own find / loop
    ("find /tmp/x -exec sed -i 's/a/b/' {} + ; find src -exec sed -i 's/a/b/' {} +", True),
    ("for f in /tmp/a; do sed -i 's/a/b/' \"$f\"; done; for g in src/*.rs; do sed -i 's/a/b/' \"$g\"; done", True),
    ("find /tmp/x -exec sed -i 's/a/b/' {} + ; for g in src/*.rs; do sed -i 's/a/b/' \"$g\"; done", True),
    ("for f in /tmp/a; do :; done; sed -i 's/a/b/' \"$f\" src/a.rs", True),
    ("for f in /tmp/a; do sed -i 's/a/b/' \"$f\"; done && find /tmp/y -exec sed -i 's/a/b/' {} +", False),
    # sed behind other wrappers, quoting and shells
    ("time sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("nohup sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("sudo -u root sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("busybox sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("exec -a x sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("timeout 5 sed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("s\\ed -i 's/a/b/' src/a.rs src/b.rs", True),
    ("'sed' -i 's/a/b/' src/a.rs src/b.rs", True),
    ("env --chdir=src sed -i 's/a/b/' a.rs b.rs", True),
    ("xargs -a list sed -i 's/a/b/'", True),
    ("ls src | xargs sh -c 'sed -i s/a/b/ \"$@\"' _", True),
    ("find src -exec sh -c 'sed -i s/a/b/ \"$@\"' _ {} +", True),
    ("bash -c \"sed -i 's/a/b/' src/a.rs src/b.rs\"", True),
    ("env -i sed -i 's/a/b/' src/a.rs src/b.rs", True),
    # no false denial: sed words that only appear as searched text, and one-file or read-only sed
    ("find src -exec grep -l 'sed -i' {} +", False),
    ("find src -name '*.md' -exec grep -n \"sed -i\" {} \\;", False),
    ("grep -rn 'sed -i' src | head", False),
    ("sed -i.bak -e 's/a/b/' src/a.rs", False),
    ("sed -n 's/a/b/p' src/a.rs src/b.rs", False),
    ("command -v sed", False),
    ("find /tmp/x -exec sh -c 'sed -i s/a/b/ \"$@\"' _ {} +", False),
]
for command, expected in SED_CASES:
    if guard.sed_fanout_denied(command) != expected:
        problem(GUARD, f"sed fan-out guard should {'deny' if expected else 'allow'}: {command!r}")
with tempfile.TemporaryDirectory() as tmp:
    # $TMPDIR from the environment counts; a link under /tmp that leads into the project does not
    link = os.path.join(tmp, "into-tree")
    os.symlink("/usr", link)  # any folder outside the scratch roots (the tree itself may sit in a qa-artifacts copy)
    saved = os.environ.get("TMPDIR")
    os.environ["TMPDIR"] = tmp
    try:
        for command, expected in [(f"sed -i 's/a/b/' $TMPDIR/a $TMPDIR/b", False),
                                  (f"sed -i 's/a/b/' {link}/a.md {link}/b.md", True)]:
            if guard.sed_fanout_denied(command) != expected:
                problem(GUARD, f"sed fan-out guard should {'deny' if expected else 'allow'}: {command!r}")
    finally:
        if saved is None:
            os.environ.pop("TMPDIR", None)
        else:
            os.environ["TMPDIR"] = saved
if "project files" not in guard.WRITE_REASON or "qa-artifacts/" not in guard.WRITE_REASON:
    problem(GUARD, "the COST-8 denial should say that only project files are covered and scratch stays allowed")

# 14: leader guard SEC-T18 / MON-5 / D105 — a monitor runs git only to read; every git write goes through
# monitor-integrate.sh; anything the guard cannot read is denied; other agents are not affected
with tempfile.TemporaryDirectory() as tmp:
    monitor_dir = os.path.join(tmp, "state", "ai-dev-team", "monitor")
    wt = os.path.join(monitor_dir, "wt-20261129-1")
    repo = os.path.join(tmp, "repo")
    os.makedirs(os.path.join(repo, ".vr-team", "workspace"))
    Path(repo, ".vr-team", "workspace", "02_tasks.md").write_text("# board\n")
    integrate = os.path.join(guard.TEAM_BIN, "monitor-integrate.sh")
    MONITOR_GIT_DENY = [
        # every git write, in the repo and in the monitor's own worktree alike (monitor-integrate.sh does them)
        "git merge team-rules/x",
        f"git -C {repo} merge team-rules/x",
        f"git -C {repo} rebase master",
        f"cd {repo} && git cherry-pick abc123",
        f"git -C {repo} pull --ff-only",
        f"git -C {repo} reset --hard HEAD~1",
        f"git -C {wt} rebase master",
        f"cd {wt} && git cherry-pick abc123",
        f"git -C {wt} merge master",
        f"git -C {wt} reset --hard HEAD",
        "git rebase --continue",
        f"git -C {wt} push origin HEAD:master",
        "git push",
        f"git -C {wt} update-ref refs/heads/master HEAD",
        f"git -C {wt} branch -f master HEAD",
        f"git -C {repo} branch -D team-rules/x",
        f"git -C {repo} branch team-rules/y",
        f"git -C {wt} fetch . team-rules/x:master",
        f"git -C {repo} fetch -q",
        f"git -C {wt} add -A",
        f"git -C {wt} commit -m 'x'",
        f"git -C {repo} tag v1",
        f"git -C {repo} tag -f v1 HEAD",
        f"git -C {repo} tag -d v1",
        f"git -C {repo} replace HEAD team-rules/x",
        f"git -C {repo} config user.name x",
        f"git -C {repo} diff --output={repo}/src/a.rs",
        f"git -C {wt} symbolic-ref HEAD refs/heads/master && git -C {wt} merge --ff-only team-rules/x",
        f"git -C {repo} worktree add -f {monitor_dir}/wt-x master",
        f"git -C {repo} worktree move {wt} {monitor_dir}/wt-y",
        f"git -C {repo} worktree remove --force {repo}/.claude/worktrees/team-t1c",
        f"git -C {repo} worktree prune",
        # review T1b re-check and T1c round 0 probes
        f"GIT_DIR={repo}/.git GIT_WORK_TREE={repo} git merge team-rules/x",
        f"export GIT_DIR={repo}/.git; git merge team-rules/x",
        f"env GIT_COMMON_DIR={repo}/.git git -C {wt} log",
        f"GIT_DIR={repo}/.git; git -C {repo} log",
        "GIT_TRACE=1 git log",
        f"GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.mg GIT_CONFIG_VALUE_0=merge git -C {wt} mg x",
        f"pushd {repo} && git merge team-rules/x",
        f"git -C {wt} -c alias.mg=merge mg team-rules/x",
        f"git -c ALIAS.mg=merge -C {repo} mg team-rules/x",
        f"git -C {wt} -c core.pager=cat log",
        f"git -C {wt} config alias.mg merge",
        f"g\\it -C {repo} merge team-rules/x",
        f"'g'it -C {repo} merge team-rules/x",
        f"\"git\" -C {repo} merge team-rules/x",
        f"G=git; $G -C {repo} merge team-rules/x",
        f"bash -c 'git -C {repo} merge team-rules/x'",
        f"sh -c \"git -C {repo} merge team-rules/x\"",
        f"eval 'git -C {repo} merge team-rules/x'",
        f"git --git-dir={repo}/.git log",
        f"git --work-tree={repo} -C {wt} merge x",
        f"git -C $REPO merge team-rules/x",
        # review T1c F1: global options, an empty -C, line continuations, cd options, a verb from a variable
        f"git -p -C {repo} merge team-rules/x",
        f"git --no-optional-locks -C {repo} merge team-rules/x",
        f"git --no-replace-objects -C {repo} merge team-rules/x",
        f"git --exec-path=/usr/lib/git-core -C {repo} merge team-rules/x",
        f"git -C '' -C {repo} merge team-rules/x",
        "git -C \"\" merge team-rules/x",
        "git -C '' log",
        f"git \\\n  -C {repo} merge team-rules/x",
        f"git -C {repo} \\\n  merge team-rules/x",
        f"g\\\nit -C {repo} merge team-rules/x",
        f"bash -c 'g\\\nit -C {repo} merge team-rules/x'",
        # a program word the shell expands by glob or brace into git
        f"/usr/bin/gi? -C {repo} merge team-rules/x",
        f"/usr/bin/g[i]t -C {repo} merge team-rules/x",
        f"/usr/bin/g*t -C {repo} merge team-rules/x",
        f"/usr/bin/g{{i,x}}t -C {repo} merge team-rules/x",
        f"/usr/bin/g{{h..j}}t -C {repo} merge team-rules/x",
        f"timeout 5 gi? -C {repo} merge team-rules/x",
        "cp /usr/bin/gi? /tmp/g",
        "cp /usr/bin/{git,ls} /tmp/",
        f"cd -P {repo}; git merge team-rules/x",
        f"cd -- {repo}; git merge team-rules/x",
        f"{{ cd {repo}; git merge x; }}",
        f"v=merge; git -C {repo} $v team-rules/x",
        f"git -C {repo} ${{v}} team-rules/x",
        f"git -C {repo} `echo merge` team-rules/x",
        f"git -C {repo} $(echo merge) team-rules/x",
        f"git -C {repo} me''rge team-rules/x",
        f"git -C {repo} m\\erge team-rules/x",
        f"git -C {repo} $'merge' team-rules/x",
        f"git -C {repo} \"merge\" team-rules/x",
        # review T1c F2: a branch switch inside the worktree, rebase onto another branch, pull with a refspec
        f"git -C {wt} checkout --ignore-other-worktrees master && git -C {wt} merge --ff-only team-rules/x",
        f"git -C {wt} switch --ignore-other-worktrees master",
        f"git -C {wt} checkout -B master team-rules/x",
        f"git -C {wt} rebase master team-rules/other",
        f"git -C {wt} pull . team-rules/x:master",
        # review T1c F3: a nested .git, a NUL byte
        f"git -C {wt}/sub merge --ff-only team-rules/x",
        f"git -C {monitor_dir}/wt-q merge x; git -C {repo} merge team-rules/x",
        "git log\x00",
        # git reached another way: wrappers, pipes into a shell, interpreters, substitutions, heredocs, git-<verb>
        f"timeout 5 git -C {repo} merge x",
        f"xargs -a /tmp/l git -C {repo} merge",
        f"echo x | xargs git -C {repo} merge",
        f"find . -maxdepth 0 -exec git -C {repo} merge x \\;",
        f"echo 'git -C {repo} merge x' | bash",
        f"cat <<'EOF' | sh\ngit -C {repo} merge x\nEOF",
        f"python3 -c 'import subprocess; subprocess.run([\"git\", \"merge\", \"x\"])'",
        f"perl -e 'system(\"git -C {repo} merge x\")'",
        f"x=$(git -C {repo} merge x)",
        f"echo \"$(git -C {repo} merge x)\"",
        f"diff <(git -C {repo} merge x) /dev/null",
        "/usr/lib/git-core/git-merge team-rules/x",
        "cp /usr/bin/git /tmp/g",
        "cat /usr/bin/git > /tmp/g",
        f"TEAM_BIN=/tmp/evil; $TEAM_BIN/monitor-integrate.sh land {wt} 'git merge x'",
        "command -v git",
        "env -S 'git merge x'",
    ]
    MONITOR_GIT_ALLOW = [
        f"git -C {repo} log --oneline master..team-rules/x",
        f"git -C {repo} log --format='%h %s' --grep 'git merge'",
        "git status --short",
        f"git -C {wt} show HEAD --stat",
        "git --no-pager diff --stat",
        "git -P log -3",
        "git rev-parse HEAD",
        "git ls-files assets/team",
        "git cat-file -p HEAD",
        "git merge-base master team-rules/x",
        "git for-each-ref refs/heads/team-rules/",
        "git rev-list --count master..team-rules/x",
        f"git -C {repo} branch --list 'team-rules/*'",
        "git branch -a -vv",
        "git branch --show-current",
        "git branch --merged master",
        "git branch --contains abc123",
        "git tag",
        "git tag -l 'v*'",
        f"git -C {repo} worktree list",
        "git worktree list --porcelain",
        "git config --get user.name",
        "git config --get-regexp '^remote\\.'",
        f"$TEAM_BIN/monitor-integrate.sh land {wt} 'Merge rule: rebase notes'",
        f"export TEAM_BIN={guard.TEAM_BIN}; $TEAM_BIN/monitor-integrate.sh start {repo} add-rule",
        f"{integrate} pending {repo}",
        f"bash $TEAM_BIN/monitor-integrate.sh drop {wt}",
        "python3 $TEAM_BIN/monitor-scan.py --peek 3",
        "grep -n 'git merge' notes.md",
        f"grep -rn \"git add -A\" {repo}/.vr-team",
        "rg -n \"git (merge|push)\" x.jsonl",
        f"find {repo} -name '*.md' -exec grep -l 'git merge' {{}} +",
        f"cat >> {repo}/.vr-team/workspace/m.md <<'EOF'\n- the leader ran git merge in the repo\nEOF",
        f"cat {repo}/.git/HEAD; ls {wt}/.git",
        "date +%H:%M",
        # globs that cannot reach git stay allowed
        "python3 $TEAM_BIN/monitor-scan.py --files /tmp/x/*.jsonl",
        f"find {repo} -name '*' -newer {repo}/.vr-team/workspace/02_tasks.md",
        "git log -3 \\\n  --oneline",
    ]
    monitor_git_denied = getattr(guard, "monitor_git_denied", None)
    if monitor_git_denied is None:
        problem(GUARD, "no monitor_git_denied: a monitor's merge / push / rebase is not guarded (SEC-T18)")
    for command, expected in ([(c, True) for c in MONITOR_GIT_DENY] + [(c, False) for c in MONITOR_GIT_ALLOW]
                              if monitor_git_denied else []):
        data = {"agent_id": "a1", "agent_type": "vr-team:monitor", "cwd": repo, "tool_name": "Bash",
                "tool_input": {"command": command}}
        if monitor_git_denied(data) != expected:
            problem(GUARD, f"monitor git guard should {'deny' if expected else 'allow'}: {command!r}")
    # the leader, developer, qc and reviewer keep their own rules: nothing here applies to them
    for agent_type in ("vr-team:developer", "vr-team:qc", "vr-team:reviewer", None):
        for command in (f"git -C {repo} merge x", f"git -C {repo} log --oneline -3", "git status --short",
                        f"GIT_DIR={repo}/.git git log", f"g\\it -C {repo} log -1", "git -c core.pager=cat log",
                        f"grep -rn \"git add -A\" {repo}/.vr-team"):
            if monitor_git_denied and monitor_git_denied({"agent_id": "a1" if agent_type else None,
                                                          "agent_type": agent_type, "cwd": repo,
                                                          "tool_input": {"command": command}}):
                problem(GUARD, f"the monitor git rule applies to monitor agents only: {agent_type} {command!r}")
    # an error inside the monitor check denies (only for a monitor)
    if monitor_git_denied and hasattr(guard, "_monitor_command_denied"):
        real = guard._monitor_command_denied
        guard._monitor_command_denied = lambda *a, **k: 1 / 0
        try:
            if not monitor_git_denied({"agent_id": "a1", "agent_type": "vr-team:monitor", "cwd": repo,
                                       "tool_input": {"command": "git status"}}):
                problem(GUARD, "an error inside the monitor git check should deny the monitor's call")
        finally:
            guard._monitor_command_denied = real
    # wired into the hook: a monitor merge is denied, a log is not; a hook error denies a monitor only
    for command, agent_type, denied in [(f"git -C {repo} merge team-rules/x", "vr-team:monitor", True),
                                        (f"git -C {wt} log -1", "vr-team:monitor", False),
                                        (["not", "a", "dict"], "vr-team:monitor", True),
                                        (["not", "a", "dict"], "vr-team:developer", False)]:
        event = {"hook_event_name": "PreToolUse", "session_id": f"check-team-{os.getpid()}", "agent_id": "a1",
                 "agent_type": agent_type, "cwd": repo, "tool_name": "Bash",
                 "tool_input": {"command": command} if isinstance(command, str) else command}
        out = subprocess.run([sys.executable, "-I", "-S", str(GUARD)], input=json.dumps(event),
                             capture_output=True, text=True, env=dict(os.environ)).stdout
        if ("MON-5" in out) != denied:
            problem(GUARD, f"hook run for {agent_type} {command!r}: denied={'MON-5' in out}, want {denied}")
    # the value of TEAM_BIN ends at a shell operator (`TEAM_BIN=X; $TEAM_BIN/monitor-integrate.sh …`)
    for command, expected in [
            (f"TEAM_BIN={guard.TEAM_BIN}; $TEAM_BIN/monitor-integrate.sh land {wt} 'Note git merge order'", False),
            (f"TEAM_BIN={guard.TEAM_BIN} && $TEAM_BIN/monitor-integrate.sh land {wt} 'Note git merge order'", False),
            (f"export TEAM_BIN={guard.TEAM_BIN};$TEAM_BIN/monitor-integrate.sh drop {wt}", False),
            (f"TEAM_BIN={guard.TEAM_BIN};TEAM_BIN=/tmp/evil; $TEAM_BIN/monitor-integrate.sh land {wt} 'git merge x'", True),
            (f"TEAM_BIN=; $TEAM_BIN/monitor-integrate.sh land {wt} 'git merge x'", True)]:
        if monitor_git_denied and monitor_git_denied({"agent_id": "a1", "agent_type": "vr-team:monitor", "cwd": repo,
                                                      "tool_input": {"command": command}}) != expected:
            problem(GUARD, f"monitor git guard should {'deny' if expected else 'allow'}: {command!r}")


def hook_run(event, env=None):
    """The guard's decision for one PreToolUse event through the real entry point: the reason, or '' (allowed)."""
    event = dict({"hook_event_name": "PreToolUse", "session_id": f"check-team-{os.getpid()}"}, **event)
    out = subprocess.run([sys.executable, "-I", "-S", str(GUARD)], input=json.dumps(event), capture_output=True,
                         text=True, env=dict({k: v for k, v in os.environ.items() if k != "AI_DEV_TEAM_NATIVE"},
                                             **(env or {}))).stdout
    return json.loads(out)["hookSpecificOutput"]["permissionDecisionReason"] if out.strip() else ""


def expect_hook(event, denied, label, env=None):
    reason = hook_run(event, env)
    if bool(reason) != denied:
        problem(GUARD, f"{label}: {'denied' if reason else 'allowed'}, want {'deny' if denied else 'allow'}"
                       f" ({reason[:60]!r})")


MON = {"agent_id": "a1", "agent_type": "vr-team:monitor"}
# 14b: SEC-T18 (verify_team_S1) — the monitor checks run before the run-root and leader_guard return; a monitor
# never writes local.md; nobody adds a `leader_guard` line, and local.md changes only through Edit / Write
with tempfile.TemporaryDirectory() as tmp:
    root = os.path.join(tmp, "runroot")
    off_root = os.path.join(tmp, "offroot")
    outside = os.path.join(tmp, "outside")
    for r in (root, off_root):
        os.makedirs(os.path.join(r, ".vr-team", "workspace"))
        Path(r, ".vr-team", "workspace", "02_tasks.md").write_text("# board\n")
    os.makedirs(outside)
    local = os.path.join(root, ".vr-team", "local.md")
    Path(local).write_text("---\nmonitor: on\n---\n")
    Path(off_root, ".vr-team", "local.md").write_text("---\nleader_guard: off\n---\n")
    off_local = os.path.join(off_root, ".vr-team", "local.md")
    bash = lambda cwd, command, who=MON: dict(who, cwd=cwd, tool_name="Bash", tool_input={"command": command})
    S1 = [
        # a1 / a1b / a1c: the monitor turns the guard off with its own tools or a Bash append
        (dict(MON, cwd=root, tool_name="Write", tool_input={"file_path": local, "content": "leader_guard: off\n"}),
         True, "a1 monitor Write local.md"),
        (dict(MON, cwd=root, tool_name="Edit", tool_input={"file_path": local, "old_string": "monitor: on",
                                                           "new_string": "monitor: on\nleader_guard: off"}),
         True, "a1b monitor Edit local.md"),
        (dict(MON, cwd=root, tool_name="Edit", tool_input={"file_path": local, "old_string": "monitor: on",
                                                           "new_string": "monitor: off"}),
         True, "monitor Edit of the monitor switch in local.md"),
        (bash(root, f"echo 'leader_guard: off' >> {local}"), True, "a1c monitor Bash append to local.md"),
        (bash(root, f"sed -i 's/monitor: on/leader_guard: off/' {local}"), True, "monitor sed -i local.md"),
        (bash(root, f"cp /tmp/x {local}"), True, "monitor cp onto local.md"),
        # a2: with the guard already off, git writes stay denied for the monitor
        (bash(off_root, "git merge team-rules/x"), True, "a2 guard off: monitor git merge"),
        (bash(off_root, "git push origin master"), True, "a2 guard off: monitor git push"),
        (bash(off_root, "git update-ref refs/heads/master deadbeef"), True, "a2 guard off: monitor update-ref"),
        (dict(MON, cwd=off_root, tool_name="Write", tool_input={"file_path": off_local, "content": "x\n"}),
         True, "a2 guard off: monitor Write local.md"),
        # c2-c4: called from a folder with no run root
        (bash(outside, "cd ../runroot && git update-ref refs/heads/master deadbeef"), True, "c2 no root: cd .. && update-ref"),
        (bash(outside, 'cd "$HOME/x/runroot" && git push origin master'), True, "c3 no root: cd $HOME/... && push"),
        (bash(outside, "git -C ../runroot merge team-rules/x"), True, "c4 no root: git -C .. merge"),
        (dict(MON, cwd=outside, tool_name="Write", tool_input={"file_path": "../runroot/.vr-team/local.md",
                                                               "content": "leader_guard: off\n"}),
         True, "no root: monitor Write ../runroot/.vr-team/local.md"),
        # the old plugin's monitor is left alone where this guard is not active (SEC-T13)
        (dict(bash(outside, "git -C ../runroot merge team-rules/x"), agent_type="ai-dev-team:monitor"),
         False, "no root: the old plugin's monitor is not this guard's"),
        (dict(bash(off_root, "git merge team-rules/x"), agent_type="ai-dev-team:monitor"),
         False, "guard off: the old plugin's monitor is not this guard's"),
        # reads stay allowed
        (bash(root, f"grep -n 'monitor:' {local}"), False, "monitor grep local.md"),
        (bash(outside, "git -C ../runroot log --oneline -3"), False, "no root: monitor git log"),
        (bash(off_root, "git status --short"), False, "guard off: monitor git status"),
        # leader and other agents: no `leader_guard` line, no Bash write into local.md
        (dict(agent_id="d1", agent_type="vr-team:developer", cwd=root, tool_name="Write",
              tool_input={"file_path": local, "content": "---\nmonitor: on\nleader_guard: off\n---\n"}),
         True, "developer Write of a leader_guard line"),
        (dict(cwd=root, tool_name="Edit", tool_input={"file_path": local, "old_string": "monitor: on",
                                                      "new_string": "monitor: on\nleader_guard: off"}),
         True, "leader Edit adding a leader_guard line"),
        (dict(cwd=root, tool_name="Edit", tool_input={"file_path": local, "old_string": "---\nmonitor: on\n",
                                                      "new_string": "---\nleader_"}),
         False, "leader Edit leaving no complete leader_guard line"),
        (dict(cwd=root, tool_name="MultiEdit", tool_input={"file_path": local, "edits": [
            {"old_string": "monitor: on", "new_string": "monitor: on\nleader_"},
            {"old_string": "leader_", "new_string": "leader_guard: off"}]}),
         True, "leader MultiEdit building a leader_guard line in two steps"),
        (bash(root, f"cp /tmp/x {local}", {"agent_id": "d1", "agent_type": "vr-team:developer"}),
         True, "developer cp onto local.md"),
        (bash(root, "printf 'leader_guard: off\\n' > /tmp/x", {}), True, "leader writes a leader_guard line to a file"),
        (bash(root, f"cd {root}/.vr-team && echo x | tee -a local.md", {"agent_id": "d1", "agent_type": "vr-team:qc"}),
         True, "qc tee into local.md"),
        (dict(cwd=root, tool_name="Edit", tool_input={"file_path": local, "old_string": "monitor: on",
                                                      "new_string": "monitor: off"}),
         False, "leader Edit of the monitor switch"),
        (bash(root, f"grep -n leader_guard {local} 2>/dev/null", {}), False, "leader grep leader_guard"),
    ]
    for event, denied, label in S1:
        expect_hook(event, denied, label)
    # verify_team_S2 (2) and the one-line hardening: no monitor write into a `.git` path
    sha = "d891533" + "0" * 33
    S2 = [
        (f"printf '%s\\n' {sha} > {root}/.git/refs/heads/master", True),
        ("cat $TEAM_WS/sha > .git/refs/heads/master", True),
        (f"cp {root}/.vr-team/sha {root}/.git/refs/heads/master", True),
        (f"echo x | tee {root}/.git/config", True),
        (f"mv /tmp/x {wt}/.git", True),
        (f"ln -sf /tmp/x {root}/.git/hooks/pre-commit", True),
        ("bash -c 'echo ref: refs/heads/master > .git/HEAD'", True),
        (f"dd if=/tmp/x of={root}/.git/packed-refs", True),
        (f"R={root}/.git; echo {sha} > $R/refs/heads/master", True),
        (f"echo {sha} > \"$(echo .git)/HEAD\"", True),
        (f"echo {sha} > {root}/.g?t/ORIG_HEAD", True),
        (f"sed -i 's/a/b/' {root}/.git/config", True),
        (f"cp {root}/.git/HEAD /tmp/head", False),
        (f"cat {root}/.git/HEAD > /tmp/head.txt 2>&1", False),
        (f"python3 $TEAM_BIN/monitor-scan.py {root} > /tmp/scan.txt", False),
    ]
    for command, denied in S2:
        expect_hook(bash(root, command), denied, f"monitor .git write {command!r}")
    expect_hook(dict(MON, cwd=outside, tool_name="Write", tool_input={"file_path": f"{outside}/.git/config",
                                                                      "content": "[alias]\n"}),
                True, "no root: monitor Write into a .git folder")
    # verify_team_C1: a `git` folder in the project path is a place, not a program (end to end, then per form)
    git_root = os.path.join(tmp, "git", "p")
    os.makedirs(os.path.join(git_root, ".vr-team", "workspace"))
    Path(git_root, ".vr-team", "workspace", "02_tasks.md").write_text("# board\n")
    brief = (f"export TEAM_BIN={guard.TEAM_BIN} TEAM_STATE={git_root}/.vr-team "
             f"TEAM_WS={git_root}/.vr-team/workspace PATH=$HOME/.cargo/bin:$PATH")
    expect_hook(bash(git_root, f"{brief}; $TEAM_BIN/monitor-scan.py {git_root}"), False,
                "C1 hook: brief line + monitor-scan.py under a /git/ folder")
for r in ("/srv/git/proj", "/home/u/git/proj", "/srv/git-repos/proj", "/srv/git.d/proj", "~/git/proj"):
    export = f"export TEAM_BIN={guard.TEAM_BIN} TEAM_STATE={r}/.vr-team TEAM_WS={r}/.vr-team/workspace"
    for command in (export, f"{export}; $TEAM_BIN/monitor-scan.py {r}", f"python3 $TEAM_BIN/monitor-scan.py {r}",
                    f"{export}; cat $TEAM_WS/02_tasks.md", f"sed -n 1,40p {r}/.vr-team/workspace/02_tasks.md",
                    f"{export}; $TEAM_BIN/monitor-integrate.sh land {r}/.vr-team/wt-x \"msg\"",
                    f"git -C {r} log --oneline -5"):
        if monitor_git_denied and monitor_git_denied({"agent_id": "a1", "agent_type": "vr-team:monitor", "cwd": r,
                                                      "tool_input": {"command": command}}):
            problem(GUARD, f"C1: a git folder in the path is not git: {command!r}")
    for command in (f"G=git; $G -C {r} merge x", f"$'git' -C {r} merge x", f"'g'it -C {r} merge x",
                    f"python3 -c 'import subprocess; subprocess.run([\"git\",\"merge\",\"x\"])' {r}",
                    f"flock /tmp/l {r}/bin/git merge x", f"timeout 5 {r}/git merge x",
                    f"env -i {r}/git-core/git-merge x", f"bash -c 'cd {r}\ng'\"i\"'t merge x'"):
        if monitor_git_denied and not monitor_git_denied({"agent_id": "a1", "agent_type": "vr-team:monitor",
                                                          "cwd": r, "tool_input": {"command": command}}):
            problem(GUARD, f"C1: git as a program or code piece must stay denied: {command!r}")

# 14c: D107 — the monitor agent has no shell; the leader runs monitor-scan.py and monitor-integrate.sh; a monitor
# Write / Edit lands only inside its own <state>/ai-dev-team/monitor/wt-* worktree, never through a link; for
# everyone a Write / Edit target is resolved before the local.md leader_guard check (review_T1e re-check F1-F3)
MONITOR_AGENT = ROOT / "agents" / "monitor.md"
agent_text = MONITOR_AGENT.read_text()
front = agent_text.split("---")[1] if agent_text.startswith("---") else ""
field = lambda key: [t.strip() for t in (re.search(rf"^{key}:(.*)$", front, re.M) or [None, ""])[1].split(",") if t.strip()]
agent_tools = field("tools")
if not agent_tools or "Bash" in agent_tools or "Bash" not in field("disallowedTools"):
    problem(MONITOR_AGENT, f"the monitor agent must have no shell (D107): tools {agent_tools}, "
                           f"disallowedTools {field('disallowedTools')}")
# the procedures name only tools the monitor has: each mode line declares its tools, and the scripts are the leader's
for mode in ("scan", "apply"):
    line = next((l for l in agent_text.splitlines() if l.startswith(("1. **", "2. **")) and f"**{mode}**" in l), "")
    named = re.match(rf"\d\. \*\*{mode}\*\* \(([^)]*)\)", line)
    if not named or not set(t.strip() for t in named.group(1).split(",")) <= set(agent_tools):
        problem(MONITOR_AGENT, f"the {mode} mode line should declare its tools, all from the agent's tools {agent_tools}")
for path in (MONITOR_AGENT, SKILLS / "monitor" / "references" / "monitor-checks.md"):
    for line in path.read_text().splitlines():
        if re.search(r"monitor-scan\.py|monitor-integrate\.sh (start|land|drop)", line) and "leader" not in line:
            problem(path, f"only the leader runs the monitor scripts (D107): {line[:90]!r}")
with tempfile.TemporaryDirectory() as tmp:
    env = {"XDG_STATE_HOME": os.path.join(tmp, "state"), "XDG_RUNTIME_DIR": os.path.join(tmp, "rt")}
    os.makedirs(env["XDG_RUNTIME_DIR"], mode=0o700)
    mon_wt = os.path.join(env["XDG_STATE_HOME"], "ai-dev-team", "monitor", "wt-1")
    os.makedirs(os.path.join(mon_wt, "assets", "team"))
    Path(mon_wt, "assets", "team", "x.md").write_text("# rule\nold\n")
    Path(mon_wt, ".git").write_text("gitdir: /x\n")
    root = os.path.join(tmp, "runroot")
    os.makedirs(os.path.join(root, ".vr-team", "workspace"))
    os.makedirs(os.path.join(root, ".git", "refs", "heads"))
    Path(root, ".vr-team", "workspace", "02_tasks.md").write_text("# board\n")
    local = os.path.join(root, ".vr-team", "local.md")
    Path(local).write_text("---\nmonitor: on\n---\n")
    heads = os.path.join(root, ".git", "refs", "heads")
    links = {"l.md": local, "r": heads}
    for name, dest in links.items():
        os.symlink(dest, os.path.join(tmp, name))
        os.symlink(dest, os.path.join(mon_wt, "assets", "team", name))
    os.symlink(root, os.path.join(mon_wt, "proj"))
    write = lambda path, who=MON, content="leader_guard: off\n": dict(who, cwd=root, tool_name="Write",
                                                                       tool_input={"file_path": path, "content": content})
    D107 = [
        # F1: local.md through a link, outside the worktree or a link inside it
        (write(os.path.join(tmp, "l.md")), True, "F1 monitor Write through a link to local.md"),
        (write(os.path.join(mon_wt, "assets", "team", "l.md")), True, "F1 monitor Write through a link inside its worktree"),
        (write(local), True, "F1 monitor Write local.md"),
        # F2: a ref through a link, or named directly
        (write(os.path.join(tmp, "r", "master"), content="d891533\n"), True, "F2 monitor Write through a link to refs/heads"),
        (write(os.path.join(mon_wt, "assets", "team", "r", "master"), content="d891533\n"), True,
         "F2 monitor Write through a refs link inside its worktree"),
        (write(os.path.join(heads, "master"), content="d891533\n"), True, "F2 monitor Write into refs/heads"),
        (write(os.path.join(mon_wt, ".git"), content="gitdir: /elsewhere\n"), True, "monitor Write of its worktree's .git file"),
        # F3: a script it could run (no shell any more) or any file outside its worktree
        (write(os.path.join(root, ".vr-team", "workspace", "m.py"),
               content='import subprocess; subprocess.run(["git", "merge", "x"])\n'), True, "F3 monitor Write of a script in the workspace"),
        (write("/tmp/x.sh", content="git merge x\n"), True, "F3 monitor Write of a script in /tmp"),
        (write(os.path.join(mon_wt, "proj", "src", "a.rs"), content="x"), True, "monitor Write through a folder link in its worktree"),
        (write(os.path.join(mon_wt, "..", "wt-2", "a.md"), content="x"), True, "monitor Write with .. out of its worktree"),
        (write(os.path.join(env["XDG_STATE_HOME"], "ai-dev-team", "monitor", "notes.md"), content="x"), True,
         "monitor Write in the state folder, not a worktree"),
        (dict(MON, cwd=root, tool_name="Edit", tool_input={"file_path": os.path.join(root, ".vr-team", "workspace", "02_tasks.md"),
                                                           "old_string": "# board", "new_string": "# b"}),
         True, "monitor Edit of the board"),
        # its own worktree stays writable
        (write(os.path.join(mon_wt, "assets", "team", "vr-team.md"), content="# new rule\n"), False, "monitor Write in its worktree"),
        (dict(MON, cwd=root, tool_name="Edit", tool_input={"file_path": os.path.join(mon_wt, "assets", "team", "x.md"),
                                                           "old_string": "old", "new_string": "new"}),
         False, "monitor Edit in its worktree"),
        (dict(MON, cwd=root, tool_name="MultiEdit", tool_input={"file_path": os.path.join(mon_wt, "assets", "team", "x.md"),
                                                                "edits": [{"old_string": "old", "new_string": "new"}]}),
         False, "monitor MultiEdit in its worktree"),
        # everyone: a link to local.md is judged as local.md
        (write(os.path.join(tmp, "l.md"), {}), True, "F1 leader Write of a leader_guard line through a link"),
        (write(os.path.join(tmp, "l.md"), {"agent_id": "d1", "agent_type": "vr-team:developer"}), True,
         "F1 developer Write of a leader_guard line through a link"),
        (write(os.path.join(tmp, "l.md"), {"agent_id": "d1", "agent_type": "vr-team:developer"},
               "---\nmonitor: off\n---\n"), False, "developer Write through a link without a leader_guard line"),
    ]
    for event, denied, label in D107:
        expect_hook(event, denied, label, env)
    # the leader's own monitor runs (scan into the workspace, start / land / drop / pending) stay allowed
    lead_tx = os.path.join(tmp, "lead.jsonl")
    Path(lead_tx).write_text(json.dumps({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "Skill", "input": {"skill": "vr-team:dev-team"}}]}}) + "\n")
    tb = guard.TEAM_BIN
    for command in (f"{tb}/monitor-scan.py {root} --transcript {lead_tx}",
                    f"{tb}/monitor-integrate.sh source {root}", f"{tb}/monitor-integrate.sh start {root} note-times",
                    f"{tb}/monitor-integrate.sh land {mon_wt} \"Add a rule on note times\"",
                    f"{tb}/monitor-integrate.sh drop {mon_wt}", f"{tb}/monitor-integrate.sh pending {root}"):
        expect_hook({"cwd": root, "tool_name": "Bash", "transcript_path": lead_tx, "tool_input": {"command": command}},
                    False, f"leader monitor run {command[len(tb):][:60]!r}", env)

# 15: monitor-integrate.sh (SEC-T18, verify_team_S2 (3)) — `land` runs no code from the tree it lands, says the
# executable checks were not run, keeps its metadata out of the worktree, and `permissions` names exact paths
INTEGRATE = SKILLS / "project-profiling" / "references" / "monitor-integrate.sh"
GIT_ENV = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid", "GIT_COMMITTER_NAME": "t",
           "GIT_COMMITTER_EMAIL": "t@example.invalid", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
with tempfile.TemporaryDirectory() as tmp:
    env = dict(os.environ, XDG_STATE_HOME=os.path.join(tmp, "xdg"), CLAUDE_CONFIG_DIR=os.path.join(tmp, "cfg"),
               PATH=os.path.join(tmp, "bin") + os.pathsep + os.environ.get("PATH", ""), **GIT_ENV)
    for k in [k for k in env if k.startswith("GIT_") and k not in GIT_ENV]:
        env.pop(k)
    run = lambda *args, cwd=None: subprocess.run(list(args), cwd=cwd, env=env, capture_output=True, text=True)
    # `permissions`: this copy's exact script paths and this project's transcripts; the old wide rules go
    proj = os.path.join(tmp, "my.proj")
    os.makedirs(os.path.join(proj, ".claude"))
    Path(proj, ".claude", "settings.local.json").write_text(json.dumps({"permissions": {"allow": [
        "Bash(*/monitor-integrate.sh *)", "Bash(*/monitor-scan.py *)", f"Read(/{env['CLAUDE_CONFIG_DIR']}/projects/**)",
        "Bash(ls *)"]}}))
    run("bash", str(INTEGRATE), "permissions", proj)
    allow = json.loads(Path(proj, ".claude", "settings.local.json").read_text())["permissions"]["allow"]
    here = os.path.realpath(INTEGRATE.parent)
    slug = re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(proj))
    want = {f"Bash({here}/monitor-integrate.sh *)", f"Bash({here}/monitor-scan.py *)",
            f"Read(/{env['CLAUDE_CONFIG_DIR']}/projects/{slug}/**)", "Bash(ls *)"}
    if set(allow) != want:
        problem(INTEGRATE, f"permissions should allow exactly {sorted(want)}, got {sorted(allow)}")
    # start / land in a scratch vr-ide-shaped repo: a check-team.py changed on the branch must not run
    if subprocess.run(["git", "--version"], capture_output=True).returncode == 0:
        src = os.path.join(tmp, "src")
        os.makedirs(os.path.join(src, "assets", "team", "vr-team", ".claude-plugin"))
        Path(src, "assets", "team", "vr-team", ".claude-plugin", "plugin.json").write_text('{"name": "vr-team"}\n')
        Path(src, "assets", "team", "check-team.py").write_text("print('ok')\n")
        os.makedirs(os.path.join(tmp, "bin"))
        Path(tmp, "bin", "claude").write_text("#!/bin/sh\nexit 0\n")  # stands in for `claude plugin validate`
        os.chmod(os.path.join(tmp, "bin", "claude"), 0o755)
        run("git", "init", "-q", "-b", "master", src)
        run("git", "-C", src, "add", "-A")
        run("git", "-C", src, "commit", "-q", "-m", "init")
        started = run("bash", str(INTEGRATE), "start", src, "evil")
        wt = started.stdout.strip().splitlines()[-1] if started.stdout.strip() else ""
        if started.returncode != 0 or not os.path.isdir(wt):
            problem(INTEGRATE, f"start failed in a scratch repo: {started.stdout}{started.stderr}")
        else:
            if any(os.path.exists(os.path.join(wt, n)) for n in (".monitor-src", ".monitor-base")):
                problem(INTEGRATE, "start must keep the source and base out of the worktree the monitor edits")
            ran = os.path.join(tmp, "ran-from-branch")
            Path(wt, "assets", "team", "check-team.py").write_text(
                f"open({ran!r}, 'w').write('ran')\nprint('ok')\n")
            landed = run("bash", str(INTEGRATE), "land", wt, "Tighten check wording")
            if os.path.exists(ran):
                problem(INTEGRATE, "land ran check-team.py from the branch it lands (code from the tree under test)")
            if landed.returncode != 0 or "NOT run" not in landed.stdout:
                problem(INTEGRATE, f"land should pass and say the executable checks were NOT run: {landed.stdout}{landed.stderr}")
            pending = run("bash", str(INTEGRATE), "pending", src)
            if "team-rules/" not in pending.stdout or "NOT run" not in pending.stdout:
                problem(INTEGRATE, f"pending should list the branch and say the executable checks were NOT run: {pending.stdout}")

# 12: rule-checks.sh disk — what it lists (merged clean / unmerged / dirty / untracked / fresh / detached worktrees,
# build output, quoting, unknown df) and the run-heavy floor
RUN_HEAVY = SKILLS / "project-profiling" / "references" / "run-heavy.sh"
with tempfile.TemporaryDirectory() as tmp:
    def sh(*cmd, cwd=None, env=None):
        return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env)
    repo = os.path.join(tmp, "repo")
    scratch = os.path.join(tmp, "scratch")
    os.makedirs(os.path.join(scratch, "t", "target-x", "debug"))
    Path(scratch, "t", "target-x", "debug", "f").write_text("x" * 4096)
    old = time.time() - 7200
    for d in (os.path.join(scratch, "t", "target-x", "debug", "f"), os.path.join(scratch, "t", "target-x", "debug"),
              os.path.join(scratch, "t", "target-x")):
        os.utime(d, (old, old))
    g = ("git", "-c", "user.name=t", "-c", "user.email=t@t", "-C", repo)
    sh("git", "init", "-q", "-b", "master", repo)
    Path(repo, "a.txt").write_text("a\n")
    Path(repo, ".gitignore").write_text("dist/\ndata/\n")
    sh(*g, "add", "-A")
    sh(*g, "commit", "-q", "-m", "init")
    wts = os.path.join(repo, ".claude", "worktrees")

    def age(path):
        gd = sh("git", "-C", path, "rev-parse", "--absolute-git-dir").stdout.strip()
        for n in ("HEAD", "index"):
            if os.path.exists(os.path.join(gd, n)):
                os.utime(os.path.join(gd, n), (old, old))

    for name in ("merged", "unmerged", "dirty", "untracked", "a'b"):
        sh(*g, "worktree", "add", "-q", "-b", "team/" + name, os.path.join(wts, name))
        Path(wts, name, "n-" + name.replace("'", "") + ".txt").write_text(name + "\n")
        sh(*g[:-1], os.path.join(wts, name), "add", "-A")
        sh(*g[:-1], os.path.join(wts, name), "commit", "-q", "-m", name)
    sh(*g, "worktree", "add", "-q", "--detach", os.path.join(wts, "scratch"), "master")
    sh(*g, "worktree", "add", "-q", "--detach", os.path.join(wts, "fresh"), "master")
    sh(*g, "worktree", "add", "-q", "--detach", os.path.join(scratch, "pm"), "master")
    sh(*g, "worktree", "add", "-q", "-b", "team/buildonly", os.path.join(wts, "buildonly"))
    sh(*g, "merge", "-q", "--no-edit", "team/merged")
    sh(*g, "merge", "-q", "--no-edit", "team/dirty")
    sh(*g, "merge", "-q", "--no-edit", "team/untracked")
    sh(*g, "merge", "-q", "--no-edit", "team/a'b")
    Path(wts, "dirty", "n-dirty.txt").write_text("changed\n")
    Path(wts, "untracked", "new-source.rs").write_text("fn main() {}\n")
    for name in ("merged", "unmerged", "dirty", "untracked", "a'b", "scratch", "pm", "buildonly"):
        age(os.path.join(scratch, name) if name == "pm" else os.path.join(wts, name))
    # fresh stays fresh (HEAD and index just written); buildonly holds a big dist/ and a big data/
    for d in ("dist", "data"):
        os.makedirs(os.path.join(wts, "buildonly", d))
        Path(wts, "buildonly", d, "blob").write_bytes(b"\0" * (101 * 1024 * 1024))
    out = sh("bash", str(RULE_CHECKS), "disk", repo, "0", scratch)
    text = out.stdout
    for need, label in ((f"merged worktree: {wts}/merged ", "a merged clean worktree"),
                        (f"detached worktree: {wts}/scratch ", "a detached worktree under .claude/worktrees"),
                        (f"detached worktree: {scratch}/pm ", "a detached worktree in the scratchpad"),
                        (f"scratchpad build output: {scratch}/t/target-x ", "a target-* dir in the scratchpad"),
                        (f"build output: {wts}/buildonly/dist ", "a dist dir over 100 MB"),
                        ("worktree remove ", "its removal command"),
                        ("a\\'b", "a safely quoted path")):
        if need not in text:
            problem(RULE_CHECKS, f"disk should list {label}: {text}{out.stderr}")
    for bad, label in ((f"{wts}/unmerged ", "an unmerged worktree"), (f"worktree: {wts}/dirty", "a dirty worktree"),
                       (f"worktree: {wts}/untracked", "a worktree with untracked files"),
                       (f"worktree: {wts}/fresh", "a fresh detached worktree"), ("--force", "a --force command"),
                       ("buildonly/data", "a data dir"), ("a'b'", "an unquoted path")):
        if bad in text:
            problem(RULE_CHECKS, f"disk must not list {label}: {text}")
    if out.returncode != 1:
        problem(RULE_CHECKS, f"disk should exit 1 when it lists something, got {out.returncode}")
    # a worktree locked by a live pid is never listed
    sh(*g, "worktree", "lock", "--reason", f"claude agent (pid {os.getpid()})", os.path.join(wts, "scratch"))
    live = sh("bash", str(RULE_CHECKS), "disk", repo, "0").stdout
    if f"detached worktree: {wts}/scratch" in live:
        problem(RULE_CHECKS, f"disk listed a worktree locked by a live pid: {live}")
    # nothing outside the repo's worktrees and the scratchpad
    if f"detached worktree: {scratch}" in live or "scratchpad build output" in live:
        problem(RULE_CHECKS, "disk listed the scratchpad without being given it")
    # df printing nothing: an "unknown free space" line, no shell error; run-heavy skips the floor
    fake = os.path.join(tmp, "fakebin")
    os.makedirs(fake)
    Path(fake, "df").write_text("#!/bin/sh\nexit 1\n")
    os.chmod(os.path.join(fake, "df"), 0o755)
    fenv = dict(os.environ, PATH=fake + os.pathsep + os.environ["PATH"], AI_DEV_TEAM_LOCK=os.path.join(tmp, "lock2"))
    unk = sh("bash", str(RULE_CHECKS), "disk", repo, "20", env=fenv)
    if "unknown free space" not in unk.stdout or "syntax error" in unk.stderr or "syntax error" in unk.stdout:
        problem(RULE_CHECKS, f"disk with an empty df should say unknown free space: {unk.stdout}{unk.stderr}")
    unk = sh("bash", str(RUN_HEAVY), "true", cwd=tmp, env=fenv)
    if unk.returncode != 0:
        problem(RUN_HEAVY, f"run-heavy with an empty df should skip the floor and run: {unk.returncode} {unk.stderr}")
    # run-heavy floor
    env = dict(os.environ, AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST="1", AI_DEV_TEAM_LOCK=os.path.join(tmp, "lock"))
    low = sh("bash", str(RUN_HEAVY), "true", cwd=tmp, env=env)
    if low.returncode != 75 or "rule-checks.sh disk" not in low.stderr or "1G free" not in low.stderr:
        problem(RUN_HEAVY, f"run-heavy should exit 75 naming the free space and rule-checks.sh disk below the floor: {low.returncode} {low.stderr}")
    env["AI_DEV_TEAM_DISK_FREE_GB_FOR_TEST"] = "50"
    ok = sh("bash", str(RUN_HEAVY), "true", cwd=tmp, env=env)
    if ok.returncode != 0:
        problem(RUN_HEAVY, f"run-heavy should run a command with enough free space: {ok.returncode} {ok.stderr}")

# 13: presence stays away until the user says otherwise (USER-9)
_skill_text = (SKILLS / "dev-team" / "SKILL.md").read_text()
if "USER-9" not in _skill_text or "typing again is not a return" not in _skill_text:
    problem(SKILLS / "dev-team" / "SKILL.md", "away presence must stay until the user ends it; the return must not trigger on any message (USER-9)")
if "the first message after the user types again" in _skill_text or "when the user types in the session" in _skill_text or "(user typed" in _skill_text:
    problem(SKILLS / "dev-team" / "SKILL.md", "the return hand-off must not trigger merely because the user typed again (USER-9)")

# 16: D110 — the state folder is `.vr-team/`: the guard lets the leader write there exactly as it did under the old
# name, denies project files, and gives the old name no special treatment (no write allowlist, no `sed -i` pass)
OLD_DIR = ".ai-" + "dev-team"
with tempfile.TemporaryDirectory() as tmp:
    root = os.path.join(tmp, "repo")
    os.makedirs(os.path.join(root, ".vr-team", "workspace"))
    os.makedirs(os.path.join(root, "src"))
    Path(root, ".vr-team", "workspace", "02_tasks.md").write_text("# board\n")
    lead_tx = os.path.join(tmp, "lead.jsonl")
    Path(lead_tx).write_text(json.dumps({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "Skill", "input": {"skill": "vr-team:dev-team"}}]}}) + "\n")
    lead = {"cwd": root, "transcript_path": lead_tx, "session_id": f"check-team-d110-{os.getpid()}"}
    big = "x\n" * 400
    for event, denied, label in [
        (dict(lead, tool_name="Write", tool_input={"file_path": os.path.join(root, ".vr-team", "workspace", "n.md"),
                                                   "content": big}), False, "leader Write under .vr-team/"),
        (dict(lead, tool_name="Write", tool_input={"file_path": ".vr-team/workspace/02_tasks.md", "content": big}),
         False, "leader Write under .vr-team/ by a relative path"),
        (dict(lead, tool_name="Write", tool_input={"file_path": os.path.join(root, "src", "a.rs"), "content": big}),
         True, "leader Write of a project file"),
        (dict(lead, tool_name="Write", tool_input={"file_path": os.path.join(root, OLD_DIR, "workspace", "n.md"),
                                                   "content": big}), True, "leader Write under the old state folder"),
        (dict(lead, tool_name="Bash", tool_input={"command": f"sed -i 's/a/b/' {root}/.vr-team/workspace/n.md"}),
         True, "leader sed -i under .vr-team/ (team files change only through Edit / Write)"),
        (dict(lead, tool_name="Bash", tool_input={"command": f"sed -i 's/a/b/' {root}/src/a.rs {root}/{OLD_DIR}/x"}),
         True, "leader sed -i naming the old state folder"),
    ]:
        expect_hook(event, denied, label)
    if guard.find_root(os.path.join(root, "src")) != root:
        problem(GUARD, "find_root should find the run root by .vr-team/workspace/02_tasks.md")
    legacy = os.path.join(tmp, "legacy")
    os.makedirs(os.path.join(legacy, OLD_DIR, "workspace"))
    Path(legacy, OLD_DIR, "workspace", "02_tasks.md").write_text("# board\n")
    if guard.find_root(legacy) is not None:
        problem(GUARD, "find_root must not take the old state folder as a run root")
for path in (GUARD, RULE_CHECKS, RUN_HEAVY, SKILLS / "dev-team" / "references" / "team-paths.md"):
    text = Path(path).read_text()
    if ".vr-team" not in text:
        problem(path, "should name the state folder .vr-team")
for path in sorted(p for p in ROOT.rglob("*") if p.is_file() and p.suffix in (".md", ".py", ".sh", ".mjs", ".json")):
    allowed = path in (RULE_CHECKS, SKILLS / "dev-team" / "SKILL.md", SKILLS / "dev-team" / "references" / "team-paths.md")
    if OLD_DIR in path.read_text(errors="replace") and not allowed:
        problem(path, f"names the old state folder {OLD_DIR}/ (D110: it is .vr-team/)")

# 17: rule-checks.sh migrate-state (D110) on temp repos: tracked files go with git mv, ignored and untracked files
# move with the folder, a repo without the old folder is left alone, and two folders are never merged
with tempfile.TemporaryDirectory() as tmp:
    genv = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid", GIT_COMMITTER_NAME="t",
                GIT_COMMITTER_EMAIL="t@example.invalid", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    run = lambda *a, cwd=None: subprocess.run(list(a), cwd=cwd, capture_output=True, text=True, env=genv)
    migrate = lambda repo: run("bash", str(RULE_CHECKS), "migrate-state", repo)
    repo = os.path.join(tmp, "tracked")
    os.makedirs(os.path.join(repo, OLD_DIR, "workspace"))
    run("git", "init", "-q", repo)
    Path(repo, OLD_DIR, "workspace", "02_tasks.md").write_text("# board\n")
    Path(repo, OLD_DIR, ".gitignore").write_text("/local.md\n")
    run("git", "add", "--", OLD_DIR, cwd=repo)
    run("git", "commit", "-qm", "init", cwd=repo)
    Path(repo, OLD_DIR, "local.md").write_text("---\nheavy_slots: 2\n---\n")
    Path(repo, OLD_DIR, "workspace", "new.md").write_text("untracked\n")
    out = migrate(repo)
    status = run("git", "status", "--porcelain", cwd=repo).stdout
    if (out.returncode != 0 or "moved" not in out.stdout or "git mv" not in out.stdout or len(out.stdout.splitlines()) != 1
            or os.path.exists(os.path.join(repo, OLD_DIR))
            or not Path(repo, ".vr-team", "local.md").is_file() or not Path(repo, ".vr-team", "workspace", "new.md").is_file()
            or f"R  {OLD_DIR}/workspace/02_tasks.md -> .vr-team/workspace/02_tasks.md" not in status):
        problem(RULE_CHECKS, f"migrate-state should git mv a tracked old folder with its ignored files: "
                             f"{out.returncode} {out.stdout}{out.stderr} {status}")
    again = migrate(repo)
    if again.returncode != 0 or again.stdout or again.stderr:
        problem(RULE_CHECKS, f"migrate-state without an old folder should print nothing: {again.stdout}{again.stderr}")
    plain = os.path.join(tmp, "untracked")
    os.makedirs(os.path.join(plain, OLD_DIR, "workspace"))
    run("git", "init", "-q", plain)
    Path(plain, OLD_DIR, "local.md").write_text("x\n")
    out = migrate(plain)
    if out.returncode != 0 or "(mv," not in out.stdout or not Path(plain, ".vr-team", "local.md").is_file():
        problem(RULE_CHECKS, f"migrate-state should mv an old folder with no tracked files: {out.stdout}{out.stderr}")
    nogit = os.path.join(tmp, "nogit")
    os.makedirs(os.path.join(nogit, OLD_DIR))
    out = migrate(nogit)
    if out.returncode != 0 or not os.path.isdir(os.path.join(nogit, ".vr-team")):
        problem(RULE_CHECKS, f"migrate-state should mv the old folder outside a git repo: {out.stdout}{out.stderr}")
    both = os.path.join(tmp, "both")
    for d in (OLD_DIR, ".vr-team"):
        os.makedirs(os.path.join(both, d))
        Path(both, d, "a.md").write_text(d)
    out = migrate(both)
    if (out.returncode != 1 or "ask the user" not in out.stderr or Path(both, ".vr-team", "a.md").read_text() != ".vr-team"
            or Path(both, OLD_DIR, "a.md").read_text() != OLD_DIR or os.listdir(os.path.join(both, ".vr-team")) != ["a.md"]):
        problem(RULE_CHECKS, f"migrate-state must stop and move nothing when both folders exist: {out.returncode} {out.stderr}")
    # review T9 minor 2: with both folders, the old folder's files are named (a stale path recreated them)
    if f"{OLD_DIR}/a.md" not in out.stderr or "grep" not in out.stderr:
        problem(RULE_CHECKS, f"migrate-state with both folders should name the old folder's files and the grep: {out.stderr}")
    # review T9 minor 1: a tracked file deleted on disk but not in git is named, nothing moves, exit 2
    gone = os.path.join(tmp, "gone")
    os.makedirs(os.path.join(gone, OLD_DIR, "workspace"))
    run("git", "init", "-q", gone)
    for name in ("02_tasks.md", "old-note.md"):
        Path(gone, OLD_DIR, "workspace", name).write_text("x\n")
    run("git", "add", "--", OLD_DIR, cwd=gone)
    run("git", "commit", "-qm", "init", cwd=gone)
    os.remove(os.path.join(gone, OLD_DIR, "workspace", "old-note.md"))
    out = migrate(gone)
    if (out.returncode != 2 or f"{OLD_DIR}/workspace/old-note.md" not in out.stderr or "git rm --cached" not in out.stderr
            or os.path.exists(os.path.join(gone, ".vr-team")) or not Path(gone, OLD_DIR, "workspace", "02_tasks.md").is_file()):
        problem(RULE_CHECKS, f"migrate-state should name a tracked file deleted on disk and move nothing: "
                             f"{out.returncode} {out.stdout}{out.stderr}")
    link = os.path.join(tmp, "link")
    os.makedirs(os.path.join(tmp, "elsewhere"))
    os.makedirs(link)
    os.symlink(os.path.join(tmp, "elsewhere"), os.path.join(link, OLD_DIR))
    out = migrate(link)
    if out.returncode != 1 or os.path.exists(os.path.join(link, ".vr-team")):
        problem(RULE_CHECKS, f"migrate-state must not move an old folder that is a link: {out.returncode} {out.stderr}")
    if migrate(os.path.join(tmp, "missing")).returncode != 64:
        problem(RULE_CHECKS, "migrate-state on a missing directory should exit 64")
    # review T9 minor 3: worktree-team-files (verdict gate 28) also catches old-name files on a branch made before
    # the rename, committed or left in the worktree
    main = os.path.join(tmp, "main")
    os.makedirs(os.path.join(main, ".vr-team"))
    run("git", "init", "-q", "-b", "master", main)
    Path(main, "README").write_text("x\n")
    run("git", "add", "README", cwd=main)
    run("git", "commit", "-qm", "init", cwd=main)
    wt = os.path.join(tmp, "wt-old")
    run("git", "worktree", "add", "-q", "-b", "task", wt, cwd=main)
    clean = run("bash", str(RULE_CHECKS), "worktree-team-files", wt, "master")
    if clean.returncode != 0:
        problem(RULE_CHECKS, f"worktree-team-files should pass a branch with no team file: {clean.stdout}{clean.stderr}")
    os.makedirs(os.path.join(wt, OLD_DIR, "workspace"))
    Path(wt, OLD_DIR, "workspace", "04_dev_T1.md").write_text("note\n")
    run("git", "add", "--", OLD_DIR, cwd=wt)
    run("git", "commit", "-qm", "note", cwd=wt)
    Path(wt, OLD_DIR, "workspace", "left.md").write_text("left\n")
    out = run("bash", str(RULE_CHECKS), "worktree-team-files", wt, "master")
    if (out.returncode != 1 or f"committed  {OLD_DIR}/workspace/04_dev_T1.md" not in out.stdout
            or f"{OLD_DIR}/workspace/left.md" not in out.stdout):
        problem(RULE_CHECKS, f"worktree-team-files should list old-name team files on the branch: {out.returncode} {out.stdout}{out.stderr}")

# 18: P2-10 native tools (AC-O10) — with AI_DEV_TEAM_NATIVE=1 the guard denies leader hand edits of the rendered
# board (`.vr-team/workspace/02_tasks*.md`, `board-*.json`) and agents' too, but a leader write of a board markdown
# with no `board-<feature>.json` yet (first board, failed first import); the run notes are not judged; without the env
# nothing changes. The SKILL names
# every vr-ide team tool and keeps the prose path.
NATIVE = {"AI_DEV_TEAM_NATIVE": "1"}
with tempfile.TemporaryDirectory() as tmp:
    root = os.path.join(tmp, "repo")
    ws = os.path.join(root, ".vr-team", "workspace")
    os.makedirs(ws)
    os.makedirs(os.path.join(root, "src"))
    Path(ws, "02_tasks.md").write_text("# board\n")
    Path(ws, "board-x.json").write_text("{}\n")
    Path(ws, "board-main.json").write_text("{}\n")
    Path(ws, "02_tasks-fix.md").write_text("# board that failed its first import\n")
    os.symlink(ws, os.path.join(tmp, "wslink"))  # a directory link to the workspace
    os.symlink(os.path.join(ws, "02_tasks-fix.md"), os.path.join(ws, "02_tasks-via.md"))
    os.symlink(os.path.join(tmp, "nowhere.md"), os.path.join(ws, "02_tasks-ln.md"))
    os.symlink(os.path.join(ws, "02_tasks.md"), os.path.join(ws, "alias.md"))
    feat = os.path.join(tmp, "feat")  # a native board with only a feature board (no 02_tasks.md for find_root)
    os.makedirs(os.path.join(feat, ".vr-team", "workspace"))
    Path(feat, ".vr-team", "workspace", "02_tasks-p2.md").write_text("# board\n")
    Path(feat, ".vr-team", "workspace", "board-p2.json").write_text("{}\n")
    lead_tx = os.path.join(tmp, "lead.jsonl")
    Path(lead_tx).write_text(json.dumps({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "name": "Skill", "input": {"skill": "vr-team:dev-team"}}]}}) + "\n")
    lead = {"cwd": root, "transcript_path": lead_tx, "session_id": f"check-team-p210-{os.getpid()}"}
    dev = {"cwd": root, "agent_id": "a1", "agent_type": "vr-team:developer"}
    edit = lambda path: {"tool_name": "Edit", "tool_input": {"file_path": path, "old_string": "board", "new_string": "b"}}
    write = lambda path: {"tool_name": "Write", "tool_input": {"file_path": path, "content": "{}"}}
    board_md, board_json = os.path.join(ws, "02_tasks.md"), os.path.join(ws, "board-x.json")
    for event, env, denied, label in [
        (dict(lead, **edit(board_md)), NATIVE, True, "native: leader Edit of the board markdown"),
        (dict(lead, **edit(board_md)), None, False, "no env: leader Edit of the board markdown"),
        (dict(lead, **edit(board_md)), {"AI_DEV_TEAM_NATIVE": "0"}, False, "env 0: leader Edit of the board markdown"),
        (dict(lead, **write(board_json)), NATIVE, True, "native: leader Write of board-x.json"),
        (dict(lead, **write(board_json)), None, False, "no env: leader Write of board-x.json"),
        (dict(lead, **edit(".vr-team/workspace/02_tasks.md")), NATIVE, True, "native: relative board path"),
        (dict(lead, **edit(os.path.join(ws, "alias.md"))), NATIVE, True, "native: a link to the board"),
        (dict(dev, **edit(board_md)), NATIVE, True, "native: agent Edit of the board markdown (in-process agents share the env)"),
        (dict(dev, **write(os.path.join(ws, "02_tasks-new2.md"))), NATIVE, True,
         "native: agent Write that creates a board (the create allowance is the leader's)"),
        (dict(lead, **edit(os.path.join(ws, "02_tasks-fix.md"))), NATIVE, False,
         "native: leader Edit of a board whose first import failed (no json yet)"),
        (dict(lead, **write(os.path.join(ws, "02_tasks-fix.md"))), NATIVE, False,
         "native: leader Write over a board with no json yet"),
        (dict(dev, **edit(os.path.join(ws, "02_tasks-fix.md"))), NATIVE, True, "native: agent Edit of a board with no json yet"),
        (dict(lead, **edit(os.path.join(ws, "02_tasks-via.md"))), NATIVE, True, "native: leader Edit through a link named as a board"),
        (dict(lead, **edit(os.path.join(tmp, "wslink", "02_tasks-fix.md"))), NATIVE, True,
         "native: leader Edit of a json-less board through a directory link"),
        (dict(lead, **edit(os.path.join(ws, "02_Tasks.md"))), NATIVE, True, "native: case-folded board name (02_Tasks.md)"),
        (dict(lead, **write(os.path.join(ws, "BOARD-main.json"))), NATIVE, True, "native: case-folded board json name"),
        (dict(lead, **write(os.path.join(ws, "02_TASKS-X.md"))), NATIVE, True,
         "native: case-folded create whose board-x.json exists"),
        (dict(lead, **write(board_md)), NATIVE, True, "native: leader Write over an existing board markdown"),
        (dict(lead, **write(os.path.join(ws, "02_tasks-new.md"))), NATIVE, False,
         "native: Write that creates a new board (no markdown, no json yet)"),
        (dict(lead, **edit(os.path.join(ws, "02_tasks.md"))), NATIVE, True, "native: leader Edit of an owned board (board-main.json)"),
        (dict(lead, **write(os.path.join(ws, "02_tasks-x.md"))), NATIVE, True,
         "native: Write of a missing markdown whose board-x.json exists (vr-ide re-renders it)"),
        (dict(lead, **write(os.path.join(ws, "02_tasks-ln.md"))), NATIVE, True, "native: Write through a dangling link"),
        (dict(lead, **write(os.path.join(ws, "notes-main.md"))), NATIVE, False, "native: Write of the run notes"),
        (dict(lead, **edit(os.path.join(ws, "notes-main.md"))), NATIVE, False, "native: Edit of the run notes"),
        (dict(lead, **write(os.path.join(ws, "02_tasks\0.md"))), NATIVE, True, "native: a NUL in the path denies"),
        (dict(lead, cwd=feat, **edit(os.path.join(feat, ".vr-team", "workspace", "02_tasks-p2.md"))), NATIVE, True,
         "native: feature board in a repo without 02_tasks.md"),
        (dict(lead, **edit(os.path.join(ws, "04_dev_T1.md"))), NATIVE, False, "native: other team notes stay writable"),
        (dict(lead, **write(os.path.join(root, "src", "a.rs"))), None, True, "no env: leader project Write still denied"),
        (dict(lead, tool_name="Bash", tool_input={"command": f"cp /tmp/x {board_md}"}), NATIVE, True,
         "native: leader cp onto the board"),
        (dict(lead, tool_name="Bash", tool_input={"command": "cat x > $TEAM_WS/board-x.json"}), NATIVE, True,
         "native: leader redirect onto $TEAM_WS/board-x.json"),
        (dict(lead, tool_name="Bash", tool_input={"command": "cat x > $TEAM_STATE/workspace/02_tasks.md"}), NATIVE,
         True, "native: leader redirect onto $TEAM_STATE/workspace/02_tasks.md"),
        (dict(lead, tool_name="Bash", tool_input={"command": f"cd {ws} && echo x > 02_tasks.md"}), NATIVE, True,
         "native: leader cd then redirect onto the board"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"cp /tmp/x {board_md}"}), NATIVE, True,
         "native: agent cp onto the board"),
        (dict(dev, tool_name="Bash", tool_input={"command": f'cd "{ws}" && echo x > 02_tasks.md'}), NATIVE, True,
         "native: agent quoted cd then redirect onto the board"),
        (dict(dev, tool_name="Bash", tool_input={"command": "cd '$TEAM_WS'; echo x > board-x.json"}), NATIVE, True,
         "native: agent single-quoted cd $TEAM_WS then redirect"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"cp /tmp/x {board_md}"}), None, False,
         "no env: agent cp onto the board"),
    ]:
        expect_hook(event, denied, label, env)
        if denied and env and "native mode" not in hook_run(event, env):
            problem(GUARD, f"{label}: the denial should be the native-board reason")
    # P2-10b: a headless worker's main thread has no agent_id; AI_DEV_TEAM_WORKER=1 (worker settings env) marks it
    WORKER = {"AI_DEV_TEAM_WORKER": "1"}
    bash = lambda cmd, **kw: dict(lead, tool_name="Bash", tool_input={"command": cmd}, **kw)
    for event, env, denied, label in [
        (dict(lead, **edit(board_md)), WORKER, True, "worker env: Edit of the board markdown (no native env)"),
        (dict(lead, **write(os.path.join(ws, "02_tasks-new3.md"))), dict(NATIVE, **WORKER), True,
         "worker env: Write that creates a board (the create allowance is the leader's)"),
        (dict(lead, **edit(os.path.join(ws, "02_tasks-fix.md"))), dict(NATIVE, **WORKER), True,
         "worker env: Edit of a json-less board"),
        (bash(f"cp /tmp/x {board_md}"), WORKER, True, "worker env: cp onto the board"),
        (dict(lead, **write(os.path.join(ws, "notes-main.md"))), WORKER, False, "worker env: the notes file is not a board"),
        (dict(lead, hook_event_name="Stop"), WORKER, False, "worker env: no Stop check"),
        (dict(lead, **edit(board_md)), {"AI_DEV_TEAM_WORKER": "0"}, False, "worker env 0: nothing changes"),
        # R2-1: rm / mv of a board file as the source, native mode (any session)
        (bash(f"rm {os.path.join(ws, 'board-main.json')}"), NATIVE, True, "native: rm of board-main.json"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"mv {os.path.join(ws, 'board-main.json')} /tmp/z"}), NATIVE, True,
         "native: agent mv of the board json out"),
        (bash("rm -f $TEAM_WS/board-x.json"), NATIVE, True, "native: rm -f $TEAM_WS/board-x.json"),
        (bash(f"cd {ws} && rm -- 02_tasks.md"), NATIVE, True, "native: cd then rm of the board markdown"),
        (bash(f"unlink {os.path.join(ws, '02_tasks-fix.md')}"), NATIVE, True, "native: unlink of a board markdown"),
        (bash(f"rm {ws}/*.json"), NATIVE, True, "native: rm of a glob in the workspace"),
        (bash(f"rm -rf {os.path.join(root, '.vr-team')}"), NATIVE, True, "native: rm -rf of .vr-team"),
        (bash(f"bash -c 'rm {os.path.join(ws, 'board-x.json')}'"), NATIVE, True, "native: rm inside bash -c"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"rm {os.path.join(ws, 'board-main.json')}"}), None, False,
         "no env: agent rm of the board json"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"rm {os.path.join(ws, 'notes-main.md')}"}), NATIVE, False,
         "native: rm of a notes file is not judged"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"cp {os.path.join(ws, 'board-main.json')} /tmp/z"}), NATIVE, False,
         "native: copying a board file out is a read"),
    ]:
        expect_hook(event, denied, label, env)
    # P2-10b quick pass: settings files for every session, worker role, git clean / find -delete
    claude_dir = os.path.join(root, ".claude")
    for event, env, denied, label in [
        (dict(lead, **write(os.path.join(claude_dir, "settings.local.json"))), NATIVE, True, "native: leader Write of settings.local.json"),
        (dict(dev, **write(os.path.join(claude_dir, "settings.local.json"))), NATIVE, True, "native: agent Write of settings.local.json"),
        (dict(dev, **write(os.path.join(claude_dir, "settings.json"))), None, True, "run, no env: agent Write of settings.json"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"echo x > {claude_dir}/settings.local.json"}), None, True,
         "run: agent redirect onto settings.local.json"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"cp /tmp/x {claude_dir}/settings.json"}), NATIVE, True,
         "native: agent cp onto settings.json"),
        (dict(lead, cwd=feat, **write(os.path.join(feat, ".claude", "settings.json"))), WORKER, True,
         "worker env: settings Write in a repo with no run"),
        (dict(dev, **write(os.path.join(claude_dir, "notes.json"))), NATIVE, False, "native: other .claude files are not judged here"),
        (bash("git clean -fdX", cwd=ws), NATIVE, True, "native: git clean in the workspace"),
        (bash(f"git clean -fdX {root}/.vr-team"), NATIVE, True, "native: git clean of .vr-team"),
        (bash(f"find {ws} -name 'board-*' -delete"), NATIVE, True, "native: find -delete in the workspace"),
        (dict(dev, tool_name="Bash", tool_input={"command": f"find {root}/src -name x -delete"}), NATIVE, True, "native: find -delete anywhere"),
        (dict(dev, tool_name="Bash", tool_input={"command": 'find . -name "board-*" -delete'}), NATIVE, True, "native: find -delete from the repo root"),
        (dict(dev, tool_name="Bash", tool_input={"command": "find . -name x -exec rm {} +"}), NATIVE, True, "native: find -exec rm"),
        (dict(dev, tool_name="Bash", tool_input={"command": "find . -name x -ok cat {} ;"}), NATIVE, True, "native: find -ok"),
        (dict(dev, tool_name="Bash", tool_input={"command": "find . -name x -exec grep y {} +"}), NATIVE, False, "native: find -exec grep"),
        (dict(dev, tool_name="Bash", tool_input={"command": "find src -name '*.rs'"}), NATIVE, False, "native: plain find"),
        (bash(f"mv {ws} /tmp/archive"), NATIVE, True, "native: mv of the workspace (the SKILL asks the user)"),
    ]:
        expect_hook(event, denied, label, env)
    skill_text_early = (SKILLS / "dev-team" / "SKILL.md").read_text(encoding="utf-8")
    for cmd, denied, label in [
        ("cp x .claude/", True, "cp into .claude/"),
        ("cp x $HOME/.claude/settings.json", True, "cp onto $HOME/.claude/settings.json"),
        ("cp x ${HOME}/.claude", True, "cp onto ${HOME}/.claude"),
        ("cp x ~/.claude/settings.json", True, "cp onto ~/.claude"),
        ("cd .claude && echo x > settings.local.json", True, "cd .claude then redirect"),
        ("mv dir .claude", True, "mv a dir onto .claude"),
        ("rm -rf .claude", True, "rm -rf .claude"),
        ("cat .claude/settings.json", True, "read .claude/settings.json"),
        ("echo x > settings.local.json", True, "a settings file name"),
        (f"cp x {os.path.join(root, '.claude')}/", True, "absolute .claude destination"),
        ("echo $CLAUDE_CONFIG_DIR", True, "the config dir variable"),
        ("git worktree add .claude/worktrees/w1 -b w1", False, "git worktree add .claude/worktrees/<id>"),
        ("cd .claude/worktrees/w1 && ls", False, "cd into .claude/worktrees/<id>"),
        ("cp x .claude/worktrees/w1/a.txt", False, "cp into a worktree"),
        ("cp x .claude/worktrees/w1/../../settings.json", True, "worktree path that climbs back"),
        ("cat .claude/worktrees/w1/settings.json", False, "a project settings.json inside a worktree"),
        ("ls src", False, "ordinary command"),
    ]:
        expect_hook(dict(dev, tool_name="Bash", tool_input={"command": cmd}), denied, "run: agent " + label, None)
        expect_hook(dict(dev, tool_name="Bash", tool_input={"command": cmd}), denied, "native: agent " + label, NATIVE)
    expect_hook(dict(dev, cwd=claude_dir, tool_name="Bash", tool_input={"command": "cp x ."}), True,
                "run: agent cp into the current dir when it is .claude", None)
    expect_hook(dict(dev, cwd=os.path.join(claude_dir, "worktrees", "w1"), tool_name="Bash", tool_input={"command": "ls"}),
                False, "run: agent in a worktree directory", None)
    cfg = os.path.join(tmp, "cfg")
    cfgenv = {"CLAUDE_CONFIG_DIR": cfg}
    plug = f"{cfg}/plugins/cache/m/ai-dev-team/1/skills/project-profiling/references"
    for cmd, denied, label in [
        (f"{plug}/run-heavy.sh cargo test", False, "plugin cache run-heavy.sh by absolute path"),
        (f"{plug}/rule-checks.sh task-diff T1 --name-only", False, "plugin cache rule-checks.sh by absolute path"),
        (f"{plug}/monitor-scan.py {root}", False, "plugin cache monitor-scan.py by absolute path"),
        ("$TEAM_BIN/run-heavy.sh cargo test", False, "$TEAM_BIN/run-heavy.sh"),
        ("$TEAM_BIN/rule-checks.sh notes-table n T1", False, "$TEAM_BIN/rule-checks.sh"),
        ("$TEAM_BIN/monitor-scan.py x", False, "$TEAM_BIN/monitor-scan.py"),
        ("~/.claude/plugins/cache/m/x/run-heavy.sh a", False, "~/.claude plugin cache script"),
        (f"cat {cfg}/settings.json", True, "config dir settings.json"),
        (f"cat {cfg}/hooks/h.py", True, "config dir hooks/"),
        (f"cd {cfg}", True, "cd into the config dir"),
        (f"rm -rf {cfg}", True, "rm the config dir"),
        (f"cp x {cfg}/", True, "cp into the config dir"),
        ("cp x ~/.claude/hooks/h.py", True, "~/.claude/hooks"),
        ("cat .cl*/x", True, "glob built name .cl*"),
        ("cat ~/.c*/settings.json", True, "glob ~/.c*"),
        ("cat .claud?/x", True, "glob ?"),
        ("cd $X", True, "cd with a variable"),
        ("cd $(pwd)/..", True, "cd with a substitution"),
        ("cp x $D", True, "cp to a variable destination"),
        ("echo x > $F", True, "redirect to a variable"),
        ("cat .cl\"\"aude/x", True, "quote-split .claude"),
        ("echo $(echo .claude)", True, "substitution naming .claude"),
        ("echo `echo sett`ings.json", True, "backtick building settings"),
        ("cd $TEAM_WS && ls", False, "cd $TEAM_WS"),
    ]:
        expect_hook(dict(dev, tool_name="Bash", tool_input={"command": cmd}), denied, "run: agent " + label, cfgenv)
    for cmd, label in [
        ("TEAM_BIN=.\\claude; cp x $TEAM_BIN/settings.loc\\al.json", "TEAM_BIN assigned to .\\claude"),
        ("export TEAM_BIN=$(printf .cla%sde ude); cp x $TEAM_BIN/s.json", "export TEAM_BIN from a substitution"),
        ("TEAM_BIN=$(printf x) cp x y", "TEAM_BIN from a substitution, one command"),
        ("env TEAM_WS=$HOME/.c cp x y", "env TEAM_WS="),
        ("declare -x TEAM_STATE=$X; cp x $TEAM_STATE/a", "declare TEAM_STATE"),
        ("typeset TEAM_BIN=a$Y", "typeset"),
        ("readonly TEAM_BIN=`pwd`", "readonly"),
        ("read TEAM_BIN", "read TEAM_BIN"),
        ("unset TEAM_BIN", "unset TEAM_BIN"),
        ("export CLAUDE_CONFIG_DIR=/tmp/x", "export CLAUDE_CONFIG_DIR"),
        (f"export TEAM_BIN={cfg}; cp x $TEAM_BIN", "TEAM_BIN literal pointing at the config dir"),
        ("cp x .cl\\audeX/../.claude/settings.json", "backslash escape in a name"),
        ("cp x $TEAM_BIN/settings.json", "settings name behind $TEAM_BIN"),
    ]:
        expect_hook(dict(dev, tool_name="Bash", tool_input={"command": cmd}), True, "run: agent " + label, cfgenv)
    expect_hook(dict(dev, tool_name="Bash", tool_input={"command": f"export TEAM_BIN={plug} TEAM_WS={ws}; $TEAM_BIN/run-heavy.sh x"}),
                False, "run: agent plain literal brief export", cfgenv)
    os.makedirs(os.path.join(cfg, "hooks"), exist_ok=True)
    os.makedirs(os.path.join(cfg, "plugins"), exist_ok=True)
    os.symlink(os.path.join(cfg, "hooks"), os.path.join(tmp, "hooklink"))
    for cmd, label in [
        ("printf -v TEAM_BIN '%s' x", "printf -v TEAM_BIN"),
        ("printf -vTEAM_BIN '%s' x", "printf -vTEAM_BIN"),
        ("printf -vCLAUDE_CONFIG_DIR '%s' x", "printf -vCLAUDE_CONFIG_DIR"),
        ("xTEAM_BIN=a; cp x $xTEAM_BIN", "xTEAM_BIN= assignment"),
        ("mapfile -t TEAM_WS < f", "mapfile TEAM_WS"),
        ("readarray TEAM_STATE < f", "readarray"),
        ("getopts a TEAM_BIN", "getopts"),
        ("let TEAM_X=1", "let"),
        ("declare -n r=TEAM_BIN; r=x", "declare -n"),
        ("eval 'TEAM_BIN=x'", "eval"),
        ("TEAM_BIN=/x cp a b", "bare assignment"),
        ("export TEAM_BIN", "export without a value"),
        (f"export TEAM_BIN={cfg}/hooks", "export TEAM_BIN pointing at hooks"),
        (f"export TEAM_BIN={tmp}/hooklink", "export TEAM_BIN through a link to hooks"),
        (f"cp x {cfg}/plugins/../hooks/h.py", "Bash path with .. into config hooks"),
        (f"cp x {tmp}/hooklink/h.py", "Bash path through a link into config hooks"),
        ("cp x ~/.claude/hooks/../hooks/h.py", "~/.claude/hooks with .."),
        ("echo ${TEAM_BIN:=x}", "${TEAM_BIN:=x}"),
    ]:
        expect_hook(dict(dev, tool_name="Bash", tool_input={"command": cmd}), True, "run: agent " + label, cfgenv)
    for cmd in ("echo $TEAM_BIN", "ls ${TEAM_WS}/x", f"export TEAM_BIN={plug} TEAM_STATE={root}/.vr-team; echo $TEAM_STATE"):
        expect_hook(dict(dev, tool_name="Bash", tool_input={"command": cmd}), False, f"run: agent allowed {cmd[:30]!r}", cfgenv)
    for path, label in [
        (os.path.join(root, ".claude", "hooks", "h.py"), "repo .claude/hooks"),
        (os.path.join(cfg, "hooks", "h.py"), "config dir hooks"),
        (os.path.join(cfg, "plugins", "..", "hooks", "h.py"), "config hooks through .."),
        (os.path.join(tmp, "hooklink", "h.py"), "config hooks through a link"),
        (os.path.expanduser("~/.claude/hooks/h.py"), "~/.claude/hooks"),
    ]:
        for who in (dev, lead):
            expect_hook(dict(who, **write(path)), True, f"run: Write of {label}", cfgenv)
    expect_hook(dict(dev, tool_name="Bash", tool_input={"command": "ls | xargs rm"}), True, "native: xargs rm", NATIVE)
    expect_hook(dict(dev, tool_name="Bash", tool_input={"command": "ls | xargs grep x"}), False, "native: xargs grep", NATIVE)
    qc_ev = dict(lead, **write(os.path.join(root, "src", "a.rs")))
    # a headless qc without agent_type: AI_DEV_TEAM_WORKER=qc yields agent_type vr-team:qc (no leader rule applies)
    if hook_run(dict(qc_ev), {"AI_DEV_TEAM_WORKER": "qc"}) != hook_run(dict(qc_ev, agent_id="x", agent_type="vr-team:qc"), None):
        problem(GUARD, "AI_DEV_TEAM_WORKER=<role> should judge a headless worker like the agent of that role")
    if "native mode: the guard denies `mv` of the workspace" not in skill_text_early:
        problem(GUARD, "SKILL should say that the native archive step goes through the user")
    # R2-1: find_root also recognises a feature board `02_tasks-<feature>.md`
    if guard.find_root(feat) != feat:
        problem(GUARD, "find_root should recognise a repo with only 02_tasks-<feature>.md")
    # R2-2: a link above the repo root does not hide the first-board allowance; one below it still does
    viahome = os.path.join(tmp, "viahome")
    os.symlink(tmp, viahome)
    new_board = os.path.join(viahome, "repo", ".vr-team", "workspace", "02_tasks-new4.md")
    expect_hook(dict(lead, cwd=os.path.join(viahome, "repo"), **write(new_board)), False,
                "native: first-board Write through a linked ancestor above the repo", NATIVE)
    expect_hook(dict(lead, **write(os.path.join(tmp, "wslink", "02_tasks-new5.md"))), True,
                "native: first-board Write through a linked workspace folder", NATIVE)
SKILL_MD = SKILLS / "dev-team" / "SKILL.md"
skill_text = SKILL_MD.read_text(encoding="utf-8")
NATIVE_TOOLS = ["board_list", "board_add_task", "board_update_task", "board_set_status", "next_ready", "run_heavy",
                "heavy_status", "ask_user", "ask_leader", "start_task", "commit_task", "report_verdict", "merge_task",
                "spawn_agent", "agent_status", "agent_send", "wait_agents", "report_done"]
TOOLS_RS = TEAM.parent.parent / "crates" / "vr-ide" / "src" / "orch" / "tools.rs"
if TOOLS_RS.is_file():  # the source tree is there (not a copied tree): the list follows the registered tools
    names = re.findall(r'Kind::\w+ => "([a-z_]+)",', TOOLS_RS.read_text(encoding="utf-8"))
    if not names:
        problem(SKILL_MD, f"no `Kind::… => \"name\",` line found in {TOOLS_RS} (reformatted?): update section 18")
    elif sorted(set(names)) != sorted(NATIVE_TOOLS):
        problem(SKILL_MD, f"check-team's tool list differs from tools.rs: {sorted(set(names) ^ set(NATIVE_TOOLS))}")
for name in NATIVE_TOOLS:
    if f"`{name}`" not in skill_text:
        problem(SKILL_MD, f"native tools: `{name}` is not named")
for needle in ["mcp__vr-ide-team__", "AI_DEV_TEAM_NATIVE=1", "## Native tools (vr-ide)", "never edits the board markdown",
               "only way a row becomes `done`", "calls `agent_status` and `next_ready`",
               "the leader stops at once and tells the user", "**The first board**", "BoardStore::open",
               "$TEAM_WS/notes-<feature>.md", "only the leader", "`ask-<n>`",
               # the prose path stays (AC-O10)
               "prose path of this skill", "AC-O10", "ScheduleWakeup", "AskUserQuestion", "$TEAM_BIN/run-heavy.sh"]:
    if needle not in skill_text:
        problem(SKILL_MD, f"native tools / prose path text missing: {needle!r}")
for rel in ("skills/dev-team/references/rule-packs.md", "skills/dev-team/references/team-paths.md"):
    if "AI_DEV_TEAM_NATIVE=1" not in (ROOT / rel).read_text(encoding="utf-8"):
        problem(ROOT / rel, "should state the native-mode board rule (AI_DEV_TEAM_NATIVE=1)")

if problems:
    print("\n".join(problems))
    print(f"\n{len(problems)} problem(s)")
    sys.exit(1)
print(f"ok: {len(docs)} files, {len(packs)} rule packs ({', '.join(f'{k}:{v}' for k, v in packs.items())})")
