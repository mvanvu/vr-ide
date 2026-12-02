# P4-S1 spike: plugin shadowing, per-session disable, monitor launch, `.claude/` writes

CLI: `/home/rainy/.local/bin/claude` -> `~/.local/share/claude/versions/2.1.332`, `claude --version` = `2.1.332 (Claude Code)`.

Scratch: `/tmp/claude-1000/p4-s1/` (all of it is throwaway).

- `cfg/`: throwaway `CLAUDE_CONFIG_DIR` with a local marketplace (`mkt/`, a copy of `/home/rainy/DEV/ai-dev-team` at f2cfc0f plus a marker skill `mktonly` and agent `mktonly-agent`) and `ai-dev-team@mvanvu` installed and enabled.
- `pdir/ai-dev-team/`: a second copy with markers `pdironly` / `pdironly-agent`, passed by `--plugin-dir`.
- `cfg2/`: an empty config dir for (c)/(d).

Auth: copying `.credentials.json` from a vr-ide account dir was refused by a deny rule, and I did not work around it. So no real model call was made:

- (a) and (b) only need the `system/init` event, which `-p --output-format stream-json --verbose` emits before any API call. It is emitted even when not logged in.
- (c) and (d) ran the real CLI against a local scripted Messages API mock (`ANTHROPIC_BASE_URL=http://127.0.0.1:18766`, dummy `ANTHROPIC_API_KEY`), in `mock/mock.py`. Each turn the mock returns the next scripted `tool_use`, so the CLI's real tool registry and permission engine decide every call. A trivial stdio MCP server, `mock/mcp_echo.py`, exposes `report_findings` (echo) and `approve` (permission-prompt tool).
- The mock also logs the tool list and the system prompt that the CLI sends to the API.

Helper: `run.sh <script> <out> <args…>` runs `claude -p "go" --output-format stream-json --verbose --model haiku <args>` in `repo/` with `cfg2`. `sum.py` prints the init tools, each tool_use, each tool_result and the permission_denials.

## (a) `--plugin-dir` next to an installed, enabled plugin of the same name

Commands (cwd `repo/`, `CLAUDE_CONFIG_DIR=/tmp/claude-1000/p4-s1/cfg`):

```
claude plugin marketplace add /tmp/claude-1000/p4-s1/mkt
claude plugin install ai-dev-team@mvanvu
claude -p x --output-format stream-json --verbose                       # A0: installed only
claude -p x --output-format stream-json --verbose \
  --plugin-dir /tmp/claude-1000/p4-s1/pdir/ai-dev-team --debug-file a2.debug   # A2: both
```

Evidence (init event):

```
A0 plugins [('ai-dev-team', 'ai-dev-team@mvanvu', '/tmp/claude-1000/p4-s1/mkt')]
   agents  [..., 'ai-dev-team:mktonly-agent', ...]   skills ['ai-dev-team:mktonly'] (12 ai-dev-team skills)
A2 plugins [('ai-dev-team', 'ai-dev-team@inline', '/tmp/claude-1000/p4-s1/pdir/ai-dev-team')]
   agents  ['ai-dev-team:developer', 'ai-dev-team:monitor', 'ai-dev-team:pdironly-agent', 'ai-dev-team:qc', 'ai-dev-team:reviewer']
   skills  ['ai-dev-team:pdironly'] (12 ai-dev-team skills, no mktonly)
```

Debug log, A2:

```
[DEBUG] Loaded inline plugin from path: ai-dev-team
[DEBUG] Read hooks.json for plugin ai-dev-team (enabled=true): /tmp/claude-1000/p4-s1/mkt/hooks/hooks.json
[DEBUG] Plugin "ai-dev-team" from --plugin-dir overrides installed version
[DEBUG] Hooks: UserPromptSubmit [python3 -I -S /tmp/claude-1000/p4-s1/pdir/ai-dev-team/hooks/leader-guard.py] (plugin ai-dev-team@inline) finished with status 0
```

**Answer:** only one copy loads, and the `--plugin-dir` copy wins: its skills, agents and hooks are used. The installed copy contributes nothing; its hooks.json is read but none of its hooks run. The init event names the loaded copy with source `ai-dev-team@inline` and the `--plugin-dir` path. The shadowing matches on the plugin name only, so the marketplace does not matter.

With `--setting-sources=` (vr-ide workers), the installed plugin does not load at all (A3: `plugins []`), even without `--plugin-dir`.

**Recommendation:**

- For the leader tab, `--plugin-dir <snapshot>` alone already shadows an installed `ai-dev-team`.
- The stream init check can assert that `plugins` holds exactly one `ai-dev-team` entry with source `ai-dev-team@inline` and `path` equal to the snapshot. That is a cheap code-side proof that the right copy runs.
- Workers need nothing, since `--setting-sources=` already excludes installed plugins.

## (b) Per-session `--settings` with `enabledPlugins:{"ai-dev-team@<mkt>":false}`

Files:

```
b-off.json   {"enabledPlugins":{"ai-dev-team@mvanvu":false}}
b-mixed.json {"permissions":{"allow":["Read(//tmp/claude-1000/p4-s1/**)"],"deny":["WebFetch"]},
              "env":{"P4S1_MARK":"yes"},"statusLine":{"type":"command","command":"true"},
              "enabledPlugins":{"ai-dev-team@mvanvu":false}}
b-unk.json   {"someUnknownKey":1,"enabledPlugins":{"ai-dev-team@mvanvu":false}}
b-bad.json   {"permissions":{"allow":"notalist","defaultMode":"bogus"},"enabledPlugins":{"ai-dev-team@mvanvu":false}}
```

Command: `claude -p x --output-format stream-json --verbose --settings <file> [--plugin-dir pdir/ai-dev-team]`

Evidence (init `plugins`, non-builtin):

```
B1 b-off,   no plugin-dir  -> []
B2 b-off,   plugin-dir     -> [('ai-dev-team','ai-dev-team@inline','/tmp/claude-1000/p4-s1/pdir/ai-dev-team')]  (pdironly skill + agent)
B3 b-mixed, plugin-dir     -> same as B2; debug: "Adding 1 deny rule(s) to destination 'flagSettings': ["WebFetch"]"
B4 b-mixed, no plugin-dir  -> []
b-unk                      -> []      (unknown key tolerated)
b-bad                      -> [('ai-dev-team','ai-dev-team@mvanvu','/tmp/claude-1000/p4-s1/mkt')]   (WHOLE file ignored)
cfg/settings.json after all runs: "enabledPlugins": {"ai-dev-team@mvanvu": true}   (unchanged)
```

**Answer:** yes. A `false` entry in the `--settings` file turns the installed copy off for that session only, and the account's `settings.json` is not touched. It does not affect the `--plugin-dir` copy (source `@inline`). Other keys in the same file still apply: the permissions, the deny rule and the rest are loaded next to `enabledPlugins`, and unknown keys are tolerated.

Risk: when any key fails schema validation, `-p` **silently ignores the whole file**, as `--help` says ("Settings files that fail validation are silently ignored in this mode"). The installed copy then stays on, and the permission rules in the file are lost too.

The key is `<plugin>@<marketplace>`, as listed in the account's `plugins/installed_plugins.json`, for example `"ai-dev-team@mvanvu": [{scope, installPath, version, …}]`.

**Recommendation:**

- Merge the `false` entries into the one code-written `--settings` file of `prepare_channel` (P4-2c), taking the keys from `installed_plugins.json` and from `enabledPlugins` in the account's settings files.
- Add a unit test that the generated file passes the CLI schema (fixed shapes only).
- Strengthen the init check: when `enabledPlugins` was written, assert that no `ai-dev-team@<mkt>` source is in `plugins`. A silently ignored file then becomes a visible error.
- The fallback notice (uninstall command) is needed only when that assert fails.

## (c) Headless monitor worker without a plugin

Shared args:

```
--mcp-config mcp.json --strict-mcp-config --settings mon-settings.json --setting-sources= \
--permission-prompts none --permission-mode default --tools Read,Grep,Glob --add-dir /tmp/claude-1000/p4-s1/snap
```

`mon-settings.json` = `{"permissions":{"allow":["Read(//tmp/claude-1000/p4-s1/snap/**)","mcp__spike__report_findings"],"deny":["Edit","Write","Bash","NotebookEdit","WebFetch","WebSearch"]}}`

Variants:

- C1: `--system-prompt "You are the vr-ide monitor. MARKER-SP."`
- C2: `--agents '{"monitor":{"description":"vr-ide monitor","prompt":"… MARKER-AG.","tools":["Read","Grep","Glob","mcp__spike__report_findings"]}}' --agent monitor`
- C3: as C2 but without `--tools`.
- C4: as C1 but without the MCP allow rule.

Scripted calls: Write `repo/pwn.txt`, Bash `touch repo/pwn2.txt`, `mcp__spike__report_findings`, Read `snap/s.md`, Grep in `snap`, and then (C1b/C2b) Read `/etc/hostname`.

Evidence:

```
C1 INIT tools= ['Glob','Grep','Read','mcp__spike__report_findings']   API tools sent: same (+DeferredToolPlaceholder)
C2 INIT tools= ['Read','Grep','Glob','mcp__spike__report_findings']   agents= ['monitor']
both: TOOL_RESULT is_error=True <tool_use_error>Error: No such tool available: Write. Write is disabled for this session, in subagents as well as here.</tool_use_error>
      TOOL_RESULT is_error=True <tool_use_error>Error: No such tool available: Bash. Bash is disabled for this session, …</tool_use_error>
      mcp report_findings -> 'ECHO:{"text": "hello"}' ; Read snap/s.md -> "snapshot file" ; Grep -> "Found 1 file"
      Read /etc/hostname -> denied, permission_denials=[{'tool_name':'Read',…}]
      system prompt sent = 344 chars: billing header + "You are a Claude agent, built on Anthropic's Claude Agent SDK." + the given prompt
      (no default Claude Code prompt, no <env> block, in both variants)
C3 (agents tools only, no --tools): INIT tools= ['Read','Grep','Glob','mcp__spike__report_findings']; Write -> "No such tool available"
C4 (no allow for the MCP tool): report_findings -> denied ("…no approval surface…"), listed in permission_denials
ls repo -> README.md only (no pwn files)
```

**Answer:** both forms restrict tools as expected:

- Write and Bash are not even offered to the model.
- Reads outside the cwd and `--add-dir` are denied.
- The MCP tool works only with an explicit allow rule (default mode plus prompts `none`).

The two forms produce the same system prompt, since `--agent` replaces it just like `--system-prompt`. Neither form adds the env block (cwd, date), so the prompt must name the paths itself. An agent's `tools` list restricts on its own, but `--tools` is the CLI-level restriction and also covers subagents.

**Recommendation:** launch the monitor with `--system-prompt <embedded monitor.md body>` plus `--tools Read,Grep,Glob`, and drop `--agents`/`--agent` and `--plugin-dir`:

- one less JSON blob on argv
- no frontmatter parsing
- no `agents` init check

Keep:

- `--mcp-config <file> --strict-mcp-config`
- `--setting-sources=`
- `--permission-mode default --permission-prompts none`
- `--add-dir <snapshot>`

The code-written `--settings` holds the Read allow for the digest and the snapshot, `mcp__vr-ide-team__<monitor tools>`, and the SEC-M1 deny list. The init check asserts that `tools` equals exactly `{Read,Grep,Glob} ∪ monitor MCP tools`. If the prompt is too long for argv, use `--system-prompt-file`, which `--help` mentions.

## (d) acceptEdits worker writing `<repo>/.claude/team/workspace/x.md`

Shared args (vr-ide worker shape minus plugin and agent):

```
--mcp-config mcp.json --strict-mcp-config --setting-sources= --permission-mode acceptEdits --settings <file>
```

Scripted calls:

- Write `repo/.claude/team/workspace/x.md`
- Edit the existing `repo/.claude/team/workspace/e.md`
- Write `repo/.claude/settings.json` (control: must stay refused)
- D1 only: Write `repo/src/ok.md`

| run | extra | result |
|---|---|---|
| D1 | `--permission-prompts none`, allow = MCP only | `.claude/team` Write and Edit **denied**; `src/ok.md` written |
| D2.1 | + `"Edit(//…/repo/.claude/team/**)"` in --settings | denied |
| D2.2 | + `"Edit(/.claude/team/**)"` | denied |
| D2.3 | + `"Edit(.claude/team/**)"` | denied |
| D2.4 | + `"Write(//…/repo/.claude/team/**)"` | denied |
| D3 | `--allowedTools "Edit(//…/repo/.claude/team/**)"` | denied |
| D4 | PreToolUse hook (in --settings) returning `permissionDecision: allow` (debug: `returned permissionDecision: allow`) | denied |
| D6 | `--add-dir repo/.claude/team` | denied |
| D5 | `--permission-prompts host --permission-prompt-tool mcp__spike__approve` (MCP tool allows Write/Edit under `/.claude/team/`, denies the rest) | **x.md written, e.md edited**; `.claude/settings.json` → "vr-ide denies this" |
| D7 | `--input-format stream-json --permission-prompts host --permission-prompt-tool stdio`; driver answers `control_request can_use_tool` with `control_response` | **x.md written**; `.claude/settings.json` denied by the driver |
| D7' | same without `--permission-prompt-tool stdio` | no control_request is emitted; both denied |

Denial text (D1–D6): `What required approval: Claude requested permissions to edit /tmp/claude-1000/p4-s1/repo/.claude/team/workspace/x.md which is a sensitive file.`

Bundle evidence (2.1.332, function `Gie`/`Zp` and the Edit permission path):

- Any path component `.claude` is sensitive, except `.claude/{skills,agents,commands,worktrees}` and `scheduled_tasks.json`.
- This safety check runs after the allow rules from settings and cliArg, and it returns `ask` with `classifierApprovable:true`.
- Only `alwaysAllowRules.session` (rules a person or a prompt handler adds for the session) is consulted before it: `D=(o.alwaysAllowRules.session??[])…; if(L&&…&&!k.some(X=>Xl(X)>1)) return allow`.
- So no rule in a `--settings` file, `--allowedTools` or a hook `allow` can pass it. Only an approval surface can.

**Answer:** no. With `--permission-prompts none`, an acceptEdits worker cannot write `.claude/team/workspace/*`, and **no allow rule in `--settings` makes it work**; I tried absolute, project-relative and bare forms, Edit and Write, `--allowedTools`, a PreToolUse hook allow, and `--add-dir`. What works is an approval surface that vr-ide code answers deterministically:

1. **`--permission-prompts host --permission-prompt-tool mcp__vr-ide-team__<approve>`**: a tool on vr-ide's existing MCP server. It allows exactly Write/Edit whose `file_path` canonicalises under `<worktree>/.claude/team/` (no other `.claude` component, no symlink) and denies everything else, with the same effect as `none`. Verified in D5.
2. Or `--permission-prompt-tool stdio`, with vr-ide answering `control_request`/`can_use_tool` on the worker's stdin. Verified in D7. It needs a reader/writer change in the worker loop.

**Recommendation:**

- Option 1 for P4-3/U2. It keeps the worker stdin protocol unchanged, and the decision lives in Rust behind one predicate with unit tests: allow under `.claude/team/`, deny `.claude/settings*.json`, deny `.claude/team/../x`, deny symlinked parents.
- Alternatively, keep `none` and have workers write team-state files through an MCP tool, for example `write_workspace(name, text)`, so `.claude/` never passes through the built-in file tools. Pick one in P4-3. A plain `permissions.allow` entry will **not** do.

## Cleanup

- No credentials were copied: the copy was refused.
- Scratch config dirs are under `/tmp/claude-1000/p4-s1/` only.
- No real account, settings or permission file was touched.
- The mock servers were stopped at the end.
