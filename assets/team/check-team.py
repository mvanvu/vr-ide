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
     on a line is checked (also next to a scratch-only find / loop), however it is started (env, command, a path)
  14. the leader guard denies a monitor agent's merge, push, rebase, cherry-pick, pull, hard reset, update-ref,
     forced branch move or ref-writing fetch outside its own `<state>/wt-*` worktree on a team-rules branch
     (SEC-T18, MON-5); a directory set through GIT_DIR / GIT_WORK_TREE / GIT_COMMON_DIR, pushd or a cd that does
     not last counts as unknown; symbolic-ref, worktree add|move, config aliases and an escaped or variable git
     word are always denied; also through the real hook entry point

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
    ("sed -i 's/a/b/' /r/.ai-dev-team/workspace/qa-artifacts/T1/a.md /r/.ai-dev-team/workspace/qa-artifacts/T1/b.md", False),
    ("find /r/.ai-dev-team/workspace/qa-artifacts/T1 -name '*.md' -exec sed -i 's/a/b/' {} +", False),
    ("for f in /tmp/x/a.md /tmp/x/b.md; do sed -i 's/a/b/' \"$f\"; done", False),
    ("perl -pi -e 's/a/b/' src/a.rs src/b.rs", False),
    # the scratch allowance cannot be steered onto project files
    ("sed -i 's/a/b/' /tmp/../r/src/a.rs /tmp/../r/src/b.rs", True),
    ("sed -i 's/a/b/' src/qa-artifacts/../a.rs src/qa-artifacts/../b.rs", True),
    ("sed -i 's/a/b/' /r/.ai-dev-team/workspace/qa-artifacts/../../../src/a.rs /tmp/x/b.md", True),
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

# 14: leader guard SEC-T18 / MON-5 — a monitor never changes the main branch or shared refs; history work only in its
# own <state>/wt-* worktree
with tempfile.TemporaryDirectory() as tmp:
    saved = os.environ.get("XDG_STATE_HOME")
    os.environ["XDG_STATE_HOME"] = os.path.join(tmp, "state")
    monitor_dir = os.path.join(tmp, "state", "ai-dev-team", "monitor")
    wt = os.path.join(monitor_dir, "wt-20261129-1")
    repo = os.path.join(tmp, "repo")
    os.makedirs(os.path.join(repo, ".ai-dev-team", "workspace"))
    Path(repo, ".ai-dev-team", "workspace", "02_tasks.md").write_text("# board\n")
    os.makedirs(monitor_dir)
    os.symlink(repo, os.path.join(monitor_dir, "wt-evil"))

    def linked_worktree(name, head, rebasing=None):
        """A `git worktree add` layout: <wt>/.git names <repo>/.git/worktrees/<name>, which holds HEAD."""
        path, admin = os.path.join(monitor_dir, name), os.path.join(repo, ".git", "worktrees", name)
        os.makedirs(path)
        os.makedirs(admin)
        Path(path, ".git").write_text(f"gitdir: {admin}\n")
        Path(admin, "HEAD").write_text(head + "\n")
        if rebasing:
            os.makedirs(os.path.join(admin, "rebase-merge"))
            Path(admin, "rebase-merge", "head-name").write_text(rebasing + "\n")
        return path

    linked_worktree("wt-20261129-1", "ref: refs/heads/team-rules/20261129-x")
    wt_master = linked_worktree("wt-20261129-2", "ref: refs/heads/master")
    wt_rebasing = linked_worktree("wt-20261129-3", "0123456789abcdef0123456789abcdef01234567",
                                  "refs/heads/team-rules/20261129-y")
    MONITOR_GIT_CASES = [
        ("git merge team-rules/x", True),
        (f"git -C {repo} merge team-rules/x", True),
        (f"git -C {repo} rebase master", True),
        (f"cd {repo} && git cherry-pick abc123", True),
        (f"git -C {repo} pull --ff-only", True),
        (f"git -C {repo} reset --hard HEAD~1", True),
        (f"bash -c 'git -C {repo} merge team-rules/x'", True),
        (f"git -C {wt} push origin HEAD:master", True),
        (f"git push", True),
        (f"git -C {wt} update-ref refs/heads/master HEAD", True),
        (f"git -C {wt} branch -f master HEAD", True),
        (f"git -C {repo} branch -D team-rules/x", True),
        (f"git -C {wt} fetch . team-rules/x:master", True),
        (f"git -C {monitor_dir}/wt-evil merge team-rules/x", True),
        (f"git -C {wt}/../../../../repo merge team-rules/x", True),
        (f"git --git-dir={repo}/.git merge team-rules/x", True),
        (f"git -C $REPO merge team-rules/x", True),
        (f"git -C {wt} rebase master", False),
        (f"cd {wt} && git cherry-pick abc123", False),
        (f"git -C {wt} merge master", False),
        (f"git -C {wt} reset --hard HEAD", False),
        (f"git -C {repo} log --oneline master..team-rules/x", False),
        (f"git -C {repo} branch --list 'team-rules/*'", False),
        (f"git -C {repo} fetch -q", False),
        ("grep -n 'git merge' notes.md", False),
        # the directory git acts on cannot be read: environment, pushd, a cd that does not last, a missing worktree
        (f"GIT_DIR={repo}/.git GIT_WORK_TREE={repo} git merge team-rules/x", True, wt),
        (f"export GIT_DIR={repo}/.git; git merge team-rules/x", True, wt),
        (f"env GIT_COMMON_DIR={repo}/.git git -C {wt} merge team-rules/x", True),
        (f"pushd {repo} && git merge team-rules/x", True, wt),
        (f"(cd {wt}); git merge team-rules/x", True),
        (f"x=$(cd {wt}); git merge team-rules/x", True),
        (f"builtin cd {repo}; git merge team-rules/x", True, wt),
        (f"cd {monitor_dir}/wt-missing 2>/dev/null; git merge team-rules/x", True),
        # a monitor worktree whose HEAD is not a team-rules branch
        (f"git -C {wt_master} merge team-rules/x", True),
        # always denied for a monitor, also inside its worktree
        (f"git -C {wt} -c alias.mg=merge mg team-rules/x", True),
        (f"git -c ALIAS.mg=merge -C {repo} mg team-rules/x", True),
        (f"git -C {wt} -c include.path=/tmp/a.cfg mg team-rules/x", True),
        (f"git -C {wt} config alias.mg merge", True),
        (f"GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.mg GIT_CONFIG_VALUE_0=merge git -C {wt} mg x", True),
        (f"g\\it -C {repo} merge team-rules/x", True),
        (f"g\\it merge team-rules/x", True, wt),
        (f"'g'it -C {repo} merge team-rules/x", True),
        (f"G=git; $G -C {repo} merge team-rules/x", True),
        (f"git -C {wt} symbolic-ref HEAD refs/heads/master && git -C {wt} merge --ff-only team-rules/x", True),
        (f"git -C {repo} worktree add -f {monitor_dir}/wt-x master", True),
        (f"git -C {repo} worktree move {wt} {monitor_dir}/wt-y", True),
        # still allowed: work inside its own team-rules worktree and reads anywhere
        ("git rebase master", False, wt),
        ("git rebase --continue", False, wt_rebasing),
        (f"git -C {repo} worktree list", False),
        (f"git -C {wt} log -1 --format=%H", False),
        (f"git -C {repo} status --short", False),
        (f"$TEAM_BIN/monitor-integrate.sh land {wt} 'Merge rule: rebase notes'", False),
    ]
    monitor_git_denied = getattr(guard, "monitor_git_denied", None)
    try:
        if monitor_git_denied is None:
            problem(GUARD, "no monitor_git_denied: a monitor's merge / push / rebase is not guarded (SEC-T18)")
        for command, expected, *cwd in MONITOR_GIT_CASES if monitor_git_denied else []:
            data = {"agent_id": "a1", "agent_type": "vr-team:monitor", "cwd": cwd[0] if cwd else repo,
                    "tool_name": "Bash", "tool_input": {"command": command}}
            if monitor_git_denied(data) != expected:
                problem(GUARD, f"monitor git guard should {'deny' if expected else 'allow'}: {command!r}"
                               + (f" (cwd {os.path.basename(cwd[0])})" if cwd else ""))
        for command in (f"git -C {repo} merge x", f"git -C {repo} log --oneline -3", f"git -C {repo} diff --stat",
                        "git status --short", f"g\\it -C {repo} log -1"):
            if monitor_git_denied and monitor_git_denied({"agent_id": "a1", "agent_type": "vr-team:developer",
                                                          "cwd": repo, "tool_input": {"command": command}}):
                problem(GUARD, f"the monitor git rule applies to monitor agents only: {command!r}")
        # wired into the hook: a monitor merge in the repo is denied, a rebase in its worktree is not
        for command, denied in [(f"git -C {repo} merge team-rules/x", True), (f"git -C {wt} rebase master", False)]:
            event = {"hook_event_name": "PreToolUse", "session_id": f"check-team-{os.getpid()}", "agent_id": "a1",
                     "agent_type": "vr-team:monitor", "cwd": repo, "tool_name": "Bash",
                     "tool_input": {"command": command}}
            out = subprocess.run([sys.executable, "-I", "-S", str(GUARD)], input=json.dumps(event),
                                 capture_output=True, text=True, env=dict(os.environ)).stdout
            if ("MON-5" in out) != denied:
                problem(GUARD, f"hook run for a monitor {command!r}: denied={'MON-5' in out}, want {denied}")
    finally:
        if saved is None:
            os.environ.pop("XDG_STATE_HOME", None)
        else:
            os.environ["XDG_STATE_HOME"] = saved

if problems:
    print("\n".join(problems))
    print(f"\n{len(problems)} problem(s)")
    sys.exit(1)
print(f"ok: {len(docs)} files, {len(packs)} rule packs ({', '.join(f'{k}:{v}' for k, v in packs.items())})")
