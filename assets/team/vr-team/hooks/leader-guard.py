"""Leader guard of the vr-team content (PreToolUse, UserPromptSubmit, Stop).

During a dev-team run the main session is the leader: it plans, briefs and talks to the user, while agents
change the project's files. This hook denies a leader tool call that would change a project file (or a file in another git repository) outside
`.vr-team/` and `.claude/`, or stage a whole folder, or `cd` outside a subshell; a leader Bash call runs only allowlisted programs and writes only literal paths under `.vr-team/` or `.claude/worktrees/` (SEC-T13). Agent calls (the input carries `agent_id`) may edit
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
The marker and the leader cache live in this user's private 0700 directory (XDG_RUNTIME_DIR, else the state dir).

Turned off for one machine by the user with `leader_guard: off` in `.vr-team/local.md`. No tool call may add or change
a `leader_guard` line, and local.md is changed only with Edit / Write, whose result the guard reads. The monitor checks
(git only to read, no write into a `.git` path or local.md) run before that switch and before the run root is known, so
neither a guard turned off nor a call made outside the run root lets a monitor past them.
"""
import calendar
import fnmatch
import json
import mmap
import os
import re
import shlex
import stat
import subprocess
import sys
import tempfile
import time

ALLOWED_DIRS = ('.vr-team', '.claude')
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
TEAM_WRITE = re.compile(r"(>>?|\btee\b)[^;&|\n]*(\.vr-team|TEAM_WS|TEAM_STATE)|\.vr-team[^;&|\n]*&&[^;|\n]*(>>?|\btee\b)")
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
    "on a .md file. Files under .vr-team/ and .claude/ stay writable. Only the user turns this off "
    "(`leader_guard: off` in .vr-team/local.md), or allows direct edits for this session by asking for a "
    "hotfix (a prompt with the word `hotfix`; `hotfix off` ends it) - tell the user, never write the marker yourself. "
    f"Loaded vr-team copy: TEAM_BIN={TEAM_BIN} - use it in every brief; if the board notes hold another TEAM_BIN, "
    "load /vr-team:dev-team again (Phase 0 step 4) instead of searching the disk."
)


def find_root(start):
    path = os.path.abspath(start or os.getcwd())
    while True:
        if os.path.isfile(os.path.join(path, '.vr-team', 'workspace', '02_tasks.md')):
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
        with open(os.path.join(root, '.vr-team', 'local.md'), encoding='utf-8') as fh:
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


def _private_dir():
    """(fd, path) of this user's private guard directory, or (None, None) when none can be trusted.

    A shared temp dir lets another local user plant or pre-create a marker under a session id they can see, so the
    files live in a 0700 directory of the user: XDG_RUNTIME_DIR/vr-team, else <state>/vr-team/guard. The leaf is
    opened without following a link and trusted only when it is owned by this user and closed to others."""
    bases = []
    run = os.environ.get('XDG_RUNTIME_DIR') or ''
    if os.path.isabs(run):
        bases.append(os.path.join(run, 'vr-team'))
    state = os.environ.get('XDG_STATE_HOME') or os.path.join(os.path.expanduser('~'), '.local', 'state')
    if os.path.isabs(state):
        bases.append(os.path.join(state, 'vr-team', 'guard'))
    for path in bases:
        try:
            os.makedirs(path, mode=0o700, exist_ok=True)
            fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        except OSError:
            continue
        info = os.fstat(fd)
        if info.st_uid == os.geteuid() and not info.st_mode & 0o077:
            return fd, path
        os.close(fd)
    return None, None


def _private_stat(name):
    """The stat of a regular file `name` of this user in the private directory, else None (links are not read)."""
    fd, _ = _private_dir()
    if fd is None:
        return None
    try:
        info = os.stat(name, dir_fd=fd, follow_symlinks=False)
        return info if stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid() else None
    except OSError:
        return None
    finally:
        os.close(fd)


def _private_write(name, text):
    """Write `name` in the private directory without following a link; False when that cannot be done."""
    fd, _ = _private_dir()
    if fd is None:
        return False
    try:
        out = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600, dir_fd=fd)
        with os.fdopen(out, 'w') as fh:
            fh.write(text)
        return True
    except OSError:
        return False
    finally:
        os.close(fd)


def _private_remove(name):
    fd, _ = _private_dir()
    if fd is None:
        return False
    try:
        os.unlink(name, dir_fd=fd)
        return True
    except OSError:
        return False
    finally:
        os.close(fd)


def leading_run(data):
    """True when this session loaded the dev-team skill; a positive is cached per session.

    The cache name carries a version: files written by the older rule (any mention of the skill) are ignored."""
    session = _session(data)
    cache = f'ai-dev-team-leader-v2-{session}'
    if session and _private_stat(cache):
        return True
    found = transcript_loads_skill(data.get('transcript_path') or '')
    if found and session:
        _private_write(cache, '')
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


def _marker_name(data):
    session = _session(data)
    return HOTFIX_PREFIX + session if session else None


def hotfix_marker(data):
    """Path of this session's hotfix marker in the private directory (None without a session or a trusted dir)."""
    name = _marker_name(data)
    fd, path = _private_dir()
    if fd is not None:
        os.close(fd)
    return os.path.join(path, name) if name and path else None


def hotfix_active(data, now=None):
    """True while the user's hotfix marker for this session stands and is younger than HOTFIX_TTL."""
    name = _marker_name(data)
    info = _private_stat(name) if name else None
    return bool(info) and (now or time.time()) - info.st_mtime < HOTFIX_TTL


# The harness also delivers agent hand-backs, task notifications and messages from other sessions as prompts;
# their text is never the user's request, so it may neither start nor end a hotfix.
HARNESS_PROMPT = re.compile(
    r"\AAnother Claude session sent a message|<agent-message\b|<task-notification>|\[SYSTEM NOTIFICATION"
    r"|\[Subagent hand-back\]")


def prompt_check(data):
    """UserPromptSubmit: a prompt the user typed that names a hotfix sets (or refreshes) the session's marker; ending
    words or a typed dev-team command clear it; harness-delivered prompts change nothing. Returns 'on', 'off' or
    None."""
    name = _marker_name(data)
    prompt = str(data.get('prompt') or '')
    if not name or HARNESS_PROMPT.search(prompt.lstrip()):
        return None
    if HOTFIX_OFF.search(prompt) or DEV_TEAM_PROMPT.search(prompt):
        return 'off' if _private_stat(name) and _private_remove(name) else None
    if HOTFIX_ON.search(prompt):
        return 'on' if _private_write(name, str(int(time.time()))) else None
    return None


def marker_touched(data):
    """A tool call that names the hotfix marker: only the user's prompt may set or clear it."""
    tool_input = data.get('tool_input') or {}
    text = ' '.join(str(tool_input.get(k) or '') for k in ('command', 'file_path', 'notebook_path'))
    return HOTFIX_PREFIX in text


EDIT_TOOLS = ('Edit', 'Write', 'MultiEdit', 'NotebookEdit')
GUARD_LINE = re.compile(r'^[ \t]*leader_guard\b.*$', re.M)
GUARD_LINE_REASON = (
    "vr-team guard: only the user turns the guard off — no tool call adds or changes a `leader_guard` line, and "
    "`.vr-team/local.md` is changed only with Edit or Write (never a Bash redirect, tee, cp, mv or sed -i), so "
    "the guard can read the change. Ask the user if the guard is in the way.")


def _tool_target(data):
    tool_input = data.get('tool_input') or {}
    target = tool_input.get('file_path') or tool_input.get('notebook_path')
    if not target:
        return None
    return os.path.abspath(os.path.join(data.get('cwd') or os.getcwd(), str(target)))


def _edited_text(data, current):
    """The file text an Edit / Write / MultiEdit call would leave, from the current text."""
    tool_input = data.get('tool_input') or {}
    tool = data.get('tool_name')
    if tool == 'Write':
        return str(tool_input.get('content') or '')
    edits = tool_input.get('edits') if tool == 'MultiEdit' else [tool_input]
    text = current
    for edit in edits or []:
        if not isinstance(edit, dict):
            continue
        old, new = str(edit.get('old_string') or ''), str(edit.get('new_string') or '')
        text = text.replace(old, new) if edit.get('replace_all') else text.replace(old, new, 1)
    return text


def guard_line_denied(data):
    """A tool call that would add or change a `leader_guard` line of local.md, or change local.md through Bash,
    where the result cannot be read. Only the user turns the guard off (like the hotfix marker)."""
    tool = data.get('tool_name')
    if tool in EDIT_TOOLS:
        target = _tool_target(data)
        # D107: resolved first, so a link elsewhere that points at local.md is judged as local.md
        target = os.path.realpath(target) if target else None
        if not target or os.path.basename(target) != 'local.md':
            return False
        if tool == 'NotebookEdit':
            return True
        try:
            with open(target, encoding='utf-8', errors='replace') as fh:
                current = fh.read()
        except OSError:
            current = ''
        before = set(GUARD_LINE.findall(current))
        return bool(set(GUARD_LINE.findall(_edited_text(data, current))) - before)
    if tool != 'Bash':
        return False
    command = (data.get('tool_input') or {}).get('command') or ''
    targets, unread = bash_write_targets(command)
    if any(_matches_name(t, 'local.md') for t in targets) or (unread and 'local.md' in command):
        return True
    if 'leader_guard' in command:
        writes = [t for t in targets if t not in ('/dev/null', '/dev/stdout', '/dev/stderr')]
        return bool(writes or unread or re.search(r"\b(python3?|perl|node|ruby|sh|bash|zsh|eval)\b", command))
    return False


# Bash write targets: a redirect, tee, cp / mv / ln / install / rsync (destination), dd of=, truncate, and the
# files of an in-place sed / perl.
COPY_PROGRAMS = ('cp', 'mv', 'ln', 'install', 'rsync')


def _matches_name(target, name):
    base = target.rstrip('/').rsplit('/', 1)[-1]
    return any(fnmatch.fnmatchcase(name, w) for w in _brace_words(base)) if base else False


def _in_place_files(words):
    """Files an in-place `sed` / `perl` call rewrites (the script itself left out), else []."""
    base = os.path.basename(words[0])
    if base == 'sed':
        return _sed_files(words[1:]) or []
    if base != 'perl':
        return []
    in_place, script, files, i = False, False, [], 1
    while i < len(words):
        tok = words[i]
        if tok.startswith('-') and not tok.startswith('--') and len(tok) > 1:
            in_place = in_place or 'i' in tok[1:]
            if tok[-1] in 'eE':
                script, i = True, i + 1
        elif not tok.startswith('-'):
            files.append(tok)
        i += 1
    if not in_place:
        return []
    return files if script else files[1:]


def _line_write_targets(tokens):
    targets = []
    for i, tok in enumerate(tokens):
        if tok and set(tok) <= PUNCT and '>' in tok and i + 1 < len(tokens):
            nxt = tokens[i + 1]
            if (nxt and set(nxt) <= PUNCT) or (tok.endswith('&') and re.fullmatch(r"\d+-?|-", nxt)):
                continue  # `2>&1`, `>&-`: a descriptor, not a file
            targets.append(nxt)
    for seg in _segments(tokens):
        at = _command_at(seg)
        if at < 0 or at >= len(seg):
            continue
        words = seg[at:]
        base, args = os.path.basename(words[0]), words[1:]
        plain = [a for a in args if not a.startswith('-')]
        if base == 'tee':
            targets += plain
        elif base in COPY_PROGRAMS:
            named = [args[j + 1] for j, a in enumerate(args[:-1]) if a in ('-t', '--target-directory')]
            named += [a.split('=', 1)[1] for a in args if a.startswith('--target-directory=')]
            targets += named or plain[-1:]
        elif base == 'dd':
            targets += [a[3:] for a in args if a.startswith('of=')]
        elif base == 'truncate':
            targets += plain
        else:
            targets += _in_place_files(words)
    return targets


def bash_write_targets(command, depth=0):
    """(targets, unread): the files a Bash command writes by the forms above, also inside `$(...)`, backticks and
    code strings (`bash -c '…'`); `unread` is True when a line cannot be read."""
    if depth > 6:
        return [], True
    command = re.sub(r"\\\r?\n", '', command)
    flat, bodies = _split_substitutions(_drop_note_heredocs(command))
    targets, unread = [], False
    for body in bodies:
        more, bad = bash_write_targets(body, depth + 1)
        targets += more
        unread = unread or bad
    for line in flat.split('\n'):
        if not line.strip():
            continue
        tokens = _line_tokens(line)
        if tokens is None:
            unread = True
            continue
        targets += _line_write_targets(tokens)
        for tok in tokens:
            if re.search(r"\s", tok):  # code handed to a shell or interpreter as one argument
                more, bad = bash_write_targets(tok, depth + 1)
                targets += more
                unread = unread or bad
    return targets, unread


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
    # Team files only: `.vr-team/**` and a worktree's `.vr-team/**`, reached through no link.
    # Other `.claude/` paths (worktree sources, settings that hold this hook) are project files (SEC-T13).
    if TEAM_FILE.fullmatch(rel) and _no_link(root, rel):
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
    """A leader `cd` outside a subshell changes the directory the user's commands run in. A `cd` inside text the
    command only stores (a printf / echo argument, a note heredoc) is data."""
    command = (data.get('tool_input') or {}).get('command') or ''
    if command.lstrip().startswith('('):
        return False
    return bool(LEADER_CD.search(strip_data(command)))


# Leader Bash allowlist (SEC-T13, verdict gate item 35): a list of write shapes is never complete, so every
# simple command of a leader Bash call must name a program from these lists, and every file it writes must be a
# literal team file (`.vr-team/**`, or a worktree's `.vr-team/**`). rm / rmdir / mkdir may also
# act in the scratch dirs, rm also on a git-ignored build folder of a worktree. Anything else is denied.
READ_PROGRAMS = frozenset((
    'cat', 'head', 'tail', 'grep', 'egrep', 'fgrep', 'rg', 'ls', 'wc', 'sort', 'uniq', 'diff', 'cmp', 'comm', 'stat',
    'find', 'date', 'df', 'du', 'echo', 'printf', 'test', '[', 'true', 'false', ':', 'sed', 'awk', 'jq', 'tr', 'cut',
    'basename', 'dirname', 'realpath', 'readlink', 'pwd', 'which', 'type', 'tree', 'nl', 'tac', 'column', 'paste',
    'join', 'seq', 'expr', 'md5sum', 'sha1sum', 'sha256sum', 'od', 'ps', 'pgrep', 'id', 'whoami', 'hostname', 'uname',
    'nproc', 'free', 'uptime', 'printenv', 'set'))
# program -> (allowed short option letters, target kind of its operands)
TARGET_PROGRAMS = {'tee': ('aip', 'write'), 'cp': ('fvnpL', 'write'), 'mv': ('fvn', 'write'), 'touch': ('c', 'write'),
                   'rm': ('rfRvd', 'rm'), 'rmdir': ('pv', 'rm'), 'mkdir': ('pv', 'mkdir')}
GIT_READ_VERBS = frozenset((
    'status', 'log', 'show', 'diff', 'rev-parse', 'rev-list', 'ls-files', 'ls-tree', 'cat-file', 'merge-base',
    'describe', 'shortlog', 'blame', 'grep', 'name-rev', 'for-each-ref', 'show-ref', 'diff-tree', 'diff-index',
    'diff-files', 'merge-tree', 'check-ignore', 'count-objects', 'var', 'version', 'help', 'cherry', 'range-diff'))
GIT_C_VERBS = ('add', 'commit', 'merge', 'worktree', 'branch', 'config', 'push', 'fetch', 'submodule', 'restore')
GIT_GLOBAL_FLAGS = ('--no-pager', '-P', '--no-optional-locks', '--literal-pathspecs')
GIT_RUN_OPTIONS = re.compile(r"--output\b|--ext-diff\b|--open-files-in-pager\b|-O\b|--exec\b|--upload-pack\b|--receive-pack\b")
GIT_CONFIG_SET = re.compile(r"user\.(?:name|email)|credential\.\S+\.username")
CARGO_SUBCOMMANDS = ('build', 'test', 'check', 'clippy', 'bench', 'doc', 'fmt', 'metadata', 'tree', 'nextest')
CARGO_DENIED = re.compile(r"--fix\b|--allow-dirty\b|--allow-staged\b|--manifest-path\b|--config\b|-Z|--target-dir\b"
                          r"|--out-dir\b|--artifact-dir\b|--root\b")
SCRIPT_RUNNERS = ('python', 'python3', 'node', 'bash', 'sh')
LEADER_KEYWORDS = ('do', 'then', 'else', 'elif', 'if', 'while', 'until', '!', '{', 'time')
LEADER_ENDS = ('}', 'fi', 'done')
ASSIGN_OK = re.compile(
    r"(?:[a-z_][a-z0-9_]*|TEAM_(?:BIN|STATE|WS|TOOLS)|CARGO_TARGET_DIR|CARGO_TERM_COLOR|RUST_LOG|RUST_BACKTRACE"
    r"|AI_DEV_TEAM_(?:SLOTS|LOCK_WAIT|TIMEOUT|DISK_MIN_GB)|TZ|LC_ALL|LANG|NO_COLOR|CI|COLUMNS)=")
REDIR_PIECES = re.compile(r"&>>|&>|>>|>\||>&|<>|<<<|<<-|<<|<&|\|\||&&|\|&|;;|[;|&()<>]")
LITERAL_BAD = re.compile(r"[$`*?\[~]|__SUBST__|\{[^}]*(?:,|\.\.)[^}]*\}")
TEAM_FILE = re.compile(r"\.vr-team/.+|\.claude/worktrees/[^/]+/\.vr-team/.+")
WORKTREE_PATH = re.compile(r"\.claude/worktrees/[^/]+")
BUILD_DIR = re.compile(r"(?P<wt>\.claude/worktrees/[^/]+)/(?:.+/)?(?:target|target-[^/]+|dist|build)")
BASH_REASON = REASON + (
    " Leader Bash runs only allowlisted programs: reads (cat, grep, ls, git status/log/diff/show, …), "
    "`git -C <dir>` add / commit / merge / worktree / branch / push / fetch / submodule update / restore --staged / "
    "config user.*, $TEAM_BIN scripts, `$TEAM_BIN/run-heavy.sh cargo <build|test|check|clippy|…>` or a command of the "
    "profile's Commands table; it writes (redirect, tee, cp, mv, mkdir, sed -i) only literal team files under .vr-team/ "
    "or a worktree's .vr-team/ (no glob, variable, `..` or link), and removes only those, scratch dirs or a "
    "git-ignored worktree build folder. Write team files with the Edit / Write tool, never inline python, a shell "
    "fed on stdin, eval, env / command / builtin prefixes or cd before a write.")


def _shell_scan(text):
    """(text, heredocs): the command with comments, line continuations and heredoc bodies (with their terminator)
    removed, read the way the shell reads quotes, `$(...)` and backticks; heredocs are (body, quoted) pairs. None
    when the scan cannot be sure (arithmetic `((`, an odd heredoc word, a quote left open)."""
    out, heredocs, stack, pending, i, n = [], [], [], [], 0, len(text)

    def word_start():
        prev = out[-1][-1:] if out else ''
        return prev in ('', ' ', '\t', '\n', ';', '&', '|', '(', ')')
    while i < n:
        ch, top = text[i], (stack[-1] if stack else None)
        if top == "'":
            out.append(ch)
            i += 1
            if ch == "'":
                stack.pop()
            continue
        if top == '"':
            if ch == '\\' and text[i + 1:i + 2] == '\n':
                i += 2
            elif ch == '\\':
                out.append(text[i:i + 2])
                i += 2
            elif ch == '"':
                stack.pop()
                out.append(ch)
                i += 1
            elif text.startswith('$(', i):
                if text.startswith('$((', i):
                    return None
                stack.append(')')
                out.append('$(')
                i += 2
            elif ch == '`':
                stack.append('`')
                out.append(ch)
                i += 1
            else:
                out.append(ch)
                i += 1
            continue
        if ch == '\\':
            if text[i + 1:i + 2] != '\n':
                out.append(text[i:i + 2])
            i += 2
        elif ch in '\'"':
            stack.append(ch)
            out.append(ch)
            i += 1
        elif ch == '#' and word_start():
            end = text.find('\n', i)
            i = n if end < 0 else end
        elif text.startswith('((', i) or text.startswith('$((', i):
            return None
        elif text.startswith('$(', i):
            stack.append(')')
            out.append('$(')
            i += 2
        elif ch == '(':
            stack.append(')')
            out.append(ch)
            i += 1
        elif ch == ')' or ch == '`':
            if top == ch:
                stack.pop()
            elif ch == '`':
                stack.append('`')
            out.append(ch)
            i += 1
        elif text.startswith('<<<', i):
            out.append('<<<')
            i += 3
        elif text.startswith('<<', i):
            j = i + 2 + (text[i + 2:i + 3] == '-')
            while j < n and text[j] in ' \t':
                j += 1
            word, quoted = '', False
            while j < n and text[j] not in ' \t\n;&|()<>':
                if text[j] in '\'"':
                    end = text.find(text[j], j + 1)
                    if end < 0:
                        return None
                    word, quoted, j = word + text[j + 1:end], True, end + 1
                elif text[j] == '\\':
                    word, quoted, j = word + text[j + 1:j + 2], True, j + 2
                else:
                    word, j = word + text[j], j + 1
            if not word or '$' in word or '`' in word or top == '`':
                return None
            pending.append((word, text[i + 2:i + 3] == '-', quoted))
            out.append(text[i:j])
            i = j
        elif ch == '\n':
            out.append('\n')
            i += 1
            for word, strip_tabs, quoted in pending:
                body = []
                while i < n:
                    end = text.find('\n', i)
                    line = text[i:n if end < 0 else end]
                    i = n if end < 0 else end + 1
                    if (line.lstrip('\t') if strip_tabs else line) == word:
                        break
                    if not quoted and line.endswith('\\'):
                        return None  # a continued line in an unquoted body: the terminator may hide in it
                    body.append(line)
                heredocs.append(('\n'.join(body), quoted))
            pending = []
        else:
            out.append(ch)
            i += 1
    if any(t in ("'", '"') for t in stack):
        return None
    return ''.join(out), heredocs


def _logical_lines(text):
    """`text` (already scanned: no comments, heredoc bodies or substitutions) split at the newlines outside quotes,
    so a quoted note may span lines."""
    lines, cur, quote, i, n = [], [], None, 0, len(text)
    while i < n:
        ch = text[i]
        if ch == '\\' and quote != "'" and i + 1 < n:
            cur.append(text[i:i + 2])
            i += 2
            continue
        if quote:
            if ch == quote:
                quote = None
        elif ch in '\'"':
            quote = ch
        elif ch == '\n':
            lines.append(''.join(cur))
            cur = []
            i += 1
            continue
        cur.append(ch)
        i += 1
    lines.append(''.join(cur))
    return lines


def _leader_tokens(line):
    """Words and operators of one line; `#` is never a comment here (the scan already removed real comments)."""
    try:
        lexer = shlex.shlex(line, posix=True, punctuation_chars=';&|()<>')
        lexer.whitespace_split = True
        lexer.commenters = ''
        return list(lexer)
    except ValueError:
        return None


def _parse_leader_line(tokens):
    """([words of each simple command], [redirect targets]) of one line, or None when it cannot be read."""
    cmds, cur, targets, i, n = [], [], [], 0, len(tokens)
    while i < n:
        tok = tokens[i]
        if not (tok and set(tok) <= PUNCT):
            cur.append(tok)
            i += 1
            continue
        pieces = REDIR_PIECES.findall(tok)
        if ''.join(pieces) != tok:
            return None
        consumed = False
        for k, piece in enumerate(pieces):
            last = k == len(pieces) - 1
            if '>' in piece or piece in ('<', '<<', '<<-', '<<<', '<&'):
                if not last:
                    if pieces[k + 1] == '(':
                        continue  # `<(…)` / `>(…)`: the command inside is read as its own command
                    return None
                nxt = tokens[i + 1] if i + 1 < n else None
                if nxt is None or (nxt and set(nxt) <= PUNCT):
                    return None
                if '>' in piece and not (piece.endswith('&') and re.fullmatch(r"\d+-?|-", nxt)):
                    targets.append(nxt)
                consumed = True
            else:
                if cur:
                    cmds.append(cur)
                cur = []
        i += 2 if consumed else 1
    if cur:
        cmds.append(cur)
    return cmds, targets


def _team_var_trusted(name, command, want=None):
    """True when `$name` in the command is not rebound by it: every bare `name` is a `name=value` assignment and,
    with `want`, its value resolves to `want`."""
    for match in re.finditer(r"(?<![\w${])" + name + r"(?!\w)", command):
        value = re.match(r"=(\"[^\"]*\"|'[^']*'|[^\s;&|()]*)", command[match.end():])
        if not value:
            return False
        if want is not None and os.path.realpath(value.group(1).strip("'\"")) != os.path.realpath(want):
            return False
    return True


def _team_script(word, command):
    """True for a script of this vr-team copy's TEAM_BIN, named as `$TEAM_BIN/<name>` or by its real path."""
    match = re.fullmatch(r"\$(?:\{TEAM_BIN\}|TEAM_BIN)/([\w.-]+)", word)
    if match:
        return os.path.isfile(os.path.join(TEAM_BIN, match.group(1))) and _team_var_trusted('TEAM_BIN', command, TEAM_BIN)
    if LITERAL_BAD.search(word) or not os.path.isabs(word):
        return False
    return os.path.dirname(os.path.realpath(word)) == os.path.realpath(TEAM_BIN) and os.path.isfile(word)


def _short_flags(args, allowed):
    """True when every option is `--` or a cluster of `allowed` letters."""
    for a in args:
        if a == '--':
            return True
        if a.startswith('-') and a != '-' and (a.startswith('--') or set(a[1:]) - set(allowed)):
            return False
    return True


def _operands(args):
    out, opts = [], True
    for a in args:
        if opts and a == '--':
            opts = False
        elif opts and a.startswith('-') and a != '-':
            continue
        else:
            out.append(a)
    return out


def _sed_script_ok(script):
    """A sed script that only prints, deletes or substitutes: addresses (line, `$`, /re/ or \\cREc, a range, `!`)
    and the commands p d q Q = n N P D g G h H x l { } and s / y with any delimiter and flags from gpiIM0-9."""
    s, i, n = script, 0, len(script)

    def regex_end(j, delim):
        while j < n and s[j] != delim:
            if s[j] == '\n':
                return -1
            j += 2 if s[j] == '\\' else 1
        return j if j < n else -1
    while True:
        while i < n and s[i] in ' \t\n;':
            i += 1
        if i >= n:
            return True
        for part in range(2):
            if s[i:i + 1].isdigit():
                while i < n and (s[i].isdigit() or s[i] == '~'):
                    i += 1
            elif s[i:i + 1] == '$':
                i += 1
            elif s[i:i + 1] in ('/', '\\'):
                delim = '/' if s[i] == '/' else s[i + 1:i + 2]
                start = i + 1 if s[i] == '/' else i + 2
                if not delim or delim in '\n\\':
                    return False
                end = regex_end(start, delim)
                if end < 0:
                    return False
                i = end + 1
                while i < n and s[i] in 'IM':
                    i += 1
            else:
                break
            if part == 0 and s[i:i + 1] == ',':
                i += 1
                continue
            break
        while i < n and s[i] in ' \t!':
            i += 1
        if i >= n:
            return False
        cmd = s[i]
        if cmd in 'pdqQ=nNPDgGhHxl{}':
            i += 1
            while cmd in 'qQ' and i < n and s[i].isdigit():
                i += 1
        elif cmd in 'sy':
            delim = s[i + 1:i + 2]
            if not delim or delim in '\n\\ \t':
                return False
            j = i + 2
            for _ in range(2):
                j = regex_end(j, delim)
                if j < 0:
                    return False
                j += 1
            while cmd == 's' and j < n and s[j] in 'gpiIM0123456789':
                j += 1
            i = j
        else:
            return False
        while i < n and s[i] in ' \t':
            i += 1
        if i < n and s[i] not in ';\n}':
            return False


def _awk_ok(args):
    """awk with only -F / -v options and a script that neither redirects, pipes, runs nor loads anything."""
    scripts, i = [], 0
    while i < len(args):
        a = args[i]
        if a in ('-F', '-v', '-e', '--source'):
            if i + 1 >= len(args):
                return False
            if a in ('-e', '--source'):
                scripts.append(args[i + 1])
            i += 2
            continue
        if a.startswith('--source='):
            scripts.append(a.split('=', 1)[1])
        elif a.startswith(('-F', '-v')) and len(a) > 2:
            pass
        elif a == '--':
            if not scripts and i + 1 < len(args):
                scripts.append(args[i + 1])
            break
        elif a.startswith('-'):
            return False
        elif not scripts:
            scripts.append(a)
        i += 1
    return bool(scripts) and not any(re.search(r"[>|]|\bsystem\b|\bgetline\b|\bclose\b|\bfflush\b|@", s) for s in scripts)


def _read_ok(base, args):
    """A read program used without its options that write files or run programs."""
    if any(a.startswith('--output') for a in args):
        return False
    if base == 'sort':
        return not any(re.fullmatch(r"-[A-Za-z]*o.*", a) or a.startswith(('--output', '--compress-program')) for a in args)
    if base == 'uniq':
        return len(_operands(args)) <= 1
    if base == 'find':
        return not any(a in ('-exec', '-execdir', '-ok', '-okdir', '-delete', '-fprint', '-fprint0', '-fprintf', '-fls')
                       for a in args)
    if base == 'sed':
        parsed = _sed_scripts(args)
        return bool(parsed) and not parsed[2] and all(_sed_script_ok(s) for s in parsed[0])
    if base == 'awk':
        return _awk_ok(args)
    if base == 'rg':
        return not any(a.startswith('--pre') and not a.startswith('--pre-glob') for a in args)
    if base == 'printf':
        return not any(a == '-v' or a.startswith('-v') and len(a) > 2 for a in args[:1])
    if base == 'date':
        return not any(a in ('-s', '--set') or a.startswith('--set=') for a in args)
    if base == 'tree':
        return not any(a.startswith('-o') for a in args)
    return True


def _sed_scripts(args):
    """(scripts, files, in_place) of a sed call, or None when a script comes from a file."""
    scripts, files, in_place, i = [], [], False, 0
    while i < len(args):
        a = args[i]
        if a == '--':
            files += args[i + 1:]
            break
        if a in ('-e', '--expression'):
            scripts.append(args[i + 1] if i + 1 < len(args) else '')
            i += 2
            continue
        if a.startswith('--expression='):
            scripts.append(a.split('=', 1)[1])
        elif a.startswith(('-f', '--file')):
            return None
        elif a.startswith('--in-place'):
            in_place = True
        elif a.startswith('-') and not a.startswith('--') and len(a) > 1:
            flags = a[1:]
            if 'i' in flags:
                in_place, flags = True, flags[:flags.find('i')]
            if 'f' in flags:
                return None
            if flags.endswith('e'):
                scripts.append(args[i + 1] if i + 1 < len(args) else '')
                i += 2
                continue
        elif a.startswith('-') and a != '-':
            pass
        else:
            files.append(a)
        i += 1
    if not scripts and files:
        scripts.append(files.pop(0))
    return scripts, files, in_place


def _git_ok(words, ctx):
    """Git with a read verb, or with an explicit `-C <dir>` one of the verbs the leader needs."""
    i, cdir = 1, None
    while i < len(words) and words[i].startswith('-'):
        if words[i] == '-C' and cdir is None and i + 1 < len(words):
            cdir, i = words[i + 1], i + 2
        elif words[i] in GIT_GLOBAL_FLAGS:
            i += 1
        else:
            return False
    if i >= len(words) or (cdir is not None and (not cdir or LITERAL_BAD.search(cdir))):
        return False
    verb, rest = words[i], words[i + 1:]
    if any(GIT_RUN_OPTIONS.match(a) for a in rest):
        return False
    if verb in GIT_READ_VERBS:
        return True
    if verb == 'branch' and all(a in ('-a', '-r', '-v', '-vv', '--list', '--show-current', '--all', '--remotes')
                                or a.startswith(('--contains', '--merged', '--no-merged', '--format', '--sort'))
                                for a in rest):
        return True
    if (verb == 'tag' and all(a in ('-l', '--list', '-n') for a in rest)) or (
            verb == 'stash' and rest[:1] in (['list'], ['show'])) or (
            verb == 'worktree' and rest[:1] == ['list']) or (
            verb == 'remote' and (not rest or rest[0] in ('-v', 'get-url', 'show'))) or (
            verb == 'config' and (rest[:1] and rest[0] in ('--get', '--get-all', '--get-regexp', '--list', '-l')
                                  or (len(rest) == 1 and not rest[0].startswith('-')))) or (
            verb == 'reflog' and (not rest or rest[0] == 'show')):
        return True
    if cdir is None or verb not in GIT_C_VERBS:
        return False
    base = cdir if os.path.isabs(cdir) else os.path.join(ctx['cwd'], cdir)
    if verb == 'branch':
        return not any(a in ('-D', '-f', '--force', '-M', '-C') or re.fullmatch(r"-[a-zA-Z]*[DfMC][a-zA-Z]*", a)
                       for a in rest)
    if verb == 'config':
        args = rest[1:] if rest[:1] == ['--local'] else rest
        return len(args) == 2 and bool(GIT_CONFIG_SET.fullmatch(args[0]))
    if verb == 'submodule':
        return rest[:1] == ['update'] and '--init' in rest and all(
            a in ('--init', '--recursive', '--') or not a.startswith('-') for a in rest[1:])
    if verb == 'restore':
        return ('--staged' in rest or '-S' in rest) and all(
            a in ('--staged', '-S', '--pathspec-file-nul', '--') or a.startswith('--pathspec-from-file=')
            or not a.startswith('-') for a in rest)
    if verb == 'worktree':
        if not rest or rest[0] not in ('add', 'remove', 'prune', 'list'):
            return False
        args, paths, j = rest[1:], [], 0
        while j < len(args):
            if args[j] in ('-f', '--force') or re.fullmatch(r"-[a-zA-Z]*f[a-zA-Z]*", args[j]):
                return False
            if args[j] in ('-b', '-B', '--reason'):
                j += 2
                continue
            if not args[j].startswith('-'):
                paths.append(args[j])
            j += 1
        if rest[0] in ('add', 'remove'):
            if not paths:
                return False
            ctx['targets'].append((paths[0], base, 'worktree'))
    return True


def _gh_ok(args):
    if args[:2] == ['auth', 'status'] or (args[:1] in (['pr'], ['run']) and args[1:2] and args[1] in (
            'view', 'list', 'checks', 'diff', 'status')) or args[:2] == ['repo', 'view']:
        return True
    if args[:1] == ['api']:
        for j, a in enumerate(args):
            if a in ('-f', '-F', '--field', '--raw-field', '--input') or a.startswith(('--field=', '--raw-field=', '--input=')):
                return False
            if a in ('-X', '--method') and (j + 1 >= len(args) or args[j + 1].upper() != 'GET'):
                return False
            if a.startswith(('--method=', '-X')) and a not in ('-X', '--method') and not a.upper().endswith('GET'):
                return False
        return True
    return False


def _assign_ok(word, ctx):
    """A `NAME=value` the leader may set: listed names; a cargo target dir only as a target* folder of the run root,
    of a worktree or of a scratch dir; run-heavy settings only as numbers."""
    if not ASSIGN_OK.match(word):
        return False
    name, value = word.split('=', 1)
    if name.startswith('AI_DEV_TEAM_'):
        return value.isdigit()
    if name == 'CARGO_TARGET_DIR':
        if not value or LITERAL_BAD.search(value) or '..' in value.split('/'):
            return False
        path = os.path.normpath(value if os.path.isabs(value) else os.path.join(ctx['cwd'], value))
        if not os.path.basename(path).startswith('target'):
            return False
        rel = _root_rel(path, ctx['root'])
        if rel is not None:
            return '/' not in rel or bool(re.fullmatch(r"\.claude/worktrees/[^/]+/target[^/]*", rel))
        return _scratch_rel(path) is not None
    return True


def _ln_ok(args, ctx):
    """`ln -s <root>/<path> <worktree>/<path>`: the read-only link of a submodule checkout into a worktree."""
    if not _short_flags(args, 'snvfT') or 's' not in ''.join(a[1:] for a in args if a.startswith('-') and a != '--'):
        return False
    ops = _operands(args)
    if len(ops) != 2 or any(LITERAL_BAD.search(o) or '..' in o.split('/') for o in ops):
        return False
    target, link = ops[0], os.path.normpath(os.path.join(ctx['cwd'], ops[1]))
    target_rel, link_rel = _root_rel(target, ctx['root']) if os.path.isabs(target) else None, _root_rel(link, ctx['root'])
    if not target_rel or not link_rel or target_rel.split('/')[0] in ('.claude', '.vr-team', '.git'):
        return False
    match = re.fullmatch(r"(\.claude/worktrees/[^/]+)/(.+)", link_rel)
    if not match or match.group(2) != target_rel or os.path.lexists(link):
        return False
    if not os.path.isdir(target) or not os.path.exists(os.path.join(target, '.git')):
        return False
    return _no_link(ctx['root'], os.path.dirname(link_rel)) if '/' in link_rel else False


def _leader_cmd_ok(words, ctx, nested=False):
    """One simple command: allowed program and options; its write targets go to ctx['targets']."""
    i = 0
    while i < len(words) and (words[i] in LEADER_KEYWORDS or re.match(r"[A-Za-z_]\w*=", words[i])):
        if words[i] not in LEADER_KEYWORDS and not _assign_ok(words[i], ctx):
            return False
        i += 1
    words = words[i:]
    if not words or (len(words) == 1 and words[0] in LEADER_ENDS):
        return True
    prog, args = words[0], words[1:]
    if prog == 'for' and not nested:
        return len(args) >= 2 and args[1] == 'in' and re.fullmatch(r"[a-z_]\w*", args[0]) is not None
    if _team_script(prog, ctx['command']):
        if os.path.basename(prog) == 'run-heavy.sh' and args and args != ['--status']:
            return _runner_ok(args, ctx)
        return True
    if prog in SCRIPT_RUNNERS and args and _team_script(args[0], ctx['command']):
        return True
    if prog in READ_PROGRAMS and not (prog == 'sed' and not nested and (_sed_scripts(args) or (0, 0, 0))[2]):
        return _read_ok(prog, args)
    if LITERAL_BAD.search(prog) or '/' in prog or '=' in prog or nested:
        return False
    if prog == 'git':
        return _git_ok(words, ctx)
    if prog == 'gh':
        return _gh_ok(args)
    if prog == 'cd':
        ctx['cd'] = True
        return len(args) <= 1
    if prog == 'export':
        return all(_assign_ok(a, ctx) for a in args)
    if prog == 'command':
        return bool(args) and args[0] in ('-v', '-V')
    if prog == 'ln':
        return _ln_ok(args, ctx)
    if prog == 'xargs':
        j = 0
        while j < len(args) and args[j].startswith('-'):
            j += 2 if args[j] in ('-I', '-n', '-L', '-P', '-d', '-a', '-E', '-s') else 1
        return j < len(args) and _leader_cmd_ok(args[j:], ctx, nested=True)
    if prog == 'sed':
        parsed = _sed_scripts(args)
        if not parsed or not parsed[2] or not parsed[1] or not all(_sed_script_ok(s) for s in parsed[0]):
            return False
        ctx['targets'] += [(f, ctx['cwd'], 'write') for f in parsed[1]]
        return True
    if prog in TARGET_PROGRAMS:
        flags, kind = TARGET_PROGRAMS[prog]
        if not _short_flags(args, flags):
            return False
        ops = _operands(args)
        if prog == 'cp':
            if len(ops) < 2:
                return False
            ops = ops[-1:]
        if not ops and prog != 'tee':
            return False
        ctx['targets'] += [(t, ctx['cwd'], kind) for t in ops]
        return True
    return False


def _profile_commands(root):
    """The commands of the project profile's Commands table, without a leading `$TEAM_BIN/run-heavy.sh`."""
    try:
        with open(os.path.join(root, '.vr-team', 'project-profile.md'), encoding='utf-8') as fh:
            text = fh.read()
    except OSError:
        return []
    section = re.search(r"^## Commands\s*$(.*?)(?=^## |\Z)", text, re.S | re.M)
    out = []
    for span in re.findall(r"`([^`\n]+)`", section.group(1) if section else ''):
        span = re.sub(r"^\$\{?TEAM_BIN\}?/run-heavy\.sh\s+", '', span.strip())
        try:
            tokens = shlex.split(span, comments=False)
        except ValueError:
            continue
        if tokens and not any(re.search(r"[;&|]", t) for t in tokens):
            out.append(tokens)
    return out


def _profile_match(pattern, words):
    if len(pattern) != len(words):
        return False
    for want, got in zip(pattern, words):
        regex = ''.join('[^/\\s]+' if re.fullmatch(r"<[^<>]+>", part) else re.escape(part)
                        for part in re.split(r"(<[^<>]+>)", want) if part)
        if not re.fullmatch(regex, got):
            return False
    return True


def _runner_ok(args, ctx):
    """What run-heavy.sh runs: `cargo <build|test|check|clippy|…>` (no --fix, fmt only with --check, no paths), or a
    command of the profile's Commands table that names no team, worktree-config or scratch path and runs no inline
    code. A script the leader could have written (anything under .vr-team/, .claude/ or scratch) never runs."""
    i = 0
    while i < len(args) and re.match(r"[A-Za-z_]\w*=", args[i]):
        if not _assign_ok(args[i], ctx):
            return False
        i += 1
    rest = args[i:]
    if not rest or any(LITERAL_BAD.search(a) for a in rest):
        return False
    if rest[0] == 'cargo':
        sub = [a for a in rest[1:] if not a.startswith('+')][:1]
        if not sub or sub[0] not in CARGO_SUBCOMMANDS or (sub[0] == 'fmt' and '--check' not in rest):
            return False
        return not any(CARGO_DENIED.match(a) or '/' in a for a in rest[1:])
    if rest[0] in ('sh', 'bash', 'zsh', 'dash', 'eval', 'env', 'exec', 'npx', 'bunx') or (
            rest[0] in SCRIPT_RUNNERS and (len(rest) < 2 or rest[1].startswith('-'))):
        return False
    for a in rest:
        path = os.path.normpath(os.path.join(ctx['cwd'], a.split('=', 1)[-1]))
        if '..' in a.split('/') or '.vr-team' in a or '.claude' in a or (
                _root_rel(path, ctx['root']) is None and _scratch_rel(path) is not None):
            return False
    return any(_profile_match(p, rest) for p in _profile_commands(ctx['root']))


def _root_rel(path, root):
    """`path` relative to the run root (either spelling of the root), else None."""
    for top in (root, os.path.realpath(root)):
        if inside(path, top):
            return os.path.relpath(path, top)
    return None


def _scratch_rel(path):
    """(scratch root, relative path) for a path strictly inside a scratch dir, else None."""
    for top in _scratch_roots() | {'/tmp'}:
        if inside(path, top) and path != top:
            return top, os.path.relpath(path, top)
    return None


def _git_ignored(worktree, path):
    try:
        return subprocess.run(['git', '-C', worktree, 'check-ignore', '-q', path], stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL, timeout=10).returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def _target_ok(target, base, kind, root):
    """A literal path (no variable, glob, brace list, `~` or `..`) with no link in any part, by kind:
    write / mkdir / rm: a team file (`.vr-team/**`, a worktree's `.vr-team/**`);
    mkdir / rm: also inside a scratch dir; rm: also a git-ignored target / target-* / dist / build folder of a
    worktree; worktree: `.claude/worktrees/<name>` or inside a scratch dir. /dev/null and friends pass a write."""
    if kind == 'write' and target in ('/dev/null', '/dev/stdout', '/dev/stderr'):
        return True
    if not target or LITERAL_BAD.search(target):
        return False
    path = target if os.path.isabs(target) else os.path.join(base, target)
    if '..' in path.split('/'):
        return False
    path = os.path.normpath(path)
    rel = _root_rel(path, root)
    if rel is not None:
        top = root if inside(path, root) else os.path.realpath(root)
        if not _no_link(top, rel):
            return False
        if kind == 'worktree':
            return bool(WORKTREE_PATH.fullmatch(rel))
        if TEAM_FILE.fullmatch(rel):
            return True
        build = BUILD_DIR.fullmatch(rel) if kind == 'rm' else None
        return bool(build) and _git_ignored(os.path.join(top, build.group('wt')), path)
    scratch = _scratch_rel(path)
    return kind in ('rm', 'mkdir', 'worktree') and scratch is not None and _no_link(*scratch)


def _no_link(top, rel):
    cur = top
    for part in rel.split(os.sep):
        cur = os.path.join(cur, part)
        if os.path.islink(cur):
            return False
    return True


def _leader_ok(command, ctx, depth=0):
    if depth > 6:
        return False
    scanned = _shell_scan(command)
    if scanned is None:
        return False
    text, heredocs = scanned
    flat, bodies = _split_substitutions(text)
    for body, quoted in heredocs:
        if not quoted:
            bodies += _split_substitutions(body)[1]  # an unquoted heredoc body still runs its substitutions
    # `x=$(…)` stays one assignment word; `x= $(…)` (a blank in the source) is an empty x before a command
    flat = re.sub(r"(?<=\S) __SUBST__ ", '__SUBST__', flat)
    if not all(_leader_ok(b, ctx, depth + 1) for b in bodies):
        return False
    for line in _logical_lines(flat):
        if not line.strip():
            continue
        # a file descriptor number before a redirect (`2>/dev/null`) is not an argument
        tokens = _leader_tokens(re.sub(r"(?:(?<=[\s;&|(])|^)\d+(?=[<>])", '', line))
        parsed = _parse_leader_line(tokens) if tokens is not None else None
        if parsed is None:
            return False
        cmds, targets = parsed
        ctx['targets'] += [(t, ctx['cwd'], 'write') for t in targets]
        if not all(_leader_cmd_ok(words, ctx) for words in cmds):
            return False
    return True


def bash_denied(data, root=None):
    """A leader Bash command outside the allowlist above, or one that writes anywhere but a literal team file
    (see _target_ok); a `cd` anywhere in a command that writes."""
    command = (data.get('tool_input') or {}).get('command') or ''
    root = os.path.abspath(root or find_root(data.get('cwd')) or data.get('cwd') or os.getcwd())
    ctx = {'command': command, 'cwd': os.path.abspath(data.get('cwd') or root), 'root': root, 'targets': [],
           'cd': False}
    if not _leader_ok(command, ctx):
        return True
    if ctx['cd'] and ctx['targets']:
        return True
    return not all(_target_ok(t, base, kind, root) for t, base, kind in ctx['targets'])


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
SCRATCH_PATH = re.compile(r"\.vr-team/|\.vr-team['\"]|TEAM_WS|TEAM_STATE|['\"/]tmp/|^['\"]?/tmp/")
WRITE_REASON = (
    "vr-team guard (COST-8): an inline node or python script that writes project files, or `sed -i` over several "
    "project files, is not allowed. Use the Edit tool (all changes to one file in one pass), `perl -pi -e` for one "
    "substitution across many files, or `git apply` with a unified diff; `sed -i` on one file, or on files under /tmp/ "
    "(the session scratchpad) or a qa-artifacts/ folder, stays allowed; a script only for real logic, saved as a file "
    "under $TEAM_WS. Inline scripts may write only under .vr-team/, $TEAM_WS, $TEAM_STATE or /tmp/.")
# Where a fanned-out `sed -i` may write: scratch, not project files (the scratchpad lives under /tmp).
QA_ARTIFACTS = re.compile(r"(?:\A|/)\.vr-team/workspace/qa-artifacts(?:/|\Z)")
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
SHELL_LEAD = ('do', 'then', 'else', 'elif', 'if', 'while', 'until', '!', '{', 'time', 'nohup')
# Programs that run the next word as the command, with their options that take a value.
WRAPPERS = {'env': ('-u', '-C', '--unset', '--chdir'), 'command': (), 'exec': ('-a',), 'busybox': (), 'setsid': (),
            'sudo': ('-u', '-g', '-C', '-D', '-h', '-p', '-r', '-t', '-U', '--user', '--group'), 'doas': ('-u', '-C'),
            'nice': ('-n', '--adjustment'), 'timeout': ('-s', '-k', '--signal', '--kill-after'),
            'ionice': ('-c', '-n', '-p'), 'stdbuf': ('-i', '-o', '-e')}


def _command_at(tokens):
    """Index of the program word of one simple command, past `VAR=x`, shell keywords and wrappers such as `env`,
    `sudo`, `nice`, `timeout <time>` (any path) with their options; -1 when it cannot be read (`env -S`, whose
    program sits inside one string)."""
    i = 0
    while i < len(tokens):
        tok, base = tokens[i], os.path.basename(tokens[i])
        if tok in SHELL_LEAD or re.fullmatch(r"[A-Za-z_]\w*=\S*", tok):
            i += 1
        elif base in WRAPPERS:
            i += 1
            while i < len(tokens) and tokens[i].startswith('-') and tokens[i] != '-':
                if base == 'env' and (tokens[i] in ('-S', '--split-string') or tokens[i].startswith(('-S', '--split-string='))):
                    return -1
                i += 2 if tokens[i] in WRAPPERS[base] else 1
            if base == 'timeout' and i < len(tokens):
                i += 1  # the duration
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


def _is_sep(tok):
    """A token that ends one item of a command list: `;`, `&&`, `||`, `&` (a pipe or a redirect does not)."""
    return bool(tok) and set(tok) <= PUNCT and ('||' in tok or (bool(set(tok) & set(';&')) and not set(tok) & set('<>')))


def _units(tokens):
    """The items of one line's command list; a for / while / until loop up to its `done` stays one item."""
    units, cur, depth, prev = [], [], 0, None
    for tok in tokens:
        at_cmd = prev is None or _is_sep(prev) or prev in ('|', '(', ')', '{', 'do', 'then', 'else', '!')
        if at_cmd and tok in ('for', 'while', 'until', 'select'):
            depth += 1
        elif at_cmd and tok == 'done' and depth:
            depth -= 1
        if depth == 0 and _is_sep(tok):
            if cur:
                units.append(cur)
            cur = []
        else:
            cur.append(tok)
        prev = tok
    if cur:
        units.append(cur)
    return units


def _segments(tokens):
    """The simple commands of a token list, split at every operator; a redirect's file descriptor is dropped."""
    out, seg = [], []
    for tok in tokens + [';']:
        if tok and set(tok) <= PUNCT:
            if seg and seg[-1].isdigit() and set(tok) & set('<>'):
                seg.pop()  # the file descriptor of a redirect such as 2>/dev/null
            if seg:
                out.append(seg)
            seg = []
        else:
            seg.append(tok)
    return out


def _sed_call(seg):
    """('sed', files, at) for an in-place sed (behind any wrapper), ('unknown', None, -1) when the program cannot be
    read and the words name sed, else ('none', None, at)."""
    at = _command_at(seg)
    if at < 0:
        return ('unknown' if any(re.search(r"\bsed\b", t) for t in seg) else 'none'), None, at
    if at < len(seg) and os.path.basename(seg[at]) == 'sed':
        files = _sed_files(seg[at + 1:])
        if files is not None:
            return 'sed', files, at
    return 'none', None, at


def _fans_out(files):
    return len(files) >= 2 or any('__SUBST__' in f or re.search(r"[*?\[]", f) for f in files)


def _find_sed_denied(words, line):
    """A find whose -exec runs an in-place sed (or a shell holding one) outside scratch: every find root (none means
    `.`) and every sed file word other than `{}` must be scratch."""
    roots = []
    for tok in words[1:]:
        if tok.startswith(('-', '(', '!')):
            break
        roots.append(tok)
    scratch_roots = bool(roots) and all(_sed_scratch(r, line) for r in roots)
    for i, tok in enumerate(words):
        if tok not in ('-exec', '-execdir', '-ok', '-okdir'):
            continue
        sub = []
        for t in words[i + 1:]:
            if t in ('+', ';', '\\;'):
                break
            sub.append(t)
        kind, files, at = _sed_call(sub)
        shell = 0 <= at < len(sub) and os.path.basename(sub[at]) in ('sh', 'bash', 'dash', 'zsh', 'ksh') and any(
            re.search(r"\bsed\b", t) for t in sub[at + 1:])
        if kind == 'unknown' or ((kind == 'sed' or shell) and not scratch_roots):
            return True
        if kind == 'sed' and not all(f == '{}' or _sed_scratch(f, line) for f in files):
            return True
        if shell and any(sed_fanout_denied(t) for t in sub[at + 1:] if re.search(r"\s", t)):
            return True
    return False


def _unit_sed_denied(unit, line):
    """One command-list item: a `for` loop's variable is scratch only when its whole list is; `{}` only inside its
    own find -exec; xargs feeding an in-place sed never counts as scratch (its files cannot be read)."""
    loop_var, loop_scratch = None, False
    if len(unit) > 1 and unit[0] == 'for':
        loop_var = unit[1]
        roots = _upto_end(unit, 3, ('do',)) if len(unit) > 2 and unit[2] == 'in' else []
        loop_scratch = bool(roots) and all(_sed_scratch(r, line) for r in roots)
    for seg in _segments(unit):
        kind, files, at = _sed_call(seg)
        if kind == 'unknown':
            return True
        if kind == 'sed':
            from_loop = [f for f in files if loop_var and re.search(r"\$\{?%s\b" % re.escape(loop_var), f)]
            if from_loop and not loop_scratch:
                return True
            if _fans_out(files) and not all(f in from_loop or _sed_scratch(f, line) for f in files):
                return True
        base = os.path.basename(seg[at]) if 0 <= at < len(seg) else ''
        if base == 'find' and _find_sed_denied(seg[at:], line):
            return True
        if base == 'xargs':
            rest = seg[at + 1:]
            if any(os.path.basename(t) == 'sed' and _sed_files(rest[j + 1:]) is not None for j, t in enumerate(rest)):
                return True
            if any(re.search(r"\bsed\b.*\s(-[A-Za-z]*i|--in-place)", t) for t in rest if re.search(r"\s", t)):
                return True  # xargs sh -c 'sed -i …'
        if base in ('sh', 'bash', 'dash', 'zsh', 'ksh', 'eval') and any(
                sed_fanout_denied(t) for t in seg[at + 1:] if re.search(r"\s", t)):
            return True
    return False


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
    under /tmp/ (the scratchpad) or a qa-artifacts/ folder are scratch, not project files, and stay allowed. Every
    item of a command list is checked on its own (a loop or find next to another one included)."""
    for line in command.split('\n'):
        if not re.search(r"\bsed\b", re.sub(r"[\\'\"]", '', line)):  # `s\ed` and `'s'ed` still name sed
            continue
        line = re.sub(r"\$\([^()]*\)|`[^`]*`", ' __SUBST__ ', line)
        tokens = _line_tokens(line)
        if tokens is None:
            if re.search(r"\bsed\b[^\n]*\s(-[A-Za-z]*i|--in-place)", line):
                return True  # an in-place sed on a line that cannot be read
            continue
        if any(_unit_sed_denied(unit, line) for unit in _units(tokens)):
            return True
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
    return inside(target, root) and os.path.relpath(target, root).split(os.sep, 1)[0] != '.vr-team'


MONITOR_WRITE_REASON = (
    "vr-team guard (MON-1, SEC-T18): a monitor writes no `.git` path (refs, HEAD, config, a worktree's `.git` file) "
    "and no `local.md`, by any tool or Bash redirect, tee, cp, mv, ln, dd or in-place sed / perl. Git state moves "
    "only through `$TEAM_BIN/monitor-integrate.sh`; `leader_guard` and `monitor:` are the user's switches.")
GIT_REF_NAMES = ('HEAD', 'ORIG_HEAD', 'FETCH_HEAD', 'MERGE_HEAD', 'packed-refs')


def _git_state_path(target):
    """A path into git's own state: a `.git` component (any glob or brace spelling of it), a `refs/heads|tags|
    remotes` run, or a ref file name such as HEAD; a target that is only a variable cannot be read and counts too."""
    target = target.strip()
    if not target or VAR_WORD.fullmatch(target) or target.startswith('__SUBST__'):
        return True
    parts = [p for p in target.split('/') if p]
    for i, part in enumerate(parts):
        words = _brace_words(part)
        if any(fnmatch.fnmatchcase('.git', w) for w in words):
            return True
        if part == 'refs' and i + 1 < len(parts) and parts[i + 1] in ('heads', 'tags', 'remotes'):
            return True
    return bool(parts) and parts[-1] in GIT_REF_NAMES


def _monitor_state():
    """The folder monitor-integrate.sh keeps its worktrees in (same default as the script)."""
    state = os.environ.get('XDG_STATE_HOME') or os.path.join(os.path.expanduser('~'), '.local', 'state')
    return os.path.join(state, 'ai-dev-team', 'monitor')


def _in_own_worktree(target):
    """D107: a monitor writes only inside a `<state>/ai-dev-team/monitor/wt-*` worktree, named directly. The path
    must resolve there, and no part of it below the state folder may be a link: a link planted inside the worktree
    (or anywhere the path passes) could point at local.md or a ref."""
    state = os.path.normpath(_monitor_state())
    real_state = os.path.realpath(state)
    path = os.path.normpath(target)
    for base in (state, real_state):
        if path.startswith(base + os.sep):
            rest = path[len(base) + 1:].split(os.sep)
            break
    else:
        return False
    if not rest[0].startswith('wt-') or len(rest) < 2:
        return False
    current = real_state
    for part in rest:
        current = os.path.join(current, part)
        if os.path.islink(current):
            return False
    real = os.path.realpath(path)
    return real.startswith(os.path.join(real_state, rest[0]) + os.sep)


def _monitor_agent(data, active):
    """A monitor agent the monitor checks cover. Where the guard is not active (no run root found, or the user
    turned it off) only this plugin's own monitor counts, so the old plugin's monitor is left alone (SEC-T13)."""
    kind = str(data.get('agent_type') or '')
    return bool(data.get('agent_id')) and (kind == 'vr-team:monitor' or (active and kind.endswith('monitor')))


def monitor_denied(data):
    """The reason a monitor's call is refused, else None: git other than to read (D105), or a write into a `.git`
    path or a local.md. Needs no run root; an error inside the check refuses the call."""
    tool = data.get('tool_name')
    try:
        if tool == 'Bash':
            if monitor_git_denied(data):
                return MONITOR_GIT_REASON
            targets, unread = bash_write_targets((data.get('tool_input') or {}).get('command') or '')
            command = (data.get('tool_input') or {}).get('command') or ''
            if any(_git_state_path(t) or _matches_name(t, 'local.md') for t in targets):
                return MONITOR_WRITE_REASON
            if unread and re.search(r"(?:^|/)\.git\b|local\.md|refs/heads", command):
                return MONITOR_WRITE_REASON
        elif tool in EDIT_TOOLS:
            target = _tool_target(data)
            raw = (data.get('tool_input') or {}).get('file_path') or (data.get('tool_input') or {}).get('notebook_path')
            # a `..` after a link resolves differently for the kernel than for a lexical join: never read
            if '..' in str(raw or '').split('/'):
                return MONITOR_WRITE_REASON
            if not target or not _in_own_worktree(target) or _git_state_path(target) \
                    or os.path.basename(os.path.realpath(target)) == 'local.md':
                return MONITOR_WRITE_REASON
    except Exception:
        return MONITOR_GIT_REASON if tool == 'Bash' else MONITOR_WRITE_REASON
    return None


MONITOR_GIT_REASON = (
    "vr-team guard (MON-5, SEC-T18, D105): a monitor runs git only to read — status, log, show, diff, rev-parse, "
    "ls-files, cat-file, merge-base, for-each-ref, rev-list, ls-tree, show-ref, blame, describe, shortlog, `branch` / "
    "`tag` in listing form, `worktree list`, `config --get` — as a plain `git` with at most `-C <dir>`, `--no-pager` "
    "or `-P`. Every git write (start, land, drop) goes through `$TEAM_BIN/monitor-integrate.sh`, which owns the "
    "team-rules worktree and its checks. GIT_* variables, -c and other global options, a git word or verb taken from "
    "a variable, a substitution or a quoting trick, and a shell or interpreter fed a git command are refused. Report "
    "a failed landing (exit 3/4/5) to the leader instead of finishing it by hand.")
# D105: an allowlist, because every deny list of git writes had another spelling that moved the main branch.
GIT_READS = frozenset(('status', 'log', 'show', 'diff', 'rev-parse', 'ls-files', 'cat-file', 'merge-base',
                       'for-each-ref', 'rev-list', 'ls-tree', 'show-ref', 'blame', 'describe', 'shortlog'))
BRANCH_LIST = frozenset(('--list', '--all', '--remotes', '--verbose', '--show-current', '--merged', '--no-merged',
                         '--contains', '--no-contains', '--points-at', '--format', '--sort', '--color', '--no-color',
                         '--column', '--no-column', '--ignore-case', '--omit-empty', '--abbrev', '--no-abbrev'))
TAG_LIST = frozenset(('--list', '--contains', '--no-contains', '--points-at', '--merged', '--no-merged', '--sort',
                      '--format', '--column', '--no-column', '--ignore-case', '--color', '--omit-empty'))
LIST_VALUE = frozenset(('--merged', '--no-merged', '--contains', '--no-contains', '--points-at', '--format', '--sort'))
CONFIG_GET = frozenset(('--get', '--get-all', '--get-regexp', '--get-urlmatch', '-l', '--list'))
CONFIG_WRITE = frozenset(('--add', '--unset', '--unset-all', '--replace-all', '--rename-section', '--remove-section',
                          '-e', '--edit'))
# A git word: `git`, any path to it, or a `git-<verb>` program; `.git` and `--git-dir` are not.
GIT_NAME = re.compile(r"(?<![\w.-])git(?![\w])")
# Programs whose arguments are only data for the monitor (unless the line pipes into a shell or interpreter).
MONITOR_DATA = DATA_COMMANDS + ('jq', 'head', 'tail', 'wc', 'sort', 'uniq', 'cut', 'tr', 'ls', 'stat', 'date',
                                'basename', 'dirname', 'realpath', 'test', '[', 'true', 'false', ':')
# Programs that run a command or code given as an argument: an argument from a variable cannot be read.
RUNNERS = ('sh', 'bash', 'dash', 'zsh', 'ksh', 'eval', 'source', '.', 'python', 'python3', 'perl', 'node', 'ruby',
           'timeout', 'nice', 'nohup', 'stdbuf', 'ionice', 'setsid', 'sudo', 'doas', 'exec', 'watch', 'flock',
           'chrt', 'taskset', 'parallel', 'ssh', 'su', 'script', 'busybox', 'env', 'command')
VAR_WORD = re.compile(r"\$\{?[\w@*#?!-]+\}?|__SUBST__")
SUBST_HEREDOC = re.compile(r"(?<!<)(<<-?[ \t]*(['\"]?)(\w+)\2)([^\n]*)\n(.*?)^([ \t]*\3[ \t]*)$", re.S | re.M)


def _split_substitutions(text):
    """`text` with each `$(...)` and backtick part replaced by __SUBST__, plus the bodies (the shell runs them).
    Single-quoted text holds no substitution; inside double quotes a `'` is a plain character."""
    bodies, out, j, n, in_dq = [], [], 0, len(text), False
    while j < n:
        ch = text[j]
        if ch == '\\':
            out.append(text[j:j + 2])
            j += 2
        elif ch == '"':
            in_dq = not in_dq
            out.append(ch)
            j += 1
        elif ch == "'" and not in_dq:
            end = text.find("'", j + 1)
            end = n - 1 if end < 0 else end
            out.append(text[j:end + 1])
            j = end + 1
        elif text.startswith('$(', j):
            end = _subst_end(text, j)
            bodies.append(text[j + 2:end])
            out.append(' __SUBST__ ')
            j = end + 1
        elif ch == '`':
            end = text.find('`', j + 1)
            end = n - 1 if end < 0 else end
            bodies.append(text[j + 1:end])
            out.append(' __SUBST__ ')
            j = end + 1
        else:
            out.append(ch)
            j += 1
    return ''.join(out), bodies


def _drop_note_heredocs(command):
    """Drop the body of a heredoc that only `cat` / `tee` store (a note the monitor appends). A body the line runs
    (piped into a shell or interpreter) or an unquoted one holding a substitution stays and is checked."""
    def body(match):
        head = command[command.rfind('\n', 0, match.start()) + 1:match.start()]
        runs = RUNS_TEXT.search(head + match.group(4))
        live = not match.group(2) and ('$(' in match.group(5) or '`' in match.group(5))
        if _command_word(head) not in DATA_SINKS or runs or live:
            return match.group(0)
        return match.group(1) + match.group(4) + '\n' + match.group(6)
    return SUBST_HEREDOC.sub(body, command)


def _unread(tok):
    return '$' in tok or '`' in tok or '__SUBST__' in tok


def _is_integrate(word, command):
    """`$TEAM_BIN/monitor-integrate.sh` (with TEAM_BIN unset on the line or set to this copy) or its real path."""
    if os.path.basename(word) != 'monitor-integrate.sh':
        return False
    real = os.path.realpath(os.path.join(TEAM_BIN, 'monitor-integrate.sh'))
    if re.fullmatch(r"\$\{?TEAM_BIN\}?/monitor-integrate\.sh", word):
        # the value ends at a blank or a shell operator: `TEAM_BIN=X; …`, `TEAM_BIN=X && …`, `TEAM_BIN=X|…`
        values = re.findall(r"(?<![\w$])TEAM_BIN=([^\s;&|()<>]*)", command)
        return all(os.path.realpath(v.strip("'\"") + '/monitor-integrate.sh') == real for v in values)
    return not _unread(word) and os.path.realpath(word) == real


def _listing(rest, allowed, short):
    """`branch` / `tag` arguments that only list: known options, short flags from `short`, and a name pattern only
    with --list / -l or as the value of an option such as --contains."""
    listing = any(t == '--list' or (t.startswith('-') and not t.startswith('--') and 'l' in t) for t in rest)
    i = 0
    while i < len(rest):
        tok = rest[i]
        if tok.startswith('--'):
            name = tok.split('=', 1)[0]
            if name not in allowed:
                return False
            if name in LIST_VALUE and '=' not in tok:
                i += 1
        elif tok.startswith('-') and len(tok) > 1:
            if not (set(tok[1:]) <= set(short) or re.fullmatch(r"-n\d*", tok)):
                return False
        elif not listing:
            return False
        i += 1
    return True


def _git_read_only(args):
    """True when the words after `git` are one read-only call (D105)."""
    i = 0
    while i < len(args) and args[i].startswith('-'):
        if args[i] == '-C' and i + 1 < len(args) and args[i + 1] and not _unread(args[i + 1]):
            i += 2
        elif args[i] in ('--no-pager', '-P'):
            i += 1
        else:
            return False  # -c, --exec-path, --git-dir, --work-tree, -p, an empty -C and every other global option
    if i >= len(args) or _unread(args[i]):
        return False
    verb, rest = args[i], args[i + 1:]
    if any(t.startswith('--output') for t in rest):
        return False  # diff / log / show --output writes a file
    if verb in GIT_READS:
        return True
    if verb == 'branch':
        return _listing(rest, BRANCH_LIST, 'avrli')
    if verb == 'tag':
        return _listing(rest, TAG_LIST, 'li')
    if verb == 'worktree':
        return rest[:1] == ['list'] and set(rest[1:]) <= {'--porcelain', '-v', '--verbose', '-z'}
    if verb == 'config':
        positional = [t for t in rest if not t.startswith('-')]
        return not (set(rest) & CONFIG_WRITE) and (bool(set(rest) & CONFIG_GET) or positional[:1] in (['get'], ['list']))
    return False


def _subcommands(words):
    """The commands a `find -exec` / `xargs` runs, so each is checked as a command of its own."""
    base = os.path.basename(words[0])
    if base == 'find':
        parts, cur, inside = [words[:1]], None, False
        for tok in words[1:]:
            if tok in ('-exec', '-execdir', '-ok', '-okdir'):
                cur, inside = [], True
                parts.append(cur)
            elif inside and tok in ('+', ';', '\\;'):
                inside = False
            elif inside:
                cur.append(tok)
            else:
                parts[0].append(tok)
        return parts
    if base == 'xargs':
        i = 1
        while i < len(words) and words[i].startswith('-'):
            i += 2 if words[i] in ('-I', '-n', '-P', '-L', '-d', '-E', '-s', '-a') else 1
        return [words[:i], words[i:]]
    return None


def _monitor_segment_denied(seg, command, runs, depth):
    """One simple command of a monitor's Bash call."""
    if any(re.match(r"GIT_\w*(=|$)", t) for t in seg):
        return True  # GIT_DIR, GIT_CONFIG_*, GIT_EXEC_PATH … point git elsewhere or change what a verb does
    at = _command_at(seg)
    if at < 0:
        return True  # env -S: the program sits inside one string
    if at >= len(seg):
        return False
    words, base = seg[at:], os.path.basename(seg[at])
    if _is_integrate(words[0], command):
        return False  # its arguments are data (a commit message may name git verbs)
    if base in ('sh', 'bash') and len(words) > 1 and _is_integrate(words[1], command):
        return False
    if '$' in base or '`' in base or '__SUBST__' in base:
        return True  # the program comes from a variable or substitution
    if base in MONITOR_DATA and not runs and not (base == 'rg' and any(t.startswith('--pre') for t in words)):
        # stored or searched text; only a copy of the git program itself counts
        return base in DATA_SINKS and any(GIT_NAME.fullmatch(os.path.basename(t)) for t in words[1:])
    parts = _subcommands(words)
    if parts:
        return any(_monitor_segment_denied(p, command, runs, depth) for p in parts[1:] if p) or \
            _monitor_words_denied(parts[0], command, runs, depth)
    return _monitor_words_denied(words, command, runs, depth)


BRACE = re.compile(r"\{([^{}]*)\}")


def _brace_words(word, limit=64):
    """The words a shell brace expansion makes of `word` (`{a,b}` lists and single-character `{a..c}` ranges)."""
    for match in BRACE.finditer(word):
        body = match.group(1)
        if ',' in body:
            alts = body.split(',')
        elif re.fullmatch(r"(.)\.\.(.)", body) and ord(body[3]) - ord(body[0]) < limit:
            alts = [chr(c) for c in range(ord(body[0]), ord(body[3]) + 1)]
        else:
            continue
        out = []
        for alt in alts:
            out += _brace_words(word[:match.start()] + alt + word[match.end():], limit)
            if len(out) > limit:
                break
        return out[:limit + 1]
    return [word]


def _expanded_git(name, program):
    """True when the shell can turn this word into the git program by brace or glob expansion. A program word
    holding glob or brace syntax is never read (it names whatever file matches); an argument counts only when an
    expansion matches `git` or `git-<verb>` and holds more than wildcards (so `find -name '*'` passes)."""
    words = _brace_words(name)
    globbed = [w for w in words if re.search(r"[*?\[]", w)]
    if program and (len(words) > 1 or globbed):
        return True
    if len(words) > 1 and any(w == 'git' or re.fullmatch(r"git-[a-z-]+", w) for w in words):
        return True
    return any(w.strip('*?') and (fnmatch.fnmatchcase('git', w) or fnmatch.fnmatchcase('git-merge', w)) for w in globbed)


def _monitor_words_denied(words, command, runs, depth):
    base = os.path.basename(words[0])
    if base in RUNNERS and any(VAR_WORD.fullmatch(t) for t in words[1:]):
        return True  # `eval "$x"`, `xargs $g merge`, `bash -c "$x"`: what runs cannot be read
    for i, tok in enumerate(words):
        name = os.path.basename(tok)
        if name == 'git':
            return not _git_read_only(words[i + 1:])
        if _expanded_git(name, program=i == 0):
            return True  # `/usr/bin/gi?`, `g[i]t`, `g{i,x}t`: the shell turns the word into git
        if re.fullmatch(r"git-[a-z-]+", name):
            return True  # a git-<verb> program such as git-merge
        if re.search(r"\s", tok):
            if _monitor_command_denied(tok, depth + 1):
                return True  # code given as an argument: `bash -c '…'`, `perl -e '…'`, `ssh host '…'`
        elif _hidden_git(tok):
            return True  # git hidden in a word: `G=git`, `$'git'`, `["git","merge"]`
    return False


def _hidden_git(tok):
    """True when a word holds git as something the shell or an interpreter can run: a piece of a code string or
    an assignment value (split at every character that is not part of a path) that reads `git`, or a path whose
    last part is `git` / `git-<verb>`. A `git` directory inside a path (`/srv/git/p`, `~/git/p`, `/srv/git-repos/p`,
    `/etc/git.d/x`) is a place, not a program."""
    for part in re.split(r"[^\w./-]+", tok):
        if '/' in part:
            name = part.rstrip('/').rsplit('/', 1)[-1]
            if name == 'git' or re.fullmatch(r"git-[a-z-]+", name):
                return True
        elif GIT_NAME.search(part):
            return True
    return False


def _monitor_command_denied(command, depth=0):
    if depth > 6 or '\x00' in command:
        return True
    command = re.sub(r"\\\r?\n", '', command)  # the shell drops a backslash-newline: `g\<newline>it` is `git`
    command = _drop_note_heredocs(command)
    flat, bodies = _split_substitutions(command)
    if any(_monitor_command_denied(b, depth + 1) for b in bodies):
        return True
    for line in flat.split('\n'):
        if not line.strip():
            continue
        tokens = _line_tokens(line)
        if tokens is None:
            # unreadable quoting: judge each blank-separated word with its quotes and escapes taken out
            if 'GIT_' in line or any(_hidden_git(re.sub(r"[\"'\\]", '', w)) for w in line.split()):
                return True
            continue
        runs = bool(RUNS_TEXT.search(line))
        if any(_monitor_segment_denied(seg, command, runs, depth) for seg in _segments(tokens)):
            return True
    return False


def monitor_git_denied(data):
    """A monitor agent's Bash call that runs git other than a read-only call, or runs it in a way the guard cannot
    read (D105, SEC-T18). Only monitor agents are checked; an error inside the check denies their call."""
    if not str(data.get('agent_type') or '').endswith('monitor'):
        return False
    try:
        return _monitor_command_denied((data.get('tool_input') or {}).get('command') or '')
    except Exception:
        return True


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
    "write the line with `printf -- '- %s %s\\n' \"$(date +%H:%M)\" '<note text>' >> <file>` (text in single quotes), "
    "or run `date +%H:%M` first and use what it prints.")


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
    ".vr-team/local.md, agents are running and no monitor scan has started for over 40 minutes. Before ending "
    "the turn spawn `vr-team:monitor` with model `sonnet`, mode `scan`, in the background (brief: the four team "
    "paths, repo root, rules_src, this transcript path, \"report findings per references/monitor-checks.md §2\"), "
    "and write `monitor-last: <HH:MM> (<n> findings)` in the board notes when it reports.")


def monitor_on(root):
    try:
        with open(os.path.join(root, '.vr-team', 'local.md'), encoding='utf-8') as fh:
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


EVENT = {}


def _monitor_bash(data):
    kind = str(data.get('agent_type') or '')
    return bool(data.get('hook_event_name') == 'PreToolUse' and data.get('agent_id') and (
        (data.get('tool_name') == 'Bash' and kind.endswith('monitor'))
        or (data.get('tool_name') in EDIT_TOOLS and kind == 'vr-team:monitor')))


def main():
    data = json.load(sys.stdin)
    EVENT.update(data if isinstance(data, dict) else {})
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
    active = bool(root) and not guard_off(root)
    agent = bool(data.get('agent_id'))
    tool = data.get('tool_name')
    # SEC-T18: before the run-root / leader_guard return, so neither a guard switched off nor a call made from
    # outside the run root lets a monitor move git state or switch the guard off.
    if _monitor_agent(data, active):
        reason = monitor_denied(data)
        if reason:
            deny(reason)
            return
    if not active:
        return
    if marker_touched(data):
        deny(MARKER_REASON)
        return
    if guard_line_denied(data):
        deny(GUARD_LINE_REASON)
        return
    found = shared_tree_match(data, agent) if tool == 'Bash' else None
    if found:
        deny(shared_reason(found))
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
    if tool == 'Bash':
        if bash_denied(data, root):
            deny(BASH_REASON)
        return
    denied = edit_denied(data, root)
    if denied:
        deny(REASON)


if __name__ == '__main__':
    try:
        main()
    except Exception:  # never block on a guard failure, except a monitor's Bash call (D105: that check fails closed)
        if _monitor_bash(EVENT):
            deny(MONITOR_GIT_REASON)
