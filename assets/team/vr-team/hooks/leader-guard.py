"""Leader guard of the vr-team content (PreToolUse, UserPromptSubmit, Stop).

During a dev-team run the main session is the leader: it plans, briefs and talks to the user, while agents
change the project's files. This hook denies a leader tool call that would change a project file (or a file in another git repository) outside
`.vr-team/` and `.claude/`, or stage a whole folder, or `cd` outside a subshell; a leader Bash call is literal simple commands of allowlisted programs with no redirect or expansion, and team files change only through Edit / Write (SEC-T13). Agent calls (the input carries `agent_id`) may edit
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

Native mode (`AI_DEV_TEAM_NATIVE=1`, which vr-ide sets for its team leader session only): an Edit / Write, or a
Bash write of a known form, of a rendered board file (`.vr-team/workspace/02_tasks*.md`, `board-*.json`) is denied,
before the run-root return and whatever `leader_guard` says, for the leader and the agents of its process (they share
its env); the leader alone may Write / Edit a board markdown vr-ide does not own yet (no `board-<feature>.json`
beside it, no link in the path: the first board, or one whose first import failed), and `notes-<feature>.md` is never
judged. Names are compared case folded; an error inside the rule denies. Without that env nothing of it applies.

Turned off for one machine by the user with `leader_guard: off` in `.vr-team/local.md`. No tool call may add or change
a `leader_guard` line, and local.md is changed only with Edit / Write, whose result the guard reads. The monitor checks
(git only to read, no write into a `.git` path or local.md) run before that switch and before the run root is known, so
neither a guard turned off nor a call made outside the run root lets a monitor past them.
"""
import calendar
import fnmatch
import glob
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
    "on a .md file. Team files (.vr-team/, a worktree's .vr-team/) stay writable through Edit / Write; settings that "
    "hold hooks or permissions (.claude/settings*.json) are the user's to change, never the leader's. Only the user turns this off "
    "(`leader_guard: off` in .vr-team/local.md), or allows direct edits for this session by asking for a "
    "hotfix (a prompt with the word `hotfix`; `hotfix off` ends it) - tell the user, never write the marker yourself. "
    f"Loaded vr-team copy: TEAM_BIN={TEAM_BIN} - use it in every brief; if the board notes hold another TEAM_BIN, "
    "load /vr-team:dev-team again (Phase 0 step 4) instead of searching the disk."
)


def find_root(start):
    path = os.path.abspath(start or os.getcwd())
    while True:
        ws = os.path.join(path, '.vr-team', 'workspace')
        # a native run may have only a feature board `02_tasks-<feature>.md`
        if os.path.isfile(os.path.join(ws, '02_tasks.md')) or glob.glob(os.path.join(glob.escape(ws), '02_tasks-*.md')):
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


NATIVE_ENV = 'AI_DEV_TEAM_NATIVE'
# vr-ide's headless worker (`claude -p --agent ...`) has no `agent_id` on its main thread. It is told apart by
# AI_DEV_TEAM_WORKER=1 in the worker settings' `env` (orch/worker.rs `settings_json`); the guard then treats every
# call of the process as an agent's and never as the leader's.
WORKER_ENV = 'AI_DEV_TEAM_WORKER'


def worker_session():
    """AI_DEV_TEAM_WORKER=1, or the worker's role (`developer`, `reviewer`, `qc`), which also gives the hook input an
    `agent_type` the headless main thread does not carry."""
    return os.environ.get(WORKER_ENV, '') not in ('', '0')


def worker_role():
    value = os.environ.get(WORKER_ENV, '')
    return 'vr-team:' + value if re.fullmatch(r"[a-z][a-z-]*", value) else None


SETTINGS_REASON = (
    "vr-team guard: Claude settings files (`.claude/settings*.json`, `~/.claude/settings*`, the config folder's) "
    "carry hooks, permissions and env of the session, so no agent and no leader changes them - that is the user's job. "
    "Report the need in your result instead.")


ALLOWED_CLAUDE = re.compile(r"\.claude/worktrees/[\w.-]+(?:/[^\s'\"`;&|()<>$]*)?")
CLAUDE_SEGMENT = re.compile(r"(?<![\w.-])\.claude(?![\w.-])")
SETTINGS_NAME = re.compile(r"(?<![\w-])settings(?:\.local)?\.json(?![\w-])")
COPY_DEST_PROGRAMS = ('cp', 'mv', 'ln', 'install', 'rsync')


def _claude_dir(path):
    """A path that is, or is inside, a `.claude` folder or the config folder, other than `.claude/worktrees/<id>`."""
    for p in {path, os.path.realpath(path)}:
        if ALLOWED_CLAUDE.search(p + '/') and '..' not in p.split('/'):
            continue
        if '.claude' in p.split('/'):
            return True
        config = os.environ.get('CLAUDE_CONFIG_DIR')
        if config and inside(p, os.path.abspath(config)):
            return True
        if inside(p, os.path.join(os.path.expanduser('~'), '.claude')):
            return True
    return False


TEAM_VAR_WORD = re.compile(r"\$\{?TEAM_(?:WS|STATE|BIN|TOOLS)\}?(?:/[^\s$`*?\[\\]*)?")
WORD = re.compile(r"[^\s;&|()<>]+")
DEST_PROGRAMS = ('cd', 'cp', 'mv', 'rm', 'tee', 'ln', 'install', 'rsync', 'unlink', 'shred', 'rmdir')


def _claude_homes():
    """The folders whose settings and hooks stay protected: ~/.claude and the account config folder."""
    homes = [os.path.expanduser('~/.claude')]
    config = os.environ.get('CLAUDE_CONFIG_DIR')
    if config:
        homes.append(os.path.abspath(config))
    return homes


def _home_word(word):
    """`~/x`, `$HOME/x`, `${HOME}/x` expanded; other words as given."""
    home = os.path.expanduser('~')
    for lead in ('~', '$HOME', '${HOME}'):
        if word == lead or word.startswith(lead + '/'):
            return home + word[len(lead):]
    return word


TEAM_NAME = re.compile(r"(?:TEAM_\w+|CLAUDE_CONFIG_DIR)")
EXPORT_STMT = re.compile(r"(?<![\w$])export\s+((?:(?:TEAM_\w+|PATH)=[^\s;&|]*\s*)+)(?=$|[;&|\n])")


def _protected_literal(word):
    """A literal absolute path that is, holds or sits in a protected folder (resolved through links and `..`)."""
    word = _home_word(word.strip('"\''))
    if not os.path.isabs(word) or re.search(r"[$`\\*?\[()]", word):
        return True
    real = os.path.realpath(word)
    for home in _claude_homes():
        home = os.path.realpath(home)
        rel = os.path.relpath(real, home)
        if rel == '.' or inside(home, real) or (not rel.startswith('..') and (
                rel.split('/')[0] == 'hooks' or re.fullmatch(r"settings[^/]*\.json", os.path.basename(rel)))):
            return True
    return '.claude' in real.split('/') and not ALLOWED_CLAUDE.search(real + '/')


def _team_var_tampered(command):
    """Fail closed: TEAM_* and CLAUDE_CONFIG_DIR may appear only as a `$NAME` / `${NAME}` read, or in the literal
    brief line `export TEAM_BIN=<abs path> TEAM_WS=<abs path> PATH=...` whose paths are not in a protected folder.
    Any other form (assignment, printf -v, mapfile, read, unset, declare -n, eval ...) is denied."""
    allowed = []
    for m in EXPORT_STMT.finditer(command):
        for a in re.finditer(r"(TEAM_\w+|PATH)=([^\s;&|]*)", m.group(1)):
            if a.group(1).startswith('TEAM_') and not _protected_literal(a.group(2)):
                allowed.append((m.start(1) + a.start(1), m.start(1) + a.end(1)))
    for m in TEAM_NAME.finditer(command):
        before = command[:m.start()]
        if before.endswith('$') or (before.endswith('${') and command[m.end():m.end() + 1] == '}'):
            continue
        if m.start() > 0 and (command[m.start() - 1].isalnum() or command[m.start() - 1] == '_'):
            continue  # inside a longer name, e.g. MY_TEAM_X
        if any(a <= m.start() < b for a, b in allowed):
            continue
        return True
    return False


def _bash_names_claude(command, cwd):
    """Fail closed: the command text names a repo `.claude` folder (other than `.claude/worktrees/<id>/...`), a
    settings file name, or runs from or writes into such a folder; under ~/.claude and the config folder only
    `settings*.json`, `hooks/` and the folder itself are protected (the plugin cache scripts run by path); a word
    that cannot be read (`$`, a backtick, an unquoted glob) and may build such a name, or is the destination of
    cd / cp / mv / rm / tee / ln / install / sed -i or a redirect, is denied (a documented residual beyond this)."""
    homes = _claude_homes()
    def keep(m):
        return ' ' if '..' not in m.group(0).split('/') else m.group(0)
    def home_word(m):
        word = _home_word(m.group(0))
        if not os.path.isabs(word) or re.search(r"[$`*?\[]", word):
            return m.group(0)
        word = os.path.realpath(word)
        for home in homes:
            home = os.path.realpath(home)
            if word == home or word.startswith(home + '/'):
                rel = os.path.relpath(word, home)
                if rel == '.' or rel.split('/')[0] == 'hooks' or re.fullmatch(r"settings[^/]*\.json", os.path.basename(rel)):
                    raise _Protected()
                return ' '
        return m.group(0)
    command = re.sub(r"\\(.)", r"\1", command, flags=re.S)  # backslash escapes: `.\claude` is `.claude`
    if _team_var_tampered(command):
        return True
    try:
        text = ALLOWED_CLAUDE.sub(keep, command)
        text = re.sub(r"[^\s'\"`;&|()<>]+", home_word, text)
    except _Protected:
        return True
    plain = text.replace('"', '').replace("'", "")
    if any(CLAUDE_SEGMENT.search(t) or SETTINGS_NAME.search(t) or 'CLAUDE_CONFIG_DIR' in t for t in (text, plain)):
        return True
    if _claude_dir(cwd):
        return True
    targets, _ = bash_write_targets(command)
    for t in targets:
        if not t.startswith('$') and _claude_dir(os.path.abspath(os.path.join(cwd, os.path.expanduser(t)))):
            return True
    # unreadable words
    def dynamic(word):
        quoted_out = re.sub(r"\"[^\"]*\"|'[^']*'", '', word)
        return '$' in word or '`' in word or bool(re.search(r"[*?\[]", quoted_out))
    def exempt(word):
        word = word.strip('"\'')
        return bool(TEAM_VAR_WORD.fullmatch(word)) and not SETTINGS_NAME.search(word) and 'hooks' not in word
    for w in WORD.findall(text):
        if dynamic(w) and not exempt(w) and re.search(r"cl|\.c|sett|CLAUDE", w.replace('"', '').replace("'", "").replace('.cargo/', '/')):
            return True
    dests = list(targets) + _removed_or_moved(command)
    for line in command.replace('\n', ';').split(';'):
        toks = _line_tokens(line) or line.split()
        for seg in _segments(toks):
            k = _command_at(seg)
            if 0 <= k < len(seg) and os.path.basename(seg[k]) in DEST_PROGRAMS:
                dests += [t for t in seg[k + 1:] if not t.startswith('-')]
    return any(dynamic(d) and not exempt(d) for d in dests)


class _Protected(Exception):
    pass


def _hooks_path(path):
    """`.claude/hooks/**` anywhere, `~/.claude/hooks/**` and the config folder's `hooks/**`, through links and `..`."""
    for p in {os.path.abspath(path), os.path.realpath(path)}:
        parts = p.split('/')
        if any(a == '.claude' and b == 'hooks' for a, b in zip(parts, parts[1:])):
            return True
        for home in _claude_homes():
            for h in {os.path.join(home, 'hooks'), os.path.join(os.path.realpath(home), 'hooks')}:
                if inside(p, h):
                    return True
    return False


def settings_write_denied(data):
    """Every session of a run (or a worker / native session): an Edit / Write onto a Claude settings file, and any
    Bash command that names a `.claude` folder, a settings file or the config folder, or runs from one (reads too:
    no agent needs them)."""
    try:
        if data.get('tool_name') in EDIT_TOOLS:
            target = _tool_target(data)
            return bool(target) and (_settings_file(target) or _hooks_path(target) or (_claude_dir(target) and bool(
                re.fullmatch(r"settings[^/]*\.json", os.path.basename(target)))))
        if data.get('tool_name') == 'Bash':
            command = (data.get('tool_input') or {}).get('command') or ''
            return _bash_names_claude(command, data.get('cwd') or os.getcwd())
    except (ValueError, OSError, TypeError):
        return True
    return False


def _native_find_denied(command):
    """Native mode: `find` with -delete, -ok / -okdir, or -exec / -execdir of a removing program, whatever its path."""
    for seg in _segments(_line_tokens(command.replace('\n', ' ')) or command.split()):
        i = _command_at(seg)
        if i < 0 or i >= len(seg):
            continue
        rest = seg[i + 1:]
        if os.path.basename(seg[i]) == 'xargs':
            if any(os.path.basename(t) in ('rm', 'unlink', 'shred', 'mv', 'rmdir', 'sh', 'bash') for t in rest):
                return True
            continue
        if os.path.basename(seg[i]) != 'find':
            continue
        if any(t in ('-delete', '-ok', '-okdir') for t in rest):
            return True
        for k, t in enumerate(rest[:-1]):
            if t in ('-exec', '-execdir') and os.path.basename(rest[k + 1]) in ('rm', 'unlink', 'shred', 'mv', 'rmdir', 'sh', 'bash'):
                return True
    return False


NATIVE_BOARD_NAMES = ('02_tasks*.md', 'board-*.json')
NATIVE_BOARD_REASON = (
    "vr-team guard (native mode, AI_DEV_TEAM_NATIVE=1): the task board belongs to vr-ide - `.vr-team/workspace/"
    "board-*.json` is its store and `02_tasks*.md` its rendering, so neither is edited by hand (only the leader "
    "writes a board markdown vr-ide does not own yet, with no board-<feature>.json beside it; run-level note lines go "
    "in `notes-<feature>.md`). Change the board "
    "with the mcp__vr-ide-team__ tools (board_list, board_add_task, board_update_task, board_set_status; a row "
    "reaches done only through merge_task); a refused call is read again with board_list and redone.")


NATIVE_WS_VARS = ('$TEAM_WS', '${TEAM_WS}', '$TEAM_STATE/workspace', '${TEAM_STATE}/workspace')
LEADING_CD = re.compile(r"""^\s*cd\s+(?P<dir>"[^"]*"|'[^']*'|[^\s;&|'"]+)\s*(?:&&|;)""")


def _native_board_path(path):
    """True for a rendered board file: `<...>/.vr-team/workspace/02_tasks*.md` or `board-*.json`, by the given
    path or the file it resolves to; `$TEAM_WS/<name>` / `$TEAM_STATE/workspace/<name>` count too (a shell target
    not yet expanded)."""
    for p in {path, os.path.realpath(path)} if os.path.isabs(path) else {path}:
        parent, name = os.path.split(p.rstrip('/'))
        # case folded: on a case-insensitive volume (macOS) `02_Tasks.md` is the board
        if not any(fnmatch.fnmatchcase(name.lower(), pat) for pat in NATIVE_BOARD_NAMES):
            continue
        if parent.endswith('.vr-team/workspace') or parent in NATIVE_WS_VARS:
            return True
    return False


def _native_resolve(cwd, t):
    if t.startswith('$'):
        return t
    if cwd.startswith('$'):
        return t if os.path.isabs(t) else cwd.rstrip('/') + '/' + t
    return os.path.abspath(os.path.join(cwd, t))


SOURCE_PROGRAMS = ('rm', 'mv', 'unlink', 'shred', 'rmdir')
GLOB_CHARS = re.compile(r"[*?\[]")


def _removed_or_moved(command, depth=0):
    """The operands of rm / mv / unlink / shred / rmdir in a command (any option dropped): their source side."""
    if depth > 6:
        return []
    out = []
    flat, bodies = _split_substitutions(_drop_note_heredocs(re.sub(r"\\\r?\n", '', command)))
    for body in bodies:
        out += _removed_or_moved(body, depth + 1)
    for line in flat.split('\n'):
        tokens = _line_tokens(line) if line.strip() else []
        if tokens is None:
            tokens = line.split()  # unreadable: judge the words as they are
        for tok in tokens:
            if re.search(r"\s", tok):
                out += _removed_or_moved(tok, depth + 1)
        for seg in _segments(tokens):
            i = _command_at(seg)
            if i < 0 or i >= len(seg):
                continue
            prog, rest = os.path.basename(seg[i]), seg[i + 1:]
            if prog in SOURCE_PROGRAMS:
                out += [t for t in rest if t == '--' or not t.startswith('-')]
            elif prog == 'git' and 'clean' in rest:
                after = [t for t in rest[rest.index('clean') + 1:] if t != '--' and not t.startswith('-')]
                out += after or ['.']
            elif prog == 'find' and ('-delete' in rest or '-exec' in rest or '-execdir' in rest):
                start = []
                for t in rest:
                    if t.startswith(('-', '(', '!')):
                        break
                    start.append(t)
                out += start or ['.']
    return [t for t in out if t != '--']


def _native_board_source(path):
    """A removed / moved operand that is a board file, a glob in the workspace folder, or the workspace itself
    (or its `.vr-team` parent)."""
    if _native_board_path(path):
        return True
    parent, name = os.path.split(path.rstrip('/'))
    in_ws = parent.endswith('.vr-team/workspace') or parent in NATIVE_WS_VARS
    if in_ws and GLOB_CHARS.search(name):
        return True
    return path.rstrip('/').endswith(('.vr-team/workspace', '.vr-team')) or path.rstrip('/') in NATIVE_WS_VARS


def _native_board_unowned(data, target):
    """A leader Write / Edit of a board markdown vr-ide does not own yet: no `board-<feature>.json` beside it (the
    first board before its import, or one whose first import was refused as unparseable, so the leader can fix it;
    a fresh checkout too, the json is git-ignored). Never through a link anywhere in the path. Once the json exists
    the markdown is vr-ide's rendering and stays denied (a later refused re-import is the user's to clear)."""
    if data.get('agent_id') or data.get('tool_name') not in ('Write', 'Edit', 'MultiEdit'):
        return False
    parent, name = os.path.split(target)
    # no link from the run root down (a linked ancestor above the repo, e.g. a linked home or macOS /tmp, is fine)
    run_root = os.path.dirname(os.path.dirname(os.path.normpath(parent)))
    rel = os.path.relpath(os.path.normpath(target), run_root)
    if rel.startswith('..') or os.path.realpath(target) != os.path.join(os.path.realpath(run_root), rel):
        return False
    m = re.fullmatch(r"02_tasks(?:-([a-z0-9-]+))?\.md", name, flags=re.I)
    if not m:
        return False
    json_name = f"board-{m.group(1) or 'main'}.json".lower()
    try:
        entries = os.listdir(parent)
    except FileNotFoundError:
        entries = []
    # case folded, so a case-insensitive volume cannot hide the json behind another spelling
    return not any(e.lower() == json_name for e in entries)


def native_board_denied(data):
    """Native mode only (AI_DEV_TEAM_NATIVE=1, set by vr-ide for the team leader session): an Edit / Write (or a
    Bash write by a known form) of a rendered board file, by the leader or any agent of its process (they share its
    env). The leader alone may write a board markdown vr-ide does not own yet (`_native_board_unowned`). Without
    the env nothing changes; an error inside denies (it runs ahead of the leader allowlist)."""
    if os.environ.get(NATIVE_ENV) != '1' and not worker_session():
        return False
    try:
        tool = data.get('tool_name')
        if tool in EDIT_TOOLS:
            target = _tool_target(data)
            if not target or not _native_board_path(target):
                return False
            return not _native_board_unowned(data, target)
        if tool == 'Bash':
            command = (data.get('tool_input') or {}).get('command') or ''
            cwd = data.get('cwd') or os.getcwd()
            cd = LEADING_CD.match(command)
            if cd:
                where = cd.group('dir')
                if where[:1] in '"\'' and where[-1:] == where[:1]:
                    where = where[1:-1]
                cwd = where if where.startswith('$') else os.path.abspath(os.path.join(cwd, os.path.expanduser(where)))
            if _native_find_denied(command):
                return True
            targets, _ = bash_write_targets(command)
            for t in targets:
                if _native_board_path(_native_resolve(cwd, t)):
                    return True
            for t in _removed_or_moved(command):
                if _native_board_source(_native_resolve(cwd, t)):
                    return True
        return False
    except (ValueError, OSError, TypeError):
        return True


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


def _settings_file(path):
    """A Claude settings file (hooks, permissions, `disableAllHooks`): `settings*.json` in a `.claude` folder (the
    project's or ~/.claude) or in the account config folder."""
    if not re.fullmatch(r"settings[^/]*\.json", os.path.basename(path)):
        return False
    folders = {os.path.dirname(path), os.path.dirname(os.path.realpath(path))}
    config = os.environ.get('CLAUDE_CONFIG_DIR')
    return any(os.path.basename(d) == '.claude' for d in folders) or bool(
        config and any(inside(d, os.path.abspath(config)) for d in folders))


def edit_denied(data, root):
    tool_input = data.get('tool_input') or {}
    target = tool_input.get('file_path') or tool_input.get('notebook_path')
    if not target:
        return False
    target = os.path.abspath(os.path.join(data.get('cwd') or root, target))
    if _settings_file(target):
        return True  # hooks and permissions are the user's to change, never the leader's (SEC-T13)
    if not inside(target, root):
        # A run's tasks may change a sibling repository; its files are agent work too.
        root = git_toplevel(target)
        if not root or inside(target, os.path.expanduser('~/.claude')):
            return False
    rel = os.path.relpath(target, root)
    # Team files only (`.vr-team/**`, a worktree's `.vr-team/**`), reached through no link; worktree sources and
    # every other `.claude/` path stay project files (SEC-T13).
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
    "user's `!` commands run in it, and a subshell `( cd <dir> && … )` is denied too. Use absolute paths, "
    "`git -C <dir>`, or a tool's own directory flag.")


def cd_denied(data):
    """A leader `cd` outside a subshell changes the directory the user's commands run in. A `cd` inside text the
    command only stores (a printf / echo argument, a note heredoc) is data."""
    command = (data.get('tool_input') or {}).get('command') or ''
    if command.lstrip().startswith('('):
        return False
    return bool(LEADER_CD.search(strip_data(command)))


# Leader Bash allowlist (SEC-T13, verdict gate item 35). A hand-written shell parser kept leaking, so the leader's
# Bash is held to a form that needs none: one simple command, or a few joined by `&&`, `;` or `|`, every word
# literal, every program on the list below. No expansion, redirect, heredoc, comment, newline, continuation,
# subshell, group or glob at all. Team files are written only with the Edit / Write tools (edit_denied); Bash
# writes nothing but `rm` of scratch or a worktree's ignored build folder, the submodule link and TEAM_BIN outputs.
def _spec(short='', long=''):
    """Option allowlist: short letters (`k:` takes a value, `#` allows `-5` counts) and long names (`name=` takes a
    value, `name?` an optional `=value`). Matched exactly: GNU and git abbreviations (`--in-pl`, `--forc`) and every
    unlisted option are denied."""
    shorts, i = {}, 0
    while i < len(short):
        kind = {':': 'req', '?': 'opt'}.get(short[i + 1:i + 2], 'none')
        shorts[short[i]] = kind
        i += 1 if kind == 'none' else 2
    longs = {}
    for name in long.split():
        longs[name.rstrip('=?')] = {'=': 'req', '?': 'opt'}.get(name[-1], 'none')
    return shorts, longs


def _opts(args, spec, stop_at_operand=False):
    """The operands of `args` when every option is in `spec` (exact names, values consumed), else None. With
    `stop_at_operand` the first operand and everything after it are returned untouched (cargo globals)."""
    if spec is None:
        return list(args)
    shorts, longs = spec
    ops, i = [], 0
    while i < len(args):
        a = args[i]
        if a == '--':
            return ops + args[i + 1:]
        if a.startswith('--'):
            name, eq, _ = a[2:].partition('=')
            kind = longs.get(name)
            if kind is None or (kind == 'none' and eq) or (kind == 'req' and not eq and i + 1 >= len(args)):
                return None
            i += 2 if kind == 'req' and not eq else 1
            continue
        if a.startswith('-') and len(a) > 1:
            if a[1:].isdigit() and '#' in shorts:
                i += 1
                continue
            j, take_next = 1, False
            while j < len(a):
                kind = shorts.get(a[j])
                if kind is None or a[j] == '#':
                    return None
                if kind != 'none':
                    take_next = kind == 'req' and j + 1 == len(a)
                    break
                j += 1
            if take_next and i + 1 >= len(args):
                return None
            i += 2 if take_next else 1
            continue
        if stop_at_operand:
            return ops + args[i:]
        ops.append(a)
        i += 1
    return ops


# Read programs with the options each may take; anything that writes, runs or loads code is simply not listed
# (sort -o / --output, sed -i / --in-place / -f, grep has no -O, git grep -O / --open-files-in-pager, …).
READ_SPECS = {
    'cat': _spec('nAbeEsTv', 'number show-all squeeze-blank'),
    'head': _spec('#n:c:qv', 'lines= bytes= quiet'), 'tail': _spec('#n:c:qvf', 'lines= bytes= quiet follow'),
    'grep': _spec('#EFGPiwxvcnlLHhosqrRaIzZA:B:C:e:f:m:',
                  'recursive ignore-case line-number count files-with-matches files-without-match include= exclude= '
                  'exclude-dir= color? colour? max-count= word-regexp line-regexp fixed-strings extended-regexp '
                  'perl-regexp invert-match context= after-context= before-context= no-filename with-filename '
                  'only-matching quiet silent null text regexp= file='),
    'rg': _spec('#inlcwvFSsLHuA:B:C:e:g:t:T:m:',
                'files glob= type= type-not= hidden no-ignore fixed-strings ignore-case smart-case case-sensitive '
                'line-number count files-with-matches word-regexp context= after-context= before-context= '
                'max-count= no-heading heading with-filename no-filename only-matching regexp= multiline'),
    'ls': _spec('lahrtS1RdFGi', 'all almost-all color? sort= time= reverse recursive directory'),
    'wc': _spec('lwcmL', 'lines words chars bytes'),
    'sort': _spec('nrufbVhMsgzRck:t:', 'numeric-sort reverse unique key= field-separator= version-sort '
                                          'human-numeric-sort ignore-case stable'),
    'uniq': _spec('cduizf:s:w:', 'count repeated unique ignore-case'),
    'diff': _spec('uqryNawbBiEU:', 'unified? brief recursive color? ignore-all-space ignore-space-change '
                                   'new-file text report-identical-files'),
    'cmp': _spec('slb', 'silent quiet verbose print-bytes'), 'comm': _spec('123', 'output-delimiter= check-order'),
    'stat': _spec('Lftc:', 'format= printf= dereference terse'),
    'date': _spec('uRId:r:', 'date= iso-8601? rfc-3339= utc reference='),
    'df': _spec('hHTkPai', 'human-readable output?'), 'du': _spec('shcakxLd:', 'max-depth= summarize human-readable'),
    'echo': _spec('neE'), 'printf': _spec(), 'true': None, 'false': None, 'test': None,
    'jq': _spec('rcSjenasM', 'raw-output compact-output sort-keys slurp null-input exit-status tab'),
    'tr': _spec('dcsC'), 'cut': _spec('sd:f:c:b:', 'delimiter= fields= characters= bytes= output-delimiter= '
                                                   'only-delimited complement'),
    'basename': _spec('azs:', 'suffix= multiple zero'), 'dirname': _spec('z'),
    'realpath': _spec('emsqzLP', 'relative-to= relative-base='), 'readlink': _spec('femnqsz'),
    'pwd': _spec('LP'), 'which': _spec('a'), 'type': _spec('atpP'),
    'nl': _spec('b:n:w:s:v:i:'), 'tac': _spec('brs:'), 'column': _spec('txs:o:c:n:', 'table separator= output-separator='),
    'paste': _spec('sd:'), 'join': _spec('ie1:2:t:j:o:a:v:'), 'seq': _spec('wf:s:'), 'expr': None,
    'md5sum': _spec('cbt', 'check quiet status'), 'sha1sum': _spec('cbt', 'check quiet status'),
    'sha256sum': _spec('cbt', 'check quiet status'), 'od': _spec('vcxA:t:N:j:'),
    'ps': _spec('efuxawlo:p:C:'), 'pgrep': _spec('flaxnoP:u:'), 'id': _spec('unrgG'), 'whoami': _spec(),
    'uname': _spec('asnrvmo'), 'nproc': _spec('', 'all'), 'free': _spec('hmgk'), 'uptime': _spec('ps'),
    'printenv': _spec(),
}
READ_PROGRAMS = frozenset(READ_SPECS) | {'sed', 'awk', 'find'}
SED_SPEC = _spec('nErszue:', 'quiet silent regexp-extended separate null-data posix expression=')
GIT_GLOBAL_FLAGS = ('--no-pager', '-P', '--no-optional-locks', '--literal-pathspecs')
_LOG = ('#pn:S:G:', 'oneline format= pretty? graph decorate? stat? shortstat name-only name-status since= until= '
        'author= grep= all merges no-merges first-parent reverse left-right cherry-pick abbrev-commit date= follow '
        'diff-filter= patch no-patch max-count= skip= topo-order boundary no-walk? count')
# git verbs with the options each may take; `C` marks verbs that change the tree, index, refs or remote and need
# an explicit `git -C <dir>`
GIT_VERBS = {
    'status': _spec('sbu?', 'short branch porcelain? untracked-files? ignored? ahead-behind no-renames show-stash'),
    'log': _spec(*_LOG), 'show': _spec(_LOG[0] + 's', _LOG[1]),
    'diff': _spec('#pwRMU:', 'stat? name-only name-status cached staged diff-filter= unified= check shortstat '
                             'numstat color? no-color ignore-all-space word-diff? exit-code quiet no-index merge-base'),
    'rev-parse': _spec('q', 'abbrev-ref? short? show-toplevel git-dir git-common-dir path-format= verify quiet '
                            'is-inside-work-tree symbolic-full-name show-prefix absolute-git-dir show-cdup git-path'),
    'rev-list': _spec('#n:', 'count left-right all max-count= reverse first-parent merges no-merges cherry-pick '
                             'boundary since= until='),
    'ls-files': _spec('modsciztkux:', 'others modified deleted cached stage exclude-standard error-unmatch '
                                      'full-name exclude= directory ignored'),
    'ls-tree': _spec('rtdlz', 'name-only name-status full-tree full-name long'),
    'cat-file': _spec('tspe', 'batch-check?'), 'merge-base': _spec('a', 'is-ancestor all fork-point independent octopus'),
    'describe': _spec('', 'tags always dirty? abbrev= long exact-match contains'),
    'shortlog': _spec('sne', 'summary numbered email'),
    'blame': _spec('wsleL:M?C?', 'porcelain line-porcelain show-email'),
    'grep': _spec('#nilLcEFPvhHIwA:B:C:e:', 'name-only files-with-matches count cached untracked no-index '
                                            'line-number ignore-case heading break word-regexp fixed-strings '
                                            'extended-regexp perl-regexp invert-match context= after-context= '
                                            'before-context='),
    'name-rev': _spec('', 'name-only tags'),
    'for-each-ref': _spec('', 'format= sort= count= contains= merged? no-merged? points-at='),
    'show-ref': _spec('sq', 'heads tags verify hash? quiet'), 'diff-tree': _spec('rzM', 'no-commit-id name-only '
                                                                                   'name-status root'),
    'diff-index': _spec('', 'cached name-only quiet'), 'diff-files': _spec('q', 'name-only'),
    'merge-tree': _spec('z', 'write-tree name-only messages no-messages merge-base='),
    'check-ignore': _spec('qvn', 'quiet verbose non-matching no-index'), 'count-objects': _spec('vH'),
    'var': _spec('l'), 'version': _spec(), 'cherry': _spec('v'),
    'range-diff': _spec('s', 'no-dual-color creation-factor='),
    'reflog': _spec('#n:', 'format= oneline date='),
    'add': _spec('vn', 'verbose dry-run'),
    'commit': _spec('qm:F:', 'message= file= no-edit allow-empty quiet'),
    'merge': _spec('qm:', 'no-ff ff-only no-edit message= abort continue no-commit quiet stat no-stat log'),
    'push': _spec('nuqv', 'dry-run set-upstream quiet verbose tags'),
    'fetch': _spec('pqtn', 'prune quiet tags no-tags dry-run all depth='),
    'restore': _spec('Sq', 'staged quiet pathspec-from-file= pathspec-file-nul'),
    'rm': _spec('rq', 'cached quiet'),
    'revert': _spec('m:', 'no-edit mainline= abort continue'),
}
GIT_C_VERBS = ('add', 'commit', 'merge', 'worktree', 'branch', 'config', 'push', 'fetch', 'submodule', 'restore',
               'rm', 'revert')
BRANCH_READ = _spec('arv', 'all remotes verbose list show-current contains= merged? no-merged? format= sort=')
BRANCH_WRITE = _spec('dmu:', 'delete move set-upstream-to= unset-upstream track? no-track')
WORKTREE_SPECS = {'list': _spec('v', 'porcelain verbose'), 'add': _spec('qb:', 'detach checkout no-checkout lock '
                                                                               'reason= quiet track no-track'),
                  'remove': _spec('q', 'quiet'), 'prune': _spec('nv', 'dry-run verbose expire=')}
GIT_CONFIG_SET = re.compile(r"user\.(?:name|email)|credential\.[^\s]+\.username")
CARGO_GLOBAL = _spec('qv', 'quiet verbose locked offline frozen color=')
CARGO_SPEC = _spec('qvp:j:F:', 'package= workspace all all-targets lib bins bin= tests test= example= examples benches '
                               'bench= release profile= features= all-features no-default-features jobs= locked offline '
                               'frozen quiet verbose no-run no-fail-fast doc message-format= color= check '
                               'format-version= no-deps')
# build and test tools a profile guard / test row may run, with the subcommands that only build or test, and the
# options each may take (no -f / --file / --makefile / --prefix / -C / -c / -p / --init-script / --rootdir)
BUILD_TOOLS = {'npm': (('run', 'test'), _spec('s', 'silent')), 'pnpm': (('run', 'test'), _spec('s', 'silent')),
               'yarn': (('run', 'test'), _spec('s', 'silent')), 'flutter': (('test',), _spec('j:', 'concurrency=')),
               'dart': (('test',), _spec()), 'go': (('test', 'build', 'vet'), _spec('v', 'count= run= race short')),
               'gradle': ((), _spec('q', 'quiet max-workers= offline')),
               './gradlew': ((), _spec('q', 'quiet max-workers= offline')), 'mvn': ((), _spec('qBT:', 'batch-mode')),
               'make': ((), _spec('j:k', 'jobs= keep-going')), 'pytest': ((), _spec('qvxn:k:m:', 'quiet verbose')),
               'swift': (('test', 'build'), _spec('j:', 'parallel')), 'xcodebuild': ((), _spec())}
SCRIPT_RUNNERS = ('python', 'python3', 'node', 'bash', 'sh')
SCRIPT_OUTPUTS = ('--svg', '--out', '--shots')
ASSIGN_OK = re.compile(
    r"(?:CARGO_TARGET_DIR|CARGO_TERM_COLOR|RUST_LOG|RUST_BACKTRACE|AI_DEV_TEAM_(?:SLOTS|LOCK_WAIT|TIMEOUT|DISK_MIN_GB)"
    r"|TZ|LC_ALL|LANG|NO_COLOR|CI|COLUMNS)=")
TEAM_FILE = re.compile(r"\.vr-team/.+|\.claude/worktrees/[^/]+/\.vr-team/.+")
WORKTREE_PATH = re.compile(r"\.claude/worktrees/[^/]+")
BUILD_DIR = re.compile(r"(?P<wt>\.claude/worktrees/[^/]+)/(?:.+/)?(?:target|target-[^/]+|dist|build)")
BASH_REASON = REASON + (
    " Leader Bash takes one simple command, or a few joined by `&&`, `;` or `|`, with literal words only: no `$`, "
    "backtick, `<` / `>` (no redirect or heredoc), `#`, newline, `\\`, parentheses, braces or glob, and only "
    "allowlisted programs, each with only its listed options spelled in full (no abbreviation): reads (cat, grep, "
    "ls, sed / awk read-only, git status/log/diff/show, …), `git -C <dir>` "
    "add / commit / merge / worktree / branch / push / fetch / submodule update / restore --staged / rm --cached / "
    "revert / config user.*, TEAM_BIN scripts by their absolute path, `<TEAM_BIN>/run-heavy.sh cargo "
    "<build|test|check|clippy|fmt --check|run --example>` or a profile guard / test row. Write team files with the "
    "Edit / Write tool (notes too: no printf >>, tee or heredoc).")


def _simple_parts(command):
    """(parts, separators) when the command is simple commands joined by `&&`, `;` or `|` whose words are all
    literal, else None. A quote-aware scan refuses every character that would make the shell expand, redirect,
    group, glob or comment; single-quoted text is literal, double-quoted text may not hold `$`, a backtick, `\\`
    or `#`."""
    if '\n' in command or '\r' in command:
        return None
    quote, prev = None, ' '
    for ch in command:
        if quote == "'":
            quote = None if ch == "'" else quote
        elif quote == '"':
            if ch in '$`\\#!':
                return None
            quote = None if ch == '"' else quote
        elif ch in '\'"':
            quote = ch
        elif ch in '$`\\<>#(){}*?[]!' or (ch == '~' and prev in ' \t=:;&|'):
            return None
        prev = ch
    if quote:
        return None
    try:
        lexer = shlex.shlex(command, posix=True, punctuation_chars=';&|')
        lexer.whitespace_split = True
        lexer.commenters = ''
        tokens = list(lexer)
    except ValueError:
        return None
    parts, seps, cur = [], [], []
    for tok in tokens:
        if tok and set(tok) <= set(';&|'):
            if tok not in (';', '&&', '|') or not cur:
                return None
            parts.append(cur)
            seps.append(tok)
            cur = []
        else:
            cur.append(tok)
    if cur:
        parts.append(cur)
    elif seps and seps[-1] != ';':
        return None
    return (parts, seps) if parts else None


def _team_script(word):
    """True for a script of this vr-team copy's TEAM_BIN, named by its absolute path."""
    return os.path.isabs(word) and os.path.isfile(word) and \
        os.path.dirname(os.path.realpath(word)) == os.path.realpath(TEAM_BIN)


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


FIND_TESTS = frozenset((
    '-name', '-iname', '-path', '-ipath', '-type', '-maxdepth', '-mindepth', '-newer', '-mtime', '-mmin', '-size',
    '-empty', '-not', '-o', '-a', '-or', '-and', '-print', '-print0', '-prune', '-regex', '-iregex', '-L', '-H', '-P',
    '-perm', '-user', '-group', '-links', '-xdev', '-depth', '-!', '-wholename', '-samefile', '-readable',
    '-writable', '-executable', '-true', '-false'))


def _read_ok(base, args):
    """A read program with only its listed options (exact names); sed with a print / delete / substitute script and
    no -i / -f; awk with a script that neither redirects, pipes nor runs; find with listed tests only."""
    if base == 'sed':
        parsed = _sed_scripts(args)
        return _opts(args, SED_SPEC) is not None and bool(parsed) and not parsed[2] and all(
            _sed_script_ok(s) for s in parsed[0])
    if base == 'awk':
        return _awk_ok(args)
    if base == 'find':
        return all(not a.startswith('-') or a in FIND_TESTS for a in args)
    ops = _opts(args, READ_SPECS[base])
    if ops is None:
        return False
    if base in ('uniq', 'hostname'):
        return len(ops) <= 1
    return True


def _git_ok(words, ctx):
    """Git with a read verb, or with an explicit `-C <dir>` one of the verbs the leader needs; every verb takes only
    its listed options, matched exactly (no abbreviation, no option that runs a program or forces)."""
    i, cdir = 1, None
    while i < len(words) and words[i].startswith('-'):
        if words[i] == '-C' and cdir is None and i + 1 < len(words):
            cdir, i = words[i + 1], i + 2
        elif words[i] in GIT_GLOBAL_FLAGS:
            i += 1
        else:
            return False  # -c, --exec-path, --git-dir, … load config or run programs
    if i >= len(words) or cdir == '':
        return False
    verb, rest = words[i], words[i + 1:]
    base = (cdir if os.path.isabs(cdir) else os.path.join(ctx['cwd'], cdir)) if cdir else ctx['cwd']
    if verb == 'branch':
        if _opts(rest, BRANCH_READ) is not None and not _opts(rest, BRANCH_READ):
            return True  # listing only: no branch name operand
        return cdir is not None and _opts(rest, BRANCH_WRITE) is not None
    if verb == 'tag':
        return _opts(rest, _spec('l#n?', 'list')) == []
    if verb == 'stash':
        sub = rest[:1]
        return (sub == ['list'] and _opts(rest[1:], _spec('', 'oneline format=')) is not None) or (
            sub == ['show'] and _opts(rest[1:], _spec('p', 'stat name-only patch')) is not None)
    if verb == 'remote':
        return not rest or rest == ['-v'] or (rest[0] in ('get-url', 'show') and len(rest) == 2)
    if verb == 'config':
        if rest[:1] in (['--get'], ['--get-all']) and len(rest) == 2 or rest in (['--list'], ['-l']) or (
                len(rest) == 1 and not rest[0].startswith('-')):
            return True  # reads
        args = rest[1:] if rest[:1] == ['--local'] else rest
        return cdir is not None and len(args) == 2 and bool(GIT_CONFIG_SET.fullmatch(args[0]))
    if verb == 'worktree':
        sub = rest[:1]
        spec = WORKTREE_SPECS.get(sub[0]) if sub else None
        if spec is None or (sub != ['list'] and cdir is None):
            return False
        ops = _opts(rest[1:], spec)
        if ops is None:
            return False
        if sub[0] in ('add', 'remove'):
            return bool(ops) and _path_ok(ops[0], base, ctx, 'worktree')
        return True
    if verb == 'submodule':
        return cdir is not None and rest[:1] == ['update'] and '--init' in rest and _opts(
            rest[1:], _spec('', 'init recursive')) is not None
    spec = GIT_VERBS.get(verb)
    if spec is None or (verb in GIT_C_VERBS and cdir is None):
        return False
    ops = _opts(rest, spec)
    if ops is None:
        return False
    if verb == 'commit':
        return not ops  # no pathspec: `git commit <path>` stages it like -a would
    if verb == 'restore':
        return '--staged' in rest or any(re.fullmatch(r"-[a-zA-Z]*S[a-zA-Z]*", a) for a in rest)
    if verb == 'add':
        # named files only: never `.`, a folder or a glob (BASE-7: other tasks' changes would ride along)
        return bool(ops) and all(o not in ('.', './') and not os.path.isdir(os.path.join(base, o)) for o in ops)
    if verb == 'rm':
        # the staged-media step: images / videos or team files leave the index, never project sources
        return '--cached' in rest and bool(ops) and all(
            o.startswith('.vr-team/') or re.search(r"\.(?:png|jpe?g|webp|gif|mp4|webm)\Z", o, re.I) for o in ops)
    if verb in ('push', 'fetch'):
        return not any(o.startswith(('+', ':')) for o in ops)
    return True


GH_READ = {('pr', 'view'), ('pr', 'list'), ('pr', 'checks'), ('run', 'view'), ('run', 'list'), ('issue', 'view'),
           ('auth', 'status')}
GH_READ_SPEC = _spec('q:R:L:s:A:B:H:t:', 'json= jq= repo= limit= state= author= base= head= template= comments')
# `gh api` only as a GET: no -f / -F / --field / --raw-field / -X / --method / --input in any spelling (exact list)
GH_API_SPEC = _spec('q:H:it:', 'jq= header= include paginate silent template= cache= hostname=')


def _gh_ok(args):
    """gh read forms only: pr view / list / checks, run view / list, issue view, auth status, and `api` GET."""
    if tuple(args[:2]) in GH_READ:
        return _opts(args[2:], GH_READ_SPEC) is not None
    if args[:1] == ['api']:
        return _opts(args[1:], GH_API_SPEC) is not None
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
        if not value or '..' in value.split('/'):
            return False
        path = os.path.normpath(value if os.path.isabs(value) else os.path.join(ctx['cwd'], value))
        if not os.path.basename(path).startswith('target'):
            return False
        rel = _root_rel(path, ctx['root'])
        if rel is not None:
            return '/' not in rel or bool(re.fullmatch(r"\.claude/worktrees/[^/]+/target[^/]*", rel))
        return bool(ctx.get('session')) and _scratch_rel(path, ctx['session']) is not None
    return True


def _ln_ok(args, ctx):
    """`ln -s <root>/<path> <worktree>/<path>`: the read-only link of a submodule checkout into a worktree."""
    if not _short_flags(args, 'snvT') or 's' not in ''.join(a[1:] for a in args if a.startswith('-') and a != '--'):
        return False
    ops = _operands(args)
    if len(ops) != 2 or any('..' in o.split('/') for o in ops):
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
    return _no_link(ctx['root'], os.path.dirname(link_rel))


def _script_outputs_ok(args, ctx):
    """A TEAM_BIN script's output files (`--svg`, `--out`, `--shots`) go only to team files or this session's scratch."""
    for j, a in enumerate(args):
        name, eq, value = a.partition('=')
        if name in SCRIPT_OUTPUTS:
            value = value if eq else (args[j + 1] if j + 1 < len(args) else '')
            if not _path_ok(value, ctx['cwd'], ctx, 'output'):
                return False
        elif a.startswith('--') and any(full.startswith(name) for full in SCRIPT_OUTPUTS):
            return False  # an abbreviation of an output option
    return True


def _profile_rows(root):
    """The guard and test command lines of the profile's Commands table, without a leading run-heavy.sh, that are
    themselves one literal simple command."""
    try:
        with open(os.path.join(root, '.vr-team', 'project-profile.md'), encoding='utf-8') as fh:
            text = fh.read()
    except OSError:
        return []
    section = re.search(r"^## Commands\s*$(.*?)(?=^## |\Z)", text, re.S | re.M)
    out = []
    for row in (section.group(1) if section else '').splitlines():
        cells = [c.strip() for c in row.strip().strip('|').split('|')]
        if len(cells) < 2 or not re.match(r"(?:guard|test)\b", cells[0], re.I):
            continue
        for span in re.findall(r"`([^`\n]+)`", cells[1]):
            span = re.sub(r"^\$\{?TEAM_BIN\}?/run-heavy\.sh\s+", '', span.strip())
            parsed = _simple_parts(span)
            if parsed and len(parsed[0]) == 1:
                out.append(parsed[0][0])
    return out


def _build_tool_ok(words, ctx):
    """A profile row's command: cargo as _cargo_ok, or a listed build / test tool with a build / test subcommand
    and only its listed options, where no argument names a team, `.claude/` or scratch path or a file git does
    not track (the leader writes `.vr-team/` and the profile itself, never tracked project files)."""
    if words[0] == 'cargo':
        return _cargo_ok(words[1:])
    tool = BUILD_TOOLS.get(words[0])
    if tool is None:
        return False
    subs, spec = tool
    rest = words[1:]
    if subs:
        if not rest or rest[0] not in subs:
            return False
        rest = rest[1:] if rest[0] != 'run' else rest[2:] if len(rest) > 1 else None
        if rest is None:
            return False
    ops = _opts(rest, spec)
    if ops is None:
        return False
    for a in ops:
        if '..' in a.split('/') or '.vr-team' in a or '.claude' in a:
            return False
        path = os.path.normpath(a if os.path.isabs(a) else os.path.join(ctx['cwd'], a))
        if _root_rel(path, ctx['root']) is None and (os.path.isabs(a) or _scratch_rel(path, None)):
            return False
        if '/' in a or os.path.exists(path):
            tracked = _git_quiet('-C', ctx['root'], 'ls-files', '--error-unmatch', '--', path)
            if not tracked or tracked.returncode != 0:
                return False
    return True


def _cargo_ok(args, read_only=False):
    """cargo [global options] <build|test|check|clippy|fmt --check|run --example|metadata> with listed options
    (no --fix, --manifest-path, --config, --target-dir, -Z, …) and no path argument; `read_only` allows only
    metadata."""
    rest = _opts(args, CARGO_GLOBAL, stop_at_operand=True)
    if not rest:
        return False
    toolchain = rest[0].startswith('+')
    sub, sub_args = (rest[1:2], rest[2:]) if toolchain else (rest[:1], rest[1:])
    if not sub or any('/' in a for a in sub_args):
        return False
    sub = sub[0]
    if read_only and sub != 'metadata':
        return False
    if sub not in ('build', 'test', 'check', 'clippy', 'fmt', 'run', 'metadata'):
        return False
    if '--' in sub_args:
        k = sub_args.index('--')
        head, tail = sub_args[:k], sub_args[k + 1:]
    else:
        head, tail = sub_args, []
    if _opts(head, CARGO_SPEC) is None or any(a.startswith('--') and a.split('=')[0] in ('--fix', '--allow-dirty')
                                              for a in tail):
        return False
    if sub == 'fmt':
        return '--check' in head
    if sub == 'run':
        return any(a == '--example' or a.startswith('--example=') for a in head)
    if sub == 'metadata':
        return all(a in ('--no-deps', '--format-version', '--offline', '--locked', '-q', '--quiet')
                   or a.isdigit() or a.startswith('--format-version=') for a in head) and not tail
    return '--check' not in head and '--no-deps' not in head


def _runner_ok(args, ctx):
    """What run-heavy.sh runs: cargo as _cargo_ok, or exactly a guard / test row of the profile's Commands table that
    _build_tool_ok accepts."""
    i = 0
    while i < len(args) and re.match(r"[A-Za-z_]\w*=", args[i]):
        if not _assign_ok(args[i], ctx):
            return False
        i += 1
    rest = args[i:]
    if not rest:
        return False
    if rest[0] == 'cargo':
        return _cargo_ok(rest[1:])
    return rest in _profile_rows(ctx['root']) and _build_tool_ok(rest, ctx)


def _root_rel(path, root):
    """`path` relative to the run root (either spelling of the root), else None."""
    for top in (root, os.path.realpath(root)):
        if inside(path, top):
            return os.path.relpath(path, top)
    return None


def _scratch_rel(path, session):
    """(session dir, relative path) for a path strictly inside this session's scratch dir (a folder named by the
    session id below a scratch root), else None. With session None, any path below a scratch root matches."""
    for top in _scratch_roots() | {'/tmp'}:
        if not inside(path, top) or path == top:
            continue
        if session is None:
            return top, os.path.relpath(path, top)
        parts = os.path.relpath(path, top).split(os.sep)
        if session in parts[:-1]:
            k = parts.index(session)
            return os.path.join(top, *parts[:k + 1]), os.path.join(*parts[k + 1:])
    return None


def _git_quiet(*args):
    try:
        return subprocess.run(['git', *args], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.SubprocessError):
        return None


def _path_ok(target, base, ctx, kind):
    """A literal path with no `..` and no link in any part, by kind: rm: inside this session's scratch dir, or a
    worktree's git-ignored target / target-* / dist / build folder that holds no tracked file; worktree:
    `.claude/worktrees/<name>` or inside this session's scratch dir; output: a team file or this session's scratch."""
    root, session = ctx['root'], ctx.get('session')
    if not target:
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
        if kind == 'output':
            return bool(TEAM_FILE.fullmatch(rel))
        build = BUILD_DIR.fullmatch(rel) if kind == 'rm' else None
        if not build:
            return False
        wt = os.path.join(top, build.group('wt'))
        ignored, tracked = _git_quiet('-C', wt, 'check-ignore', '-q', path), _git_quiet('-C', wt, 'ls-files', '--', path)
        return bool(ignored and ignored.returncode == 0 and tracked and tracked.returncode == 0 and not tracked.stdout.strip())
    if not session:
        return False
    scratch = _scratch_rel(path, session)
    return scratch is not None and _no_link(*scratch)


def _no_link(top, rel):
    cur = top
    for part in rel.split(os.sep):
        cur = os.path.join(cur, part)
        if os.path.islink(cur):
            return False
    return True


def _leader_cmd_ok(words, ctx, piped_in=False, nested=False):
    """One simple command of literal words: an allowlisted program with only its listed options."""
    i = 0
    while i < len(words) and re.match(r"[A-Za-z_]\w*=", words[i]):
        if not _assign_ok(words[i], ctx):
            return False
        i += 1
    words = words[i:]
    if not words:
        return not nested
    prog, args = words[0], words[1:]
    if _team_script(prog):
        if os.path.basename(prog) == 'run-heavy.sh':
            return not piped_in and not nested and (args == ['--status'] or _runner_ok(args, ctx))
        return _script_outputs_ok(args, ctx)
    if prog in SCRIPT_RUNNERS and args and _team_script(args[0]):
        return _script_outputs_ok(args[1:], ctx)
    if prog in READ_PROGRAMS:
        return _read_ok(prog, args)
    if nested or '/' in prog:
        return False
    if prog == 'cargo':
        return _cargo_ok(args, read_only=True)
    if prog == 'git':
        return _git_ok(words, ctx)
    if prog == 'gh':
        return _gh_ok(args)
    if prog == 'command':
        return len(args) == 2 and args[0] in ('-v', '-V')
    if prog == 'ln':
        return _ln_ok(args, ctx)
    if prog == 'rm':
        ops = _opts(args, _spec('rfRv', 'recursive force verbose'))
        return bool(ops) and all(_path_ok(t, ctx['cwd'], ctx, 'rm') for t in ops)
    return False


def bash_denied(data, root=None):
    """A leader Bash command that is not literal simple commands of allowlisted programs (see above)."""
    command = (data.get('tool_input') or {}).get('command') or ''
    root = os.path.abspath(root or find_root(data.get('cwd')) or data.get('cwd') or os.getcwd())
    ctx = {'cwd': os.path.abspath(data.get('cwd') or root), 'root': root,
           'session': re.sub(r"[^\w.-]", '', str(data.get('session_id') or '')) or None}
    parsed = _simple_parts(command)
    if parsed is None:
        return True
    parts, seps = parsed
    return not all(_leader_cmd_ok(words, ctx, piped_in=k > 0 and seps[k - 1] == '|') for k, words in enumerate(parts))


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
    if worker_session() and isinstance(data, dict):
        if data.get('hook_event_name') in ('Stop', 'UserPromptSubmit'):
            return  # a worker is not the leader: no leader turn checks
        data['agent_id'] = data.get('agent_id') or 'headless-worker'
        if not data.get('agent_type') and worker_role():
            data['agent_type'] = worker_role()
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
    # Native mode: before the run-root return, since a native board may be only `02_tasks-<feature>.md` (no
    # `02_tasks.md` for find_root); the path test itself names the board files.
    if native_board_denied(data):
        deny(NATIVE_BOARD_REASON)
        return
    if (active or worker_session() or os.environ.get(NATIVE_ENV) == '1') and settings_write_denied(data):
        deny(SETTINGS_REASON)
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
             "ride along. Stage named files: list them with `<absolute TEAM_BIN>/rule-checks.sh task-diff <id> --name-only`, then run `git -C <dir> add -- <named files>`. "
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
