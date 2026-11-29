#!/usr/bin/env python3
"""Consistency check for the ai-dev-team plugin repo.

Verifies that cross-references between agents, skills and reference files still resolve:
  1. `references/<file>` and `<file>.md` mentions point to existing files
  2. `<file>.md` §N mentions point to an existing "## N." heading
  3. `ai-dev-team:<name>` mentions name an existing skill or agent
  4. every rule pack in rule-packs.md has existing must-read files and numbered checks
  5. rule IDs (COMPACT-3, ...) used anywhere exist in their pack
  6. the plugin version has a change log row; frontmatter names match file names
  7. the leader guard's shared-tree check allows words inside searched, listed or stored text and denies run text;
     its denial quotes the matched fragment and names the one rule behind it
  8. the leader guard denies a new board or decision note line whose time is ahead of the clock, and allows `date`
  9. the leader guard counts only a real dev-team skill load (not the skill listing or a quote), and a user hotfix
     prompt sets / ends the session's hotfix marker, which lets leader project edits through
  11. rule-checks.sh notes-table accepts one rule ID per row (PACK-n or PACK-<letter>n such as AC-R11) and
     rejects a pack name, a bare prefix, a duplicate or a missing expected ID

Usage: python3 scripts/check-plugin.py   (exit 0 clean, 1 problems)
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

ROOT = Path(__file__).resolve().parent.parent
SKILLS = ROOT / "skills"
REGISTRY = SKILLS / "dev-team" / "references" / "rule-packs.md"
problems = []


def problem(path, message):
    problems.append(f"{path.relative_to(ROOT)}: {message}")


docs = sorted(list((ROOT / "agents").glob("*.md")) + list(SKILLS.rglob("*.md")))
all_docs = docs + [ROOT / "README.md", ROOT / "CLAUDE.md"]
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

# 3: namespaced skill / agent names
for path in all_docs:
    for name in set(re.findall(r"ai-dev-team:([a-z][a-z0-9-]+)", path.read_text())):
        if name not in skill_names and name not in agent_names:
            problem(path, f"ai-dev-team:{name} is neither a skill nor an agent")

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

# 6: version and frontmatter
version = json.loads((ROOT / ".claude-plugin" / "plugin.json").read_text())["version"]
if f"| {version}:" not in (ROOT / "CLAUDE.md").read_text():
    problem(ROOT / "CLAUDE.md", f"no change log row for version {version}")
for path in list((ROOT / "agents").glob("*.md")) + list(SKILLS.glob("*/SKILL.md")):
    match = re.search(r"^name: (.+)$", path.read_text(), flags=re.M)
    expected = path.stem if path.parent.name == "agents" else path.parent.name
    if not match or match.group(1).strip() != expected:
        problem(path, f"frontmatter name should be '{expected}'")

# 7: leader guard — words inside searched or stored text are data, run text still counts
sys.dont_write_bytecode = True  # hooks/__pycache__ is tracked; loading the guard must not rewrite it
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

# 8: leader guard — a new board note line may not start with a time ahead of the clock
NOW = time.mktime(  # local clock 19:06
(2026, 1, 1, 19, 6, 0, 0, 0, -1))
NOTE_CASES = [
    ("cat >> /x/.ai-dev-team/workspace/02_tasks.md <<'EOF'\n- 19:16 T1 DONE\nEOF", True),
    ("cat >> /x/.ai-dev-team/workspace/02_tasks.md <<EOF\n- $(date +%H:%M) T1 DONE\nEOF", False),
    ("cat >> /x/.ai-dev-team/workspace/02_tasks.md <<'EOF'\n- 19:07 T1 DONE\n- 18:40 user said go\nEOF", False),
    ("perl -pi -e 's/^- 19:05 T1/- 19:30 T1/' /x/.ai-dev-team/workspace/02_tasks.md", True),
    ("printf -- '- 19:20 D1 kept\\n' >> /x/.ai-dev-team/workspace/decisions.md", True),
    ("echo '- 18:58 late' >> /x/.ai-dev-team/workspace/02_tasks.md", False),
    ("grep -n '^- 19:30' /x/.ai-dev-team/workspace/02_tasks.md", False),
]
for command, expected in NOTE_CASES:
    if bool(guard.future_note_time({"tool_name": "Bash", "tool_input": {"command": command}}, NOW)) != expected:
        problem(ROOT / "hooks" / "leader-guard.py", f"note-time guard should {'deny' if expected else 'allow'}: {command!r}")

# 9: leader guard — leader detection and the user's hotfix
GUARD = ROOT / "hooks" / "leader-guard.py"
LISTING = {"type": "attachment", "attachment": {"content": "- ai-dev-team:dev-team: Orchestrates the AI software team"}}
LOAD_CASES = [
    ([LISTING], False),
    ([{"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content":
        "USER: <command-message>ai-dev-team:dev-team</command-message>\n<command-name>/ai-dev-team:dev-team</command-name>"}]}}],
     False),
    ([{"type": "assistant", "message": {"content": [{"type": "text", "text":
        "a typed `<command-name>/ai-dev-team:dev-team</command-name>` counts"}]}}], False),
    ([{"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Agent", "input":
        {"prompt": "\"skill\":\"ai-dev-team:dev-team\""}}]}}], False),
    ([LISTING, {"type": "user", "message": {"role": "user", "content":
        "<command-message>ai-dev-team:dev-team</command-message>\n<command-name>/ai-dev-team:dev-team</command-name>\n"
        "<command-args>go</command-args>"}}], True),
    ([{"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Skill", "input":
        {"skill": "ai-dev-team:dev-team"}}]}}], True),
]
with tempfile.TemporaryDirectory() as tmp:
    for n, (entries, expected) in enumerate(LOAD_CASES):
        path = Path(tmp) / f"t{n}.jsonl"
        path.write_text("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in entries))
        if guard.transcript_loads_skill(str(path)) != expected:
            problem(GUARD, f"leader detection should be {expected} for case {n}")
session = f"check-plugin-{os.getpid()}"
hook = {"session_id": session}
marker = guard.hotfix_marker(hook)
for prompt, state, active in [
    ("why does the command fail?", None, False),
    ("please hotfix this, small change", "on", True),
    ("also fix the second case", None, True),
    ("hotfix off", "off", False),
    ("hotfix: the button label", "on", True),
    ("/ai-dev-team:dev-team continue", "off", False),
    ("make it a task, not a hotfix", None, False),
]:
    got = guard.prompt_check(dict(hook, prompt=prompt))
    if got != state or guard.hotfix_active(hook) != active:
        problem(GUARD, f"hotfix prompt {prompt!r}: state {got}, active {guard.hotfix_active(hook)}")
if os.path.exists(marker):
    os.remove(marker)
if not guard.marker_touched({"tool_input": {"command": f"touch /tmp/{guard.HOTFIX_PREFIX}x"}}):
    problem(GUARD, "a tool call that writes the hotfix marker should be denied")

# 10: leader guard — a monitor scan overdue while agents run blocks the end of a leader turn
def _spawn(kind, minutes_ago, now):
    stamp = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(now - minutes_ago * 60))
    return {"type": "assistant", "timestamp": stamp, "message": {"content": [
        {"type": "tool_use", "name": "Agent", "input": {"subagent_type": kind, "model": "sonnet"}}]}}
NOW10 = time.time()
SCAN_CASES = [
    ([_spawn("ai-dev-team:developer", 90, NOW10)], [], True),
    ([_spawn("ai-dev-team:developer", 20, NOW10)], [], False),
    ([_spawn("ai-dev-team:developer", 90, NOW10), _spawn("ai-dev-team:monitor", 10, NOW10)], [], False),
    ([_spawn("ai-dev-team:developer", 90, NOW10), _spawn("ai-dev-team:monitor", 60, NOW10)], [], True),
    ([_spawn("ai-dev-team:developer", 90, NOW10)], [{"agentType": "ai-dev-team:monitor"}], False),
    ([_spawn("general-purpose", 90, NOW10)], [], False),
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

if problems:
    print("\n".join(problems))
    print(f"\n{len(problems)} problem(s)")
    sys.exit(1)
print(f"ok: {len(docs)} files, {len(packs)} rule packs ({', '.join(f'{k}:{v}' for k, v in packs.items())})")
