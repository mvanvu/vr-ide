"""Leader guard of the vr-team content (PreToolUse, UserPromptSubmit, Stop).

During a dev-team run the main session is the leader: it plans, briefs and talks to the user, while agents
change the project's files. This hook denies a leader tool call that would change a project file (or a file in another git repository) outside
`.ai-dev-team/` and `.claude/`, or stage a whole folder, or `cd` outside a subshell. Agent calls (the input carries `agent_id`) may edit
files, but commands that discard or move other people's work on the shared tree, kill processes by name or
detach a process from the harness are denied for everyone, a leader spawn of a team agent without an explicit `model` is denied, as are shell writes into the team files that still
expand a backtick. Agents may not write project files through inline node / python scripts or run `sed -i` over
several files (COST-8). A monitor agent may not write project files (MON-1), nor merge, push, rebase, cherry-pick or move refs outside its own `<state>/wt-*` worktree (MON-5), nor a qc agent while a reviewer or developer of the session runs (BASE-50). A leader note line in the board or decisions whose
leading time is ahead of the clock is denied (note times come from `date`). Agents may not add a third browser script to a task's `qa-artifacts/` folder within 90 minutes. Repositories without a team workspace and leader
sessions that never loaded the dev-team skill (a Skill call or a typed `/vr-team:dev-team`, not the skill listing)
Its Stop check refuses the end of a leader turn while agents run with no checkpoint armed, or with `monitor: on` in local.md and
no monitor agent spawned for over 40 minutes. are left alone. Any error lets the call through.

Hotfix (UserPromptSubmit): a user prompt naming a hotfix writes a per-session marker; while it stands the leader may change
project files directly and the Stop watchdog check is skipped. Only the user's prompt sets it (no tool call may touch the
marker); `hotfix off` / `hotfix done` / `end hotfix`, a typed `/vr-team:dev-team`, or 6 hours without a hotfix prompt end it.

Turned off for one machine by the user with `leader_guard: off` in `.ai-dev-team/local.md`.
"""
import calendar
import json
import mmap
import os
import re
import shlex
import sys
import tempfile
import time

ALLOWED_DIRS = ('.ai-dev-team', '.claude')
BASH_WRITES = re.compile(
    r"\bsed\s+(-[a-zA-Z]*\s+)*-i|\bperl\s+(-[a-zA-Z]*\s+)*-[a-zA-Z]*i|\bgit\s+(checkout\s+--|restore\s+(?!--staged)|stash\b|apply\b)"
)
PY_HEREDOC = re.compile(r"\bpython3?\s+(-[A-Za-z]+\s+)*-\s*<<")
PY_WRITES = re.compile(r"\.write\(|open\([^)]*['\"][wa]\+?['\"]")
PY_RETYPE = re.compile(r"\.replace\(|\bre\.sub\(")
RETYPE_REASON = (
    "vr-team guard (COST-8): a `python3 -` heredoc that re-types old and new text into files is not allowed. "
    "Use the Edit tool (all changes to one file in one pass), `perl -pi -e` for one substitution across many files, "
    "or `git apply` with a unified diff; a python script only for real logic, saved as a file under $TEAM_WS.")
SHARED_TREE = re.compile(
    r"(?P<BASE_11>\bgit\s+(checkout\s+(--|-p\b|\S+\s+--|[^-\s]\S*[./])|restore\s+(?!--staged)"
    r"|stash\b(?!\s+(list|show)\b)|clean\b|reset\s+--(hard|keep|merge)\b)"
    r"|\bgit\s+(rebase|pull|merge)\b[^;&|\n]*--autostash)"
    r"|(?P<BASE_15>\bpkill\b|\bkillall\b)"
    r"|(?P<BASE_14>\bnohup\b|(^|[^&|>])&\s*($|;|\n|\))|\bsetsid\b|\bdisown\b)"
)
SHARED_ADVICE = {
    'BASE-11': "it can discard or hide other people's work on the shared tree. Copy a file to $TEAM_WS/ and back "
               "instead of checkout/restore/stash (a branch switch is `git switch`; `git stash list` / `show` are allowed).",
    'BASE-14': "it detaches a process from the harness. Run a long command with run_in_background (through "
               "run-heavy.sh) and end your turn; never nohup, setsid, disown or a trailing &.",
    'BASE-15': "it stops processes by name or pattern. Stop only your own background task with TaskStop <id>.",
    'BASE-24': "only the leader stages and commits, at commit time. After resolving a conflict, report "
               "`DONE merge: <files>` and the leader stages them.",
}
WAIT_LOOP = re.compile(r"\b(while|until|for)\b[^;\n]*[;\n]?\s*do\b(?:(?!\bdone\b).)*?\bsleep\b", re.S)
WAIT_REASON = (
    "vr-team guard (BASE-14, COST-3): a loop with `sleep` that waits on another process or a file is not allowed "
    "(a `pgrep -f` loop can match its own command line and never end). Run the command itself through "
    "$TEAM_BIN/run-heavy.sh (it applies a timeout) in the foreground, or with run_in_background and end your turn: "
    "you are resumed when it finishes. The leader waits with one ScheduleWakeup or Monitor checkpoint.")
AGENT_GIT = re.compile(r"\bgit\s+(switch|checkout\b|branch\s+-[dD]|commit|add|rm\b|mv\b|reset\b|restore\b"
                       r"|update-index\b|read-tree\b|write-tree\b|commit-tree\b|update-ref\b)")
SHARED_REASON = (
    "vr-team guard ({rule}): denied at `{fragment}` - {advice} Words only searched, listed or stored (a grep "
    "pattern, `command -v` / `which` names, a `for` list, a note heredoc, a python string) are not matched. After "
    "this denial stop that step and report it; never reach the same effect with another command such as "
    "`git update-index` (BASE-34)."
)
TEAM_WRITE = re.compile(r"(>>?|\btee\b)[^;&|\n]*(\.ai-dev-team|TEAM_WS|TEAM_STATE)|\.ai-dev-team[^;&|\n]*&&[^;|\n]*(>>?|\btee\b)")
QUOTED_HEREDOC = re.compile(r"<<-?\s*(['\"])(\w+)\1.*?\n\2[ \t]*(\n|$)", re.S)
SINGLE_QUOTED = re.compile(r"'[^']*'")
SUBST_REASON = (
    "vr-team guard: this command writes into the team files while the shell still expands a backtick in it, "
    "so `...` runs as a command and its output (a whole git diff, for example) lands in the board. "
    "Write board, notes and decisions with the Edit tool, or a heredoc with a quoted delimiter (<<'EOF'); "
    "put a time from `date` in a variable first: t=$(date +%H:%M); then use \"$t\" outside the quoted text.")
SCRIPT_TARGET = re.compile(r"(?:>|\btee\s+(?:-a\s+)?)\s*([^\s;&|<>]+\.(?:mjs|cjs|js|ts|py))\b")
BROWSER_SCRIPT = re.compile(r"playwright|chromium\.launch|webkit\.launch")
SCRIPT_REASON = (
    "vr-team guard (COST-13, qa-verification browser-testing P.1): this task folder already has browser scripts "
    "written in the last 90 minutes. Extend one of them to take a list of flows or states (one browser launch, one "
    "result line per flow) and run it with arguments, instead of writing a new script and launching a browser per check.")
STAGE_ALL = re.compile(r"\bgit\s+add\s+(-A\b|--all\b|\.(\s|$)|-u\b)")
STAGE_LIST = re.compile(r"\bgit\s+add\b[^;&|\n]*--pathspec-from-file|\bxargs\b[^|;&\n]*\bgit\s+add\b")
GIT_GLOBAL = re.compile(r"\bgit((?:\s+(?:-C\s+\S+|-c\s+\S+|--git-dir(?:=|\s+)\S+|--work-tree(?:=|\s+)\S+|--no-pager|-P|--literal-pathspecs))+)(?=\s)")


def strip_git_globals(command):
    """`git -C dir add …` must match the same rules as `git add …`; returns the command and the last -C dir."""
    cdir = None
    for match in GIT_GLOBAL.finditer(command):
        found = re.findall(r"-C\s+(\S+)", match.group(1))
        if found:
            cdir = found[-1].strip("'\"")
    return GIT_GLOBAL.sub("git", command), cdir


STAGE_STATUS = re.compile(r"\bgit\s+(status|diff\s+--name-only|ls-files)\b.*(\bgit\s+add\s+[^\n]*--pathspec-from-file|\|\s*(xargs\s+)?git\s+add\b)", re.S)
PLUGIN_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TEAM_BIN = os.path.join(PLUGIN_ROOT, 'skills', 'project-profiling', 'references')
REASON = (
    "vr-team guard: during a dev-team run the leader does not change project files "
    "(dev-team SKILL, first paragraph). Make it a board task for a developer, or a one-line text fix with Edit "
    "on a .md file. Files under .ai-dev-team/ and .claude/ stay writable. Only the user turns this off "
    "(`leader_guard: off` in .ai-dev-team/local.md), or allows direct edits for this session by asking for a "
    "hotfix (a prompt with the word `hotfix`; `hotfix off` ends it) - tell the user, never write the marker yourself. "
    f"Loaded vr-team copy: TEAM_BIN={TEAM_BIN} - use it in every brief; if the board notes hold another TEAM_BIN, "
    "load /vr-team:dev-team again (Phase 0 step 4) instead of searching the disk."
)


def find_root(start):
    path = os.path.abspath(start or os.getcwd())
    while True:
        if os.path.isfile(os.path.join(path, '.ai-dev-team', 'workspace', '02_tasks.md')):
            return path
        parent = os.path.dirname(path)
        if parent == path:
            return None
        path = parent


ABS_PATH = re.compile(r"(?<![\w.])(/[^\s'\"`;&|()<>]+)")


def find_run_root(data):
    """The run's root from the session directory, else from the paths the call names.

    A session whose start directory was renamed or moved keeps the old path as its directory,
    so the paths in the call are the only link to the workspace."""
    root = find_root(data.get('cwd'))
    if root:
        return root
    tool_input = data.get('tool_input') or {}
    candidates = [tool_input.get('file_path') or '']
    candidates += ABS_PATH.findall(tool_input.get('command') or '')
    for path in candidates:
        if path.startswith('/'):
            start = path
            while start and not os.path.isdir(start):
                start = os.path.dirname(start)
            root = find_root(start) if start else None
            if root:
                return root
    return None


def guard_off(root):
    try:
        with open(os.path.join(root, '.ai-dev-team', 'local.md'), encoding='utf-8') as fh:
            return re.search(r'^leader_guard:\s*off\b', fh.read(), re.M) is not None
    except OSError:
        return False


LOAD_HINT = re.compile(
    rb'"skill":\s*"(?:vr-team:)?dev-team"|<command-name>/(?:vr-team:)?dev-team</command-name>')
LOAD_SKILLS = ('vr-team:dev-team', 'dev-team')
LOAD_COMMAND = re.compile(
    r'^\s*(?:<command-message>[^<]*</command-message>\s*)?<command-name>/(?:vr-team:)?dev-team</command-name>')


def _session(data):
    return re.sub(r'[^A-Za-z0-9_-]', '', str(data.get('session_id', '')))


def is_skill_load(entry):
    """A transcript entry that really loads the dev-team skill: the leader's Skill call, or the user typing the command.

    The skill listing, deny texts, tool results and quoted briefs that merely name the skill do not count."""
    content = (entry.get('message') or {}).get('content')
    if entry.get('type') == 'assistant':
        return any(isinstance(b, dict) and b.get('type') == 'tool_use' and b.get('name') == 'Skill'
                   and (b.get('input') or {}).get('skill') in LOAD_SKILLS for b in content or [])
    if entry.get('type') != 'user' or entry.get('isMeta'):
        return False
    if isinstance(content, str):
        return bool(LOAD_COMMAND.match(content))
    return any(isinstance(b, dict) and b.get('type') == 'text' and LOAD_COMMAND.match(b.get('text') or '')
               for b in content or [])


def transcript_loads_skill(path):
    """True when the transcript holds a real dev-team skill load (see is_skill_load)."""
    try:
        with open(path, 'rb') as fh, mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as mm:
            for match in LOAD_HINT.finditer(mm):
                start = mm.rfind(b'\n', 0, match.start()) + 1
                end = mm.find(b'\n', match.end())
                try:
                    entry = json.loads(mm[start:end if end != -1 else len(mm)])
                except ValueError:
                    continue
                if isinstance(entry, dict) and is_skill_load(entry):
                    return True
    except (OSError, ValueError):
        return False
    return False


def leading_run(data):
    """True when this session loaded the dev-team skill; a positive is cached per session.

    The cache name carries a version: files written by the older rule (any mention of the skill) are ignored."""
    session = _session(data)
    cache = os.path.join(tempfile.gettempdir(), f'ai-dev-team-leader-v2-{session}')
    if session and os.path.exists(cache):
        return True
    found = transcript_loads_skill(data.get('transcript_path') or '')
    if found and session:
        open(cache, 'w').close()
    return found


HOTFIX_PREFIX = 'ai-dev-team-hotfix-'
HOTFIX_TTL = 6 * 3600
HOTFIX_ON = re.compile(r'\bhot[- ]?fix(es|ing)?\b', re.I)
HOTFIX_OFF = re.compile(
    r"\bhot[- ]?fix\s+(off|done|over|ended|end)\b|\b(end|stop|finish|no|not|without|don't)\s+(the\s+|a\s+)?hot[- ]?fix\b",
    re.I)
DEV_TEAM_PROMPT = re.compile(r'(^|\s)/(vr-team:)?dev-team\b')
HOTFIX_NOTE_ON = (
    "vr-team: the user asked for a hotfix. Until the user says `hotfix off` (or types /vr-team:dev-team), the "
    "leader guard lets this session change project files directly, with no board task, agents or watchdog required. "
    "Normal care still applies: keep the change small, run the related tests and verify the fix; when a run is open, "
    "add one line to decisions.md naming the hotfix and its files.")
HOTFIX_NOTE_OFF = "vr-team: hotfix ended; the leader guard applies again for this session."
MARKER_REASON = (
    "vr-team guard: the hotfix marker is set only by the user's own prompt (the word `hotfix`); no tool call may "
    "create, change or remove it. Ask the user if a direct edit is needed.")


def hotfix_marker(data):
    session = _session(data)
    return os.path.join(tempfile.gettempdir(), HOTFIX_PREFIX + session) if session else None


def hotfix_active(data, now=None):
    """True while the user's hotfix marker for this session stands and is younger than HOTFIX_TTL."""
    marker = hotfix_marker(data)
    try:
        return bool(marker) and (now or time.time()) - os.path.getmtime(marker) < HOTFIX_TTL
    except OSError:
        return False


# The harness also delivers agent hand-backs, task notifications and messages from other sessions as prompts;
# their text is never the user's request, so it may neither start nor end a hotfix.
HARNESS_PROMPT = re.compile(
    r"\AAnother Claude session sent a message|<agent-message\b|<task-notification>|\[SYSTEM NOTIFICATION"
    r"|\[Subagent hand-back\]")


def prompt_check(data):
    """UserPromptSubmit: a prompt the user typed that names a hotfix sets (or refreshes) the session's marker; ending
    words or a typed dev-team command clear it; harness-delivered prompts change nothing. Returns 'on', 'off' or
    None."""
    marker = hotfix_marker(data)
    prompt = str(data.get('prompt') or '')
    if not marker or HARNESS_PROMPT.search(prompt.lstrip()):
        return None
    if HOTFIX_OFF.search(prompt) or DEV_TEAM_PROMPT.search(prompt):
        if os.path.exists(marker):
            os.remove(marker)
            return 'off'
        return None
    if HOTFIX_ON.search(prompt):
        with open(marker, 'w') as fh:
            fh.write(str(int(time.time())))
        return 'on'
    return None


def marker_touched(data):
    """A tool call that names the hotfix marker: only the user's prompt may set or clear it."""
    tool_input = data.get('tool_input') or {}
    text = ' '.join(str(tool_input.get(k) or '') for k in ('command', 'file_path', 'notebook_path'))
    return HOTFIX_PREFIX in text


def inside(path, root):
    path = os.path.abspath(path)
    return path == root or path.startswith(root + os.sep)


def git_toplevel(path):
    """The working tree that holds `path` (a `.git` directory or worktree file above it), else None."""
    start = os.path.dirname(path)
    while not os.path.isdir(start):
        parent = os.path.dirname(start)
        if parent == start:
            return None
        start = parent
    while True:
        if os.path.exists(os.path.join(start, '.git')):
            return start
        parent = os.path.dirname(start)
        if parent == start:
            return None
        start = parent


def edit_denied(data, root):
    tool_input = data.get('tool_input') or {}
    target = tool_input.get('file_path') or tool_input.get('notebook_path')
    if not target:
        return False
    target = os.path.abspath(os.path.join(data.get('cwd') or root, target))
    if not inside(target, root):
        # A run's tasks may change a sibling repository; its files are agent work too.
        root = git_toplevel(target)
        if not root or inside(target, os.path.expanduser('~/.claude')):
            return False
    rel = os.path.relpath(target, root)
    if rel.split(os.sep, 1)[0] in ALLOWED_DIRS:
        return False
    if data.get('tool_name') == 'Edit' and target.endswith('.md'):
        size = len(tool_input.get('old_string', '')) + len(tool_input.get('new_string', ''))
        if size <= 400:
            return False
    return True


DATA_HEREDOC = re.compile(r"<<-?[ \t]*(['\"])(\w+)\1([^\n]*)\n(.*?)^[ \t]*\2[ \t]*$", re.S | re.M)
PLAIN_HEREDOC = re.compile(r"(?<!<)<<-?[ \t]*(\w+)([^\n]*)\n(.*?)^[ \t]*\1[ \t]*$", re.S | re.M)
ANY_HEREDOC = re.compile(r"(?<!<)<<-?[ \t]*(['\"]?)(\w+)\1[^\n]*\n.*?^[ \t]*\2[ \t]*$", re.S | re.M)
# Names a lookup only prints (`command -v`, `which`, `type`, `whereis`) and the words of a `for` list are data.
LOOKUP_ARGS = re.compile(r"((?:^|[;&|(\n])\s*(?:(?:if|elif|while|until|do|then|else|!)\s+)*(?:command\s+-[vV]|which|type|whereis)\b)"
                         r"([^;&|\n)`]*)")
FOR_LIST = re.compile(r"((?:^|[;&|(\n])\s*for\s+\w+\s+in\b)([^;\n]*)")
PY_RUNS = re.compile(r"\b(subprocess|Popen|pty|pexpect|commands)\b|\bos\.(system|popen|exec|spawn|posix_spawn|fork)")
PY_STRING = re.compile(r"'''.*?'''|\"\"\".*?\"\"\"|'(?:\\.|[^'\\\n])*'|\"(?:\\.|[^\"\\\n])*\"", re.S)
DATA_SINKS = ('cat', 'tee')
DATA_COMMANDS = DATA_SINKS + ('grep', 'egrep', 'fgrep', 'rg', 'echo', 'printf')
RUNS_TEXT = re.compile(
    r"\|\s*(?:sudo\s+)?(?:\S*/)?(?:(?:ba|z|da|k)?sh|python3?|perl|node|ruby|xargs|ssh|eval|source)\b"
    r"|(?:^|[;&|(\n]|\$\()\s*(?:eval|source|\.)\s")


def _command_word(text):
    """First word of the last simple command in `text`, skipping `VAR=value` prefixes."""
    words = re.split(r"[;&|(`\n]|\$\(", text)[-1].split()
    while words and re.match(r"\w+=", words[0]):
        words.pop(0)
    return os.path.basename(words[0]) if words else ''


def _subst_end(text, i):
    """Index of the `)` closing the `$(` at text[i], or of the last character when it never closes."""
    depth, j, n = 0, i + 1, len(text)
    while j < n:
        ch = text[j]
        if ch == '\\':
            j += 2
            continue
        if ch == "'":
            end = text.find("'", j + 1)
            j = n if end < 0 else end + 1
            continue
        if ch == '"':
            j = _dquote_end(text, j) + 1
            continue
        if ch == '(':
            depth += 1
        elif ch == ')':
            depth -= 1
            if depth == 0:
                return j
        j += 1
    return n - 1


def _dquote_end(text, i):
    """Index of the `"` closing the double quote at text[i] (a `$(...)` inside may hold its own quotes); -1 if none."""
    j, n = i + 1, len(text)
    while j < n:
        ch = text[j]
        if ch == '\\':
            j += 2
        elif ch == '"':
            return j
        elif text.startswith('$(', j):
            j = _subst_end(text, j) + 1
        elif ch == '`':
            end = text.find('`', j + 1)
            j = n if end < 0 else end + 1
        else:
            j += 1
    return -1


def _substitutions(text, strip):
    """Only the `$(...)` and backtick parts of double-quoted text: the shell runs them, the rest is plain data."""
    kept, j, n = [], 0, len(text)
    while j < n:
        if text[j] == '\\':
            j += 2
        elif text.startswith('$(', j):
            end = _subst_end(text, j)
            kept.append(_quoted_args(text[j:end + 1], strip))
            j = end + 1
        elif text[j] == '`':
            end = text.find('`', j + 1)
            end = n - 1 if end < 0 else end
            kept.append(text[j:end + 1])
            j = end + 1
        else:
            j += 1
    return ' '.join(kept)


def _quoted_args(command, strip):
    """`command` with quoted arguments of DATA_COMMANDS emptied (all of them when strip is None).

    A double-quoted argument keeps its `$(...)` and backtick substitutions, which the shell runs."""
    out, scan, i, n = [], [], 0, len(command)
    while i < n:
        ch = command[i]
        if ch == '\\':
            out.append(command[i:i + 2])
            scan.append('xx')
            i += 2
        elif ch == '"':
            j = _dquote_end(command, i)
            if j < 0:
                out.append(command[i:])
                break
            data = strip is None or _command_word(''.join(scan)) in DATA_COMMANDS
            out.append('"%s"' % _substitutions(command[i + 1:j], strip) if data else command[i:j + 1])
            scan.append('""')
            i = j + 1
        elif ch == "'":
            end = command.find("'", i + 1)
            if end < 0:
                out.append(command[i:])
                break
            data = strip is None or _command_word(''.join(scan)) in DATA_COMMANDS
            out.append("''" if data else command[i:end + 1])
            scan.append("''")
            i = end + 1
        else:
            out.append(ch)
            scan.append(ch)
            i += 1
    return ''.join(out)


def strip_data(command):
    """Drop text a command only stores or searches and never runs, so the shared-tree patterns do not match words
    inside it: the body of a heredoc fed to `cat` / `tee` (an unquoted one keeps its `$(...)` / backtick parts),
    the string literals of a `python3 -` heredoc that starts no process, quoted arguments of cat, tee, grep, rg,
    echo and printf (single- or double-quoted; a double-quoted one keeps its `$(...)` / backtick parts), the names
    after `command -v` / `which` / `type` / `whereis` and the words of a `for` list. Nothing is dropped when that
    text is piped into a shell or interpreter, or eval'd."""
    def head_of(match):
        return command[command.rfind('\n', 0, match.start()) + 1:match.start()]

    def heredoc(match):
        head = head_of(match)
        word = _command_word(head)
        if RUNS_TEXT.search(head + match.group(3)):
            return match.group(0)
        body = PY_STRING.sub("''", match.group(4))
        if word in ('python', 'python3') and not PY_RUNS.search(body):
            return "<<'%s'%s\n%s%s" % (match.group(2), match.group(3), body, match.group(2))
        if word not in DATA_SINKS:
            return match.group(0)
        return "<<'%s'%s\n%s" % (match.group(2), match.group(3), match.group(2))

    def plain_heredoc(match):
        head = head_of(match)
        if _command_word(head) not in DATA_SINKS or RUNS_TEXT.search(head + match.group(2)):
            return match.group(0)
        return "<<%s%s\n%s\n%s" % (match.group(1), match.group(2), _substitutions(match.group(3), True), match.group(1))

    command = DATA_HEREDOC.sub(heredoc, command)
    command = PLAIN_HEREDOC.sub(plain_heredoc, command)
    if RUNS_TEXT.search(_quoted_args(command, None)):
        return command
    return _strip_lists(_quoted_args(command, True))


def _strip_lists(command):
    """Empty the names of a lookup and the words of a `for` list outside heredoc bodies; substitutions stay."""
    def lists(text):
        keep = lambda m: m.group(1) + ' ' + _substitutions(m.group(2), True)
        return FOR_LIST.sub(keep, LOOKUP_ARGS.sub(keep, text))

    out, last = [], 0
    for match in ANY_HEREDOC.finditer(command):
        out.append(lists(command[last:match.start()]))
        out.append(match.group(0))
        last = match.end()
    out.append(lists(command[last:]))
    return ''.join(out)


def shared_tree_match(data, agent):
    """(rule, fragment) of the first shared-tree pattern the command matches once its data text is dropped."""
    command, _ = strip_git_globals((data.get('tool_input') or {}).get('command') or '')
    command = strip_data(command)
    match = SHARED_TREE.search(command)
    if match:
        rule = next(name for name, text in match.groupdict().items() if text is not None).replace('_', '-')
        raw = match.group(0)
        if raw.rstrip(' \t\n;)').endswith('&'):  # a trailing &: quote the end of its command line
            line = command[:match.start() + raw.rindex('&') + 1]
            return rule, line[line.rfind('\n') + 1:][-60:].strip()
        end = match.end()
        while end < len(command) and command[end] not in ' \t\n;&|)':
            end += 1  # finish the word the pattern stopped in
        return rule, command[match.start():end].strip(' \t\n;)')
    match = agent and AGENT_GIT.search(command)
    return ('BASE-24', match.group(0)) if match else None


def shared_tree_denied(data, agent):
    return bool(shared_tree_match(data, agent))


def shared_reason(found):
    rule, fragment = found
    return SHARED_REASON.format(rule=rule, fragment=fragment.replace('`', "'"), advice=SHARED_ADVICE[rule])


def stage_denied(data, root):
    """Leader `git add` of everything or of a folder: only a task's own files are staged (BASE-7)."""
    command, cdir = strip_git_globals((data.get('tool_input') or {}).get('command') or '')
    if STAGE_ALL.search(command) or STAGE_STATUS.search(command) or STAGE_LIST.search(command):
        return True
    base = os.path.join(data.get('cwd') or root, cdir) if cdir else (data.get('cwd') or root)
    for match in re.finditer(r"\bgit\s+add\s+([^;&|\n]+)", command):
        for arg in match.group(1).split():
            if arg.startswith('-') or arg.startswith('$('):
                continue
            path = os.path.join(base, arg)
            rel = os.path.relpath(os.path.abspath(path), root)
            if os.path.isdir(path) and (rel.startswith('..') or rel.split(os.sep, 1)[0] not in ALLOWED_DIRS):
                return True
    return False


MERGE_STEP = re.compile(r"\bgit\s+merge(?![-\w])(?!\s+--(?:abort|quit|continue)\b)")
CHAINED_MERGE_REASON = (
    "vr-team guard: one `git merge` per command (verdict gate item 32). Merge the main branch into "
    "the worktree first, check it exited clean (`git -C <worktree> diff --name-only --diff-filter=U` empty, "
    "merge check green), and only then merge the branch into the main branch in a separate call; a conflict in "
    "the worktree goes to a developer who removes the markers.")


def chained_merge_denied(data):
    """Two merges in one leader command: the merge into the main branch would run before the worktree merge was checked."""
    command, _ = strip_git_globals((data.get('tool_input') or {}).get('command') or '')
    return len(MERGE_STEP.findall(strip_data(command))) > 1


LEADER_CD = re.compile(r'(?:^|&&|\|\||;|\n)\s*cd(?:\s|$)')
CD_REASON = (
    "vr-team guard: the leader never `cd`s — its shell keeps the directory between calls and the "
    "user's `!` commands run in it. Use absolute paths, `git -C <dir>`, a tool's own directory flag, or a "
    "subshell `( cd <dir> && … )`.")


def cd_denied(data):
    """A leader `cd` outside a subshell changes the directory the user's commands run in."""
    command = (data.get('tool_input') or {}).get('command') or ''
    if command.lstrip().startswith('('):
        return False
    return bool(LEADER_CD.search(command))


def bash_denied(data):
    command = (data.get('tool_input') or {}).get('command') or ''
    if '.ai-dev-team' in command:
        return False
    if BASH_WRITES.search(command):
        return True
    return bool(PY_HEREDOC.search(command) and PY_WRITES.search(command))


def retype_denied(data):
    """Agent edits that re-type text through a python heredoc (COST-8)."""
    command = (data.get('tool_input') or {}).get('command') or ''
    return bool(PY_HEREDOC.search(command) and PY_WRITES.search(command) and PY_RETYPE.search(command))


NODE_EVAL = re.compile(r"\bnode\s+(-[A-Za-z-]+\s+)*(-e\b|--eval\b|-p\b|--print\b|-\s*<<|<<)")
NODE_WRITES = re.compile(r"\b(writeFileSync|writeFile|appendFileSync|appendFile)\s*\(")
PY_INLINE = re.compile(r"\bpython3?\s+(-[A-Za-z]+\s+)*(-\s*<<|-c\b)")
PY_OPEN_WRITE = re.compile(
    r"(?<![\w.])open\(\s*(?P<path>[^,()]+(?:\([^()]*\))?[^,()]*?)\s*,\s*(?:mode\s*=\s*)?[rbf]?['\"](?P<mode>[rwaxbt+]+)['\"]")
PY_RECEIVER = r"((?:pathlib\.)?Path\([^()]*\)|[A-Za-z_][\w.]*)"
PY_METHOD_WRITE = re.compile(PY_RECEIVER + r"\.(?:write_text|write_bytes)\(")
PY_METHOD_OPEN = re.compile(PY_RECEIVER + r"\.open\(\s*(?:mode\s*=\s*)?['\"](?P<mode>[rwaxbt+]+)['\"]")
PY_ANY_METHOD_WRITE = re.compile(r"\.(write_text|write_bytes)\(")
SCRATCH_PATH = re.compile(r"\.ai-dev-team/|\.ai-dev-team['\"]|TEAM_WS|TEAM_STATE|['\"/]tmp/|^['\"]?/tmp/")
SED_FANOUT = re.compile(
    r"\bxargs\b[^|;&\n]*\bsed\s[^|;&\n]*(-[A-Za-z]*i|--in-place)"
    r"|-exec(dir)?\s+[^;\n]*?\bsed\s[^;\n]*(-[A-Za-z]*i|--in-place)"
    r"|\bfor\s+\w+\s+in\b[^\n]*?;?\s*do\b[^\n]*?\bsed\s[^|;&\n]*(-[A-Za-z]*i|--in-place)", re.S)
WRITE_REASON = (
    "vr-team guard (COST-8): an inline node or python script that writes project files, or `sed -i` over several "
    "project files, is not allowed. Use the Edit tool (all changes to one file in one pass), `perl -pi -e` for one "
    "substitution across many files, or `git apply` with a unified diff; `sed -i` on one file, or on files under /tmp/ "
    "(the session scratchpad) or a qa-artifacts/ folder, stays allowed; a script only for real logic, saved as a file "
    "under $TEAM_WS. Inline scripts may write only under .ai-dev-team/, $TEAM_WS, $TEAM_STATE or /tmp/.")
# Where a fanned-out `sed -i` may write: scratch, not project files (the scratchpad lives under /tmp).
QA_ARTIFACTS = re.compile(r"(?:\A|/)\.ai-dev-team/workspace/qa-artifacts(?:/|\Z)")
TMPDIR_REF = re.compile(r"\$\{?TMPDIR\}?")
TMPDIR_SET = re.compile(r"(?:\A|[\s;&|(])(?:export\s+|env\s+)?TMPDIR=")


def _scratch_roots():
    roots = {'/tmp', tempfile.gettempdir(), os.environ.get('TMPDIR') or '/tmp'}
    return {os.path.realpath(r) for r in roots if r and os.path.isabs(r)}


def _sed_scratch(path, line=''):
    """True when `path` resolves (`..` and links resolved) under /tmp, the temp dir from the environment or a
    team qa-artifacts folder. `$TMPDIR` counts only from the environment, never when the line assigns it; any other
    variable, a substitution or a path leaving its root is not scratch."""
    path = path.strip("'\"")
    if TMPDIR_REF.search(path):
        if TMPDIR_SET.search(line) or not os.environ.get('TMPDIR'):
            return False
        path = TMPDIR_REF.sub(lambda _: os.environ['TMPDIR'], path)
    if not path or '$' in path or '`' in path or '__SUBST__' in path:
        return False
    path = os.path.normpath(path)
    if path == '..' or path.startswith('../'):
        return False
    if os.path.isabs(path):
        real = os.path.realpath(path)
        if any(real == r or real.startswith(r.rstrip('/') + '/') for r in _scratch_roots()):
            return True
        path = real
    return bool(QA_ARTIFACTS.search(path))


def _line_tokens(line):
    try:
        lexer = shlex.shlex(line, posix=True, punctuation_chars=';&|()<>')
        lexer.whitespace_split = True
        return list(lexer)
    except ValueError:
        return None


PUNCT = set(';&|()<>')
SHELL_LEAD = ('do', 'then', 'else', 'elif', 'if', 'while', 'until', '!', '{', 'time', 'nohup', 'exec')


def _command_at(tokens):
    """Index of the program word of one simple command, past `VAR=x`, shell keywords and `env` / `command` (any
    path) with their options; -1 when it cannot be read (`env -S`, whose program sits inside one string)."""
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        if tok in SHELL_LEAD or re.fullmatch(r"[A-Za-z_]\w*=\S*", tok):
            i += 1
        elif os.path.basename(tok) in ('env', 'command'):
            i += 1
            while i < len(tokens) and tokens[i].startswith('-'):
                if tokens[i] in ('-S', '--split-string') or tokens[i].startswith(('-S', '--split-string=')):
                    return -1
                i += 2 if tokens[i] in ('-u', '-C', '--unset', '--chdir') else 1
        else:
            return i
    return i


def _upto_end(tokens, start, ends):
    out = []
    for tok in tokens[start:]:
        if tok in ends or (tok and set(tok) <= PUNCT):
            break
        out.append(tok)
    return out


def _fanout_scratch_only(line):
    """A find -exec or `for` loop `sed -i` line whose every target is scratch: the find roots (find without a root
    searches `.`), the loop list, and every sed file word other than `{}` and the loop variable. xargs reads its
    files from a pipe or the terminal, which cannot be checked, so it never counts as scratch."""
    tokens = _line_tokens(line)
    if tokens is None or 'xargs' in (os.path.basename(t) for t in tokens):
        return False
    allowed, roots, sed_at = {'{}'}, [], None
    if any(os.path.basename(t) == 'find' for t in tokens):
        at = next(i for i, t in enumerate(tokens) if os.path.basename(t) == 'find')
        for tok in tokens[at + 1:]:
            if tok.startswith(('-', '(', '!')) or set(tok) <= PUNCT:
                break
            roots.append(tok)
        if not roots:
            return False
        sed_at = next((i + 1 for i, t in enumerate(tokens) if t in ('-exec', '-execdir')), None)
        if sed_at is not None:
            skip = _command_at(_upto_end(tokens, sed_at, ('+',)))
            sed_at = None if skip < 0 else sed_at + skip
    elif 'for' in tokens and 'in' in tokens:
        at = tokens.index('for')
        if at + 2 >= len(tokens) or tokens[at + 2] != 'in':
            return False
        var = tokens[at + 1]
        allowed |= {'$' + var, '${' + var + '}'}
        roots = _upto_end(tokens, at + 3, ('do',))
        if not roots:
            return False
        sed_at = next((i for i, t in enumerate(tokens) if os.path.basename(t) == 'sed' and i > at), None)
    if sed_at is None or sed_at >= len(tokens) or os.path.basename(tokens[sed_at]) != 'sed':
        return False
    files = _sed_files(_upto_end(tokens, sed_at + 1, ('+',)))
    if files is None:
        return False
    return all(_sed_scratch(r, line) for r in roots) and all(f in allowed or _sed_scratch(f, line) for f in files)


def _resolve(expr, script):
    """The text of a written path: the expression, plus the right side of a simple `name = ...` assignment."""
    expr = expr.strip()
    if re.fullmatch(r"[A-Za-z_]\w*", expr):
        match = re.search(r"(?m)(?:^|[;\s])" + re.escape(expr) + r"\s*=\s*([^\n;]+)", script)
        return match.group(1) if match else ''
    return expr


def py_write_denied(command):
    """A python heredoc or `python3 -c` that writes a file outside the team and scratch folders."""
    if not PY_INLINE.search(command):
        return False
    targets = []
    for match in PY_OPEN_WRITE.finditer(command):
        if set(match.group('mode')) & set('wax+'):
            targets.append(match.group('path'))
    for match in PY_METHOD_OPEN.finditer(command):
        if set(match.group('mode')) & set('wax+'):
            targets.append(match.group(1))
    receivers = [m.group(1) for m in PY_METHOD_WRITE.finditer(command)]
    if len(receivers) < len(PY_ANY_METHOD_WRITE.findall(command)):
        return True  # a write_text / write_bytes whose path cannot be read
    targets += receivers
    return any(not SCRATCH_PATH.search(_resolve(t, command)) for t in targets)


def _sed_files(tokens):
    """Files named by one `sed` call (tokens after `sed`), or None when it is not in-place."""
    in_place, script_given, rest, i = False, False, [], 0
    while i < len(tokens):
        tok = tokens[i]
        if tok == '--':
            rest += tokens[i + 1:]
            break
        if tok.startswith('--'):
            if tok.startswith('--in-place'):
                in_place = True
            elif tok in ('--expression', '--file'):
                script_given, i = True, i + 1
            elif tok.startswith(('--expression=', '--file=')):
                script_given = True
        elif tok.startswith('-') and len(tok) > 1:
            flags = tok[1:]
            pos_i = flags.find('i')
            if pos_i != -1:
                in_place = True
                flags = flags[:pos_i]  # GNU sed: the rest of the cluster is the backup suffix
            if 'e' in flags or 'f' in flags:
                script_given = True
                if flags.endswith(('e', 'f')):
                    i += 1
        else:
            rest.append(tok)
        i += 1
    if not in_place:
        return None
    return rest if script_given else rest[1:]


def sed_fanout_denied(command):
    """`sed -i` over two or more project files, a glob, a command substitution, xargs, find -exec or a loop. Files
    under /tmp/ (the scratchpad) or a qa-artifacts/ folder are scratch, not project files, and stay allowed."""
    if SED_FANOUT.search(command):
        lines = [l for l in command.split('\n') if SED_FANOUT.search(l)]
        if not lines or not all(_fanout_scratch_only(l) for l in lines):
            return True  # also a loop spread over several lines, whose targets cannot be read per line
    for line in command.split('\n'):
        if not re.search(r"\bsed\b", line):
            continue
        # Every sed call on the line counts, also beside a find / loop already proven scratch-only above, whose
        # `{}` and loop variable name only those scratch files.
        allowed = set()
        if SED_FANOUT.search(line):
            allowed = {'{}'} | {form % v for v in re.findall(r"\bfor\s+(\w+)\s+in\b", line)
                                for form in ('$%s', '${%s}')}
        line = re.sub(r"\$\([^()]*\)|`[^`]*`", ' __SUBST__ ', line)
        tokens = _line_tokens(line)
        if tokens is None:
            continue
        segment = []
        for tok in tokens + [';']:
            if tok and set(tok) <= set(';&|()<>'):
                if segment and segment[-1].isdigit() and set(tok) & set('<>'):
                    segment.pop()  # the file descriptor of a redirect such as 2>/dev/null
                at = _command_at(segment)  # `VAR=x sed …`, `/usr/bin/env sed …`, `then sed …` still run sed
                if at < 0 and any(re.search(r"\bsed\b", t) for t in segment):
                    return True
                if 0 <= at < len(segment) and os.path.basename(segment[at]) == 'sed':
                    files = _sed_files(segment[at + 1:])
                    if files is not None and (len(files) >= 2 or any(
                            '__SUBST__' in f or re.search(r"[*?\[]", f) for f in files)) and not all(
                            f in allowed or _sed_scratch(f, line) for f in files):
                        return True
                segment = []
            else:
                segment.append(tok)
    return False


def inline_write_denied(data):
    """Agent edits through inline node / python scripts or a fanned-out `sed -i` (COST-8)."""
    command = (data.get('tool_input') or {}).get('command') or ''
    if NODE_EVAL.search(command) and NODE_WRITES.search(command):
        return True
    return py_write_denied(command) or sed_fanout_denied(command)


def substitution_denied(data):
    """A shell write into the team files that still expands a backtick (board pasted with command output)."""
    command = (data.get('tool_input') or {}).get('command') or ''
    if '`' not in command or not TEAM_WRITE.search(command):
        return False
    live = SINGLE_QUOTED.sub('', QUOTED_HEREDOC.sub('', command))
    return '`' in live


def extra_script_denied(data):
    """An agent writing yet another browser script into a task's qa-artifacts folder."""
    tool_input = data.get('tool_input') or {}
    cwd = data.get('cwd') or os.getcwd()
    if data.get('tool_name') == 'Write':
        target, body = tool_input.get('file_path') or '', tool_input.get('content') or ''
    else:
        command = tool_input.get('command') or ''
        match = SCRIPT_TARGET.search(command)
        if not match:
            return False
        target, body = match.group(1), command
        lead = re.match(r"\s*cd\s+([^\s;&|]+)\s*(&&|;)", command)
        if lead:
            cwd = os.path.join(cwd, os.path.expanduser(lead.group(1)))
    if not target.endswith(('.mjs', '.cjs', '.js', '.ts', '.py')) or not BROWSER_SCRIPT.search(body):
        return False
    target = os.path.abspath(os.path.join(cwd, os.path.expanduser(target)))
    folder = os.path.dirname(target)
    if 'qa-artifacts' not in folder.split(os.sep) or os.path.exists(target):
        return False
    recent = 0
    now = time.time()
    for name in os.listdir(folder):
        path = os.path.join(folder, name)
        if not name.endswith(('.mjs', '.cjs', '.js', '.ts', '.py')) or now - os.path.getmtime(path) > 5400:
            continue
        with open(path, encoding='utf-8', errors='ignore') as fh:
            if BROWSER_SCRIPT.search(fh.read(20000)):
                recent += 1
    return recent >= 2


MONITOR_REASON = (
    "vr-team guard (MON-1): the monitor never changes the watched project. Report the finding to the leader as a "
    "`run-fix`; rule changes go only into the team-rules worktree from `$TEAM_BIN/monitor-integrate.sh start`.")


def monitor_write_denied(data, root):
    """A monitor agent writing a project file outside the team folder."""
    if not str(data.get('agent_type') or '').endswith('monitor'):
        return False
    target = (data.get('tool_input') or {}).get('file_path') or (data.get('tool_input') or {}).get('notebook_path')
    if not target:
        return False
    target = os.path.abspath(os.path.join(data.get('cwd') or root, target))
    return inside(target, root) and os.path.relpath(target, root).split(os.sep, 1)[0] != '.ai-dev-team'


MONITOR_GIT_REASON = (
    "vr-team guard (MON-5, SEC-T18): a monitor never merges, pushes, rebases, cherry-picks or moves refs of the "
    "watched repository; history changes happen only inside its own worktree (`$TEAM_BIN/monitor-integrate.sh start`, "
    "under ~/.local/state/ai-dev-team/monitor/wt-*), and `land` leaves the team-rules branch unmerged for the user. "
    "Report a failed landing (exit 3/4/5) to the leader instead of finishing it by hand. Write a plain `git` with "
    "`-C <worktree>`; GIT_DIR-style variables, pushd, git aliases, symbolic-ref and worktree add / move are refused.")
GIT_HISTORY = re.compile(
    r"\bgit((?:\s+(?:-C\s+\S+|-c\s+\S+|--git-dir(?:=|\s+)\S+|--work-tree(?:=|\s+)\S+|--no-pager|-P"
    r"|--literal-pathspecs))*)\s+(merge|push|rebase|cherry-pick|pull|am|revert|reset|update-ref|branch|fetch)\b"
    r"([^;&|\n]*)")
CD_STEP = re.compile(r"(?:^|[;&|(\n])\s*cd\s+([^\s;&|)]+)")
CD_WORD = re.compile(r"(?<![\w./-])(?:cd|chdir)(?![\w.-])")
# History commands that only move the worktree's own checked-out branch; everything else writes shared refs.
WORKTREE_LOCAL = ('merge', 'rebase', 'cherry-pick', 'pull', 'am', 'revert', 'reset')
# Ways to point git at another repository than the one the cd / -C steps name: the directory becomes unknown.
GIT_ENV_DIR = re.compile(r"(?<!\w)(?:GIT_DIR|GIT_WORK_TREE|GIT_COMMON_DIR|GIT_INDEX_FILE|GIT_NAMESPACE)(?!\w)"
                         r"|(?<![\w-])(?:pushd|popd)(?![\w-])")
# Always denied for a monitor: they rename what a later git verb does or which branch it moves.
GIT_GLOBALS = r"(?:\s+(?:-C\s+\S+|-c\s*\S+|--config-env(?:=|\s+)\S+|--git-dir(?:=|\s+)\S+|--work-tree(?:=|\s+)\S+" \
              r"|--no-pager|-P|--literal-pathspecs))*"
MONITOR_GIT_ALWAYS = re.compile(
    r"\bgit\b[^;&|\n]*?\s(?:-c\s*|--config-env(?:=|\s+))(?:alias|include|includeif)\."
    r"|\bgit" + GIT_GLOBALS + r"\s+(?:symbolic-ref\b|worktree\s+(?:add|move)\b"
    r"|config\b[^;&|\n]*?\s(?:alias|include|includeif)\.)"
    r"|(?<!\w)GIT_CONFIG(?:_\w+)?\s*=", re.I)
GIT_WORD = re.compile(r"(?<![\w-])git(?![\w-])")
# A command word held in a variable or substitution followed by a git verb: what runs cannot be read.
VAR_GIT_VERB = re.compile(
    r"(?:^|[;&|({\n]|\b(?:then|do|else)\s)\s*(?:\w+=\S*\s+)*[\"']?(?:\$\{?\w+\}?|\$\([^()]*\)|`[^`]*`)[\"']?"
    r"(?:\s+-\S+(?:\s+[^\s;&|-]\S*)?)*\s+(?:merge|push|rebase|cherry-pick|pull|am|revert|reset|update-ref|branch"
    r"|fetch|symbolic-ref|worktree|config)\b")


def monitor_state_dir():
    base = os.environ.get('XDG_STATE_HOME') or os.path.join(os.path.expanduser('~'), '.local', 'state')
    return os.path.realpath(os.path.join(base, 'ai-dev-team', 'monitor'))


def _read_first_line(path):
    try:
        with open(path, encoding='utf-8', errors='ignore') as fh:
            return fh.readline().strip()
    except OSError:
        return ''


def _in_monitor_worktree(path):
    """True when `path` (resolved, links followed) lies inside a `<state>/wt-*` monitor worktree whose checked-out
    branch is a team-rules branch: HEAD reads `ref: refs/heads/team-rules/…`, or, while a rebase stops with HEAD
    detached, the rebase's head-name does. A missing folder, a plain directory or any other branch is not one, so a
    `cd` that failed or a worktree switched to the main branch cannot move shared refs."""
    rel = os.path.relpath(os.path.realpath(path), monitor_state_dir())
    first = rel.split(os.sep, 1)[0]
    if rel.startswith('..') or not first.startswith('wt-'):
        return False
    root = os.path.join(monitor_state_dir(), first)
    dotgit = os.path.join(root, '.git')
    if os.path.isfile(dotgit):
        line = _read_first_line(dotgit)
        if not line.startswith('gitdir:'):
            return False
        admin = os.path.join(root, line[len('gitdir:'):].strip())
    elif os.path.isdir(dotgit):
        admin = dotgit
    else:
        return False
    branch = 'refs/heads/team-rules/'
    head = _read_first_line(os.path.join(admin, 'HEAD'))
    if head.startswith('ref:'):
        return head[len('ref:'):].strip().startswith(branch)
    return any(_read_first_line(os.path.join(admin, step, 'head-name')).startswith(branch)
               for step in ('rebase-merge', 'rebase-apply'))


def _git_dir_of(command, match, cwd):
    """The directory one git call acts on: the last `cd` before it, then its `-C` options; None when unknown — a
    cd the steps cannot read (`builtin cd`, a bare `cd`), or one inside a subshell or substitution that has ended
    before the git call."""
    here = cwd or os.getcwd()
    before = command[:match.start()]
    steps = list(CD_STEP.finditer(before))
    if len(steps) != len(CD_WORD.findall(before)) or (steps and re.search(r"[()`]", before[steps[0].end():])):
        return None
    for step in steps:
        here = os.path.join(here, os.path.expanduser(step.group(1).strip("'\"")))
    globals_ = match.group(1) or ''
    if '--git-dir' in globals_ or '--work-tree' in globals_:
        return None
    for found in re.findall(r"-C\s+(\S+)", globals_):
        here = os.path.join(here, os.path.expanduser(found.strip("'\"")))
    return None if '$' in here or '`' in here else os.path.normpath(here)


def _plain_words(command):
    """The command with shell quoting and escapes taken out of words, so `g\\it`, `'g'it` and `$'git'` read `git`."""
    command = re.sub(r"\$(['\"])", r"\1", command)
    command = re.sub(r"\\(?=[\w-])", '', command)
    command = re.sub(r"''|\"\"", '', command)
    return re.sub(r"(['\"])([\w-]+)\1", r"\2", command)


def monitor_git_denied(data):
    """A monitor agent's git call that could change the main branch or any shared ref (SEC-T18)."""
    if not str(data.get('agent_type') or '').endswith('monitor'):
        return False
    raw = strip_data((data.get('tool_input') or {}).get('command') or '')
    command = _plain_words(raw)
    if len(GIT_WORD.findall(command)) > len(GIT_WORD.findall(raw)) or VAR_GIT_VERB.search(raw):
        return True  # an escaped, quoted or variable git word: only a plain `git` is read
    if MONITOR_GIT_ALWAYS.search(command):
        return True
    unknown_dir = bool(GIT_ENV_DIR.search(command))
    for match in GIT_HISTORY.finditer(command):
        verb, args = match.group(2), match.group(3)
        if verb == 'push' or verb == 'update-ref':
            return True
        if verb == 'branch':
            if re.search(r"(^|\s)(-[a-zA-Z]*[fdDmMcC]|--(force|delete|move|copy|set-upstream-to|unset-upstream))\b", args):
                return True
            continue
        if verb == 'fetch':
            if any(re.fullmatch(r"\+?[^\s:@]*:[^\s:]+", t) for t in args.split()):
                return True  # a refspec that writes a local ref
            continue
        if verb == 'reset' and not re.search(r"--(hard|merge|keep)\b", args):
            continue
        where = None if unknown_dir else _git_dir_of(command, match, data.get('cwd'))
        if verb in WORKTREE_LOCAL and (where is None or not _in_monitor_worktree(where)):
            return True
    return False


QC_WRITE_REASON = (
    "vr-team guard (BASE-50): a verifier adds, edits or removes no project file while another team agent works "
    "on the tree ({others}). Put the harness under $TEAM_WS/qa-artifacts/<task>/, run a check that needs code inside "
    "the project after the review verdict or in your own copy of the tree, and hand a test worth keeping to the "
    "leader as a proposed file in your report.")


def qc_write_denied(data, root):
    """A qc agent editing a project file outside the team folders while a reviewer or developer of the session runs.

    Returns the other agents' types, else None."""
    if str(data.get('agent_type') or '').rsplit(':', 1)[-1] != 'qc':
        return None
    target = (data.get('tool_input') or {}).get('file_path') or (data.get('tool_input') or {}).get('notebook_path')
    if not target:
        return None
    target = os.path.abspath(os.path.join(data.get('cwd') or root, target))
    if not inside(target, root) or os.path.relpath(target, root).split(os.sep, 1)[0] in ALLOWED_DIRS:
        return None
    # An agent's hook input may carry the leader's transcript or the agent's own one under `<leader>/subagents/`.
    transcript = str(data.get('transcript_path') or '').split(os.sep + 'subagents' + os.sep, 1)[0]
    if not transcript.endswith('.jsonl'):
        transcript += '.jsonl'
    metas = []
    running_agents(transcript, metas)
    others = sorted({str(m.get('agentType')) for m in metas
                     if str(m.get('agentType') or '') in ('vr-team:reviewer', 'vr-team:developer')})
    return ', '.join(others) or None


NOTE_FILES = ('02_tasks.md', 'decisions.md')
NOTE_TIME = re.compile(r"(?:^|\n|\\n|[/^|'\x22])[ \t]*-[ \t]+([01]\d|2[0-3]):([0-5]\d)\b")
NOTE_WRITE = re.compile(r">>?|\btee\b|\b(?:perl|sed)\b[^\n]*\s-[A-Za-z]*i")
NOTE_SLACK = 2  # minutes a literal note time may run ahead of the clock
TIME_REASON = (
    "vr-team guard (dev-team SKILL, Progress to the user): a board note or decision line starts with a "
    "time later than the clock now ({now}). Note times come from `date +%H:%M` run at that moment, never estimated: "
    "write `- $(date +%H:%M) …` in an unquoted heredoc or echo, or run `date +%H:%M` first and use what it prints.")


def future_note_time(data, now=None):
    """A leader write to the board or decisions that adds a note line whose leading `HH:MM` is ahead of the clock.

    Only times not already at the start of a line in the target file count, so moving or correcting an existing
    line passes; earlier times (a verdict or user message recorded late) always pass. Returns the clock or None."""
    tool_input = data.get('tool_input') or {}
    if data.get('tool_name') == 'Bash':
        text = tool_input.get('command') or ''
        names = [n for n in NOTE_FILES if n in text]
        if not names or not NOTE_WRITE.search(text):
            return None
        targets = [p for p in ABS_PATH.findall(text) if os.path.basename(p) in names]
    else:
        target = tool_input.get('file_path') or ''
        if os.path.basename(target) not in NOTE_FILES:
            return None
        text = tool_input.get('new_string') or tool_input.get('content') or ''
        old = tool_input.get('old_string') or ''
        text = '\n'.join(line for line in text.split('\n') if line not in old)
        targets = [target]
    existing = ''
    for path in targets:
        try:
            with open(path, encoding='utf-8', errors='ignore') as fh:
                existing += fh.read()
        except OSError:
            pass
    clock = time.localtime(now)
    minute = clock.tm_hour * 60 + clock.tm_min
    for hour, mins in NOTE_TIME.findall(text):
        ahead = (int(hour) * 60 + int(mins) - minute) % 1440
        if NOTE_SLACK < ahead < 720 and not re.search(r"(?m)^[ \t]*-[ \t]+%s:%s\b" % (hour, mins), existing):
            return time.strftime('%H:%M', clock)
    return None


MODEL_REASON = (
    "vr-team guard: every spawn of a team agent passes `model` explicitly, taken from the Model per role "
    "table (dev-team SKILL); an omitted model inherits the session's model instead of the task's.")


def spawn_denied(data):
    """A leader Agent call for a vr-team agent without an explicit model."""
    tool_input = data.get('tool_input') or {}
    kind = str(tool_input.get('subagent_type') or '')
    return kind.startswith('vr-team:') and not tool_input.get('model')


CHECKPOINT_REASON = (
    "vr-team guard (dev-team SKILL, Unattended runs 6 Watchdog): agents of this session are still "
    "running and no checkpoint is armed, so nothing wakes you if one hangs. Before ending the turn arm one "
    "checkpoint: ScheduleWakeup (delaySeconds ~300, prompt `watchdog checkpoint: check running agents, post the "
    "board line`) or a Monitor. At each checkpoint an agent with no new output for ~20 minutes, or a test or "
    "build older than its timeout, is stuck — stop it and brief a fresh agent from its notes.")


def _ts(value):
    try:
        return calendar.timegm(time.strptime(value[:19], "%Y-%m-%dT%H:%M:%S"))
    except (TypeError, ValueError):
        return None


def running_agents(transcript, metas=None):
    """Background agents of this session whose run has not finished (from the subagents' meta files).

    With a `metas` list, each running agent's meta is appended to it too."""
    folder = os.path.join(transcript[:-len('.jsonl')], 'subagents')
    names = []
    now = time.time()
    for name in os.listdir(folder) if os.path.isdir(folder) else []:
        if not name.endswith('.meta.json'):
            continue
        path = os.path.join(folder, name)
        log = path[:-len('.meta.json')] + '.jsonl'
        if now - os.path.getmtime(log if os.path.exists(log) else path) > 86400:
            continue
        with open(path, encoding='utf-8') as fh:
            meta = json.load(fh)
        if meta.get('requestShape') == 'background' and not meta.get('finished') and not meta.get('stoppedByUser'):
            names.append(meta.get('description') or name)
            if metas is not None:
                metas.append(meta)
    return names


def checkpoint_armed(transcript):
    """True when a ScheduleWakeup, Monitor or cron armed by this session has not fired or expired yet."""
    now = time.time()
    armed = False
    with open(transcript, encoding='utf-8', errors='ignore') as fh:
        for line in fh:
            if '"tool_use"' not in line or not re.search(r'"(ScheduleWakeup|Monitor|CronCreate|CronDelete)"', line):
                continue
            try:
                entry = json.loads(line)
            except ValueError:
                continue
            # Request copies (`api-request-blob`) repeat earlier tool calls without a timestamp.
            if entry.get('type') != 'assistant':
                continue
            started = _ts(entry.get('timestamp'))
            for block in (entry.get('message') or {}).get('content') or []:
                if not isinstance(block, dict) or block.get('type') != 'tool_use':
                    continue
                name, args = block.get('name'), block.get('input') or {}
                if name == 'ScheduleWakeup':
                    armed = bool(not args.get('stop') and started and started + float(args.get('delaySeconds') or 0) + 60 > now)
                elif name == 'Monitor':
                    armed = bool(started and started + float(args.get('timeout_ms') or 1800000) / 1000 > now)
                elif name == 'CronCreate':
                    armed = True
                elif name == 'CronDelete':
                    armed = False
    return armed


MONITOR_DUE = 40 * 60
MONITOR_SCAN_REASON = (
    "vr-team guard (vr-team:monitor skill, Leader procedure, Cadence): `monitor: on` in "
    ".ai-dev-team/local.md, agents are running and no monitor scan has started for over 40 minutes. Before ending "
    "the turn spawn `vr-team:monitor` with model `sonnet`, mode `scan`, in the background (brief: the four team "
    "paths, repo root, rules_src, this transcript path, \"report findings per references/monitor-checks.md §2\"), "
    "and write `monitor-last: <HH:MM> (<n> findings)` in the board notes when it reports.")


def monitor_on(root):
    try:
        with open(os.path.join(root, '.ai-dev-team', 'local.md'), encoding='utf-8') as fh:
            return re.search(r'^monitor:\s*on\b', fh.read(), re.M) is not None
    except OSError:
        return False


def monitor_scan_due(transcript, metas, now=None):
    """True when no monitor agent runs and none was spawned for MONITOR_DUE seconds.

    The clock starts at the last monitor spawn, else at the session's first team-agent spawn."""
    if any(str(m.get('agentType') or '').endswith('monitor') for m in metas):
        return False
    first = last_monitor = None
    with open(transcript, encoding='utf-8', errors='ignore') as fh:
        for line in fh:
            if '"tool_use"' not in line or 'vr-team:' not in line or '"subagent_type"' not in line:
                continue
            try:
                entry = json.loads(line)
            except ValueError:
                continue
            if entry.get('type') != 'assistant':
                continue
            started = _ts(entry.get('timestamp'))
            for block in (entry.get('message') or {}).get('content') or []:
                if not isinstance(block, dict) or block.get('type') != 'tool_use' or block.get('name') not in ('Agent', 'Task'):
                    continue
                kind = str((block.get('input') or {}).get('subagent_type') or '')
                if not kind.startswith('vr-team:') or not started:
                    continue
                first = first or started
                if kind == 'vr-team:monitor':
                    last_monitor = started
    since = last_monitor or first
    return bool(since) and (now or time.time()) - since > MONITOR_DUE


def stop_check(data):
    """Stop hook: the leader may not end a turn with agents running and no checkpoint armed, nor skip a due monitor scan."""
    transcript = data.get('transcript_path') or ''
    if data.get('stop_hook_active') or not transcript.endswith('.jsonl') or not leading_run(data):
        return
    root = find_root(data.get('cwd'))
    if not root or guard_off(root) or hotfix_active(data):
        return
    metas = []
    agents = running_agents(transcript, metas)
    if not agents:
        return
    reasons = []
    if not checkpoint_armed(transcript):
        reasons.append(CHECKPOINT_REASON + ' Running: ' + ', '.join(agents[:6]) + '.')
    if monitor_on(root) and monitor_scan_due(transcript, metas):
        reasons.append(MONITOR_SCAN_REASON)
    if reasons:
        print(json.dumps({'decision': 'block', 'reason': ' '.join(reasons)}))


def deny(reason):
    print(json.dumps({'hookSpecificOutput': {
        'hookEventName': 'PreToolUse', 'permissionDecision': 'deny', 'permissionDecisionReason': reason}}))


def main():
    data = json.load(sys.stdin)
    if data.get('hook_event_name') == 'Stop':
        stop_check(data)
        return
    if data.get('hook_event_name') == 'UserPromptSubmit':
        state = prompt_check(data)
        if state and find_root(data.get('cwd')):
            print(json.dumps({'hookSpecificOutput': {
                'hookEventName': 'UserPromptSubmit',
                'additionalContext': HOTFIX_NOTE_ON if state == 'on' else HOTFIX_NOTE_OFF}}))
        return
    root = find_run_root(data)
    if not root or guard_off(root):
        return
    agent = bool(data.get('agent_id'))
    tool = data.get('tool_name')
    if marker_touched(data):
        deny(MARKER_REASON)
        return
    found = shared_tree_match(data, agent) if tool == 'Bash' else None
    if found:
        deny(shared_reason(found))
        return
    if agent and tool == 'Bash' and monitor_git_denied(data):
        deny(MONITOR_GIT_REASON)
        return
    if tool == 'Bash' and WAIT_LOOP.search((data.get('tool_input') or {}).get('command') or ''):
        deny(WAIT_REASON)
        return
    if tool == 'Bash' and substitution_denied(data):
        deny(SUBST_REASON)
        return
    if agent and tool == 'Bash' and retype_denied(data):
        deny(RETYPE_REASON)
        return
    if agent and tool == 'Bash' and inline_write_denied(data):
        deny(WRITE_REASON)
        return
    if agent and tool in ('Edit', 'Write', 'MultiEdit', 'NotebookEdit') and monitor_write_denied(data, root):
        deny(MONITOR_REASON)
        return
    if agent and tool in ('Edit', 'Write', 'MultiEdit', 'NotebookEdit'):
        others = qc_write_denied(data, root)
        if others:
            deny(QC_WRITE_REASON.format(others=others))
            return
    if agent and tool in ('Bash', 'Write') and extra_script_denied(data):
        deny(SCRIPT_REASON)
        return
    if agent or not leading_run(data):
        return
    if tool == 'Agent':
        if spawn_denied(data):
            deny(MODEL_REASON)
        return
    if tool == 'Bash' and cd_denied(data):
        deny(CD_REASON)
        return
    if tool == 'Bash' and chained_merge_denied(data):
        deny(CHAINED_MERGE_REASON)
        return
    if tool in ('Bash', 'Edit', 'Write'):
        clock = future_note_time(data)
        if clock:
            deny(TIME_REASON.format(now=clock))
            return
    if tool == 'Bash' and stage_denied(data, root):
        deny("vr-team guard: stage only the task's own files by name (BASE-7), never `git add -A`, "
             "`git add .`, `-u`, a whole folder, the whole `git status` list, a `--pathspec-from-file` list or `xargs git add` "
             "(also through `git -C <dir>` or a list built in an earlier call); other tasks' unreviewed changes would "
             "ride along. Stage named files, or `git add -- $($TEAM_BIN/rule-checks.sh task-diff <id> --name-only)`. "
             "Reaching a denied effect another way counts as resending the denied call (BASE-34).")
        return
    if hotfix_active(data):
        return  # the user asked for a hotfix: direct project edits are allowed
    denied = bash_denied(data) if tool == 'Bash' else edit_denied(data, root)
    if denied:
        deny(REASON)


if __name__ == '__main__':
    try:
        main()
    except Exception:  # never block on a guard failure
        pass
