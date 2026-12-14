# Review FR-JUMP (diff 002706bf..ffabdf44)

Brief questions: (a) the walk is sound. Only a same-uid peer whose stat parent chain (or, under hidepid, the master's children lists) reaches the registered master within 8 hops is reported. Siblings, reparented orphans (ppid becomes the subreaper or 1, so the walk ends at pid <= 1) and other processes that know the token are closed and not reported. Pid reuse is caught by the accept == admit parent check. The master's own child path (parent == master) is unchanged. The walk is bounded at 8 levels and 256 lists. (b) A JumpHost `Replier` has `stream: None`, so `secret` and `confirm` cannot write anything. The stream is dropped inside `poll`, so the client gets EOF and exits 1 (askpass_child `read_reply` -> `output` None) with no wait. (c) Grants: pass. (d) The generic S5 body on auto-reconnect is acceptable: it still points to a terminal and stops automation. Keep it as a gap. (e) The red proofs A-E match the tests. F16 asserts the row and the en jump body.

## Findings

[major] crates/vr-ide/src/ssh_conn/registry.rs:761 (with :929) — a jump refusal masks the master's real failure
Scenario: the jump ssh asks one prompt (for example an encrypted key's passphrase), the refusal is ignored and the jump logs in with another key. The master then gets its own Password prompt and the stored stale password, and the master exits AuthFailed. The first verdict wins, and `outcome` puts it in place of `fail_of`, so the row says "server asked for input" with the jump-host body instead of `Rejected(Password)`. The user never gets the update-password path, so every Connect fails the same way. The same masking hits a master's own DefaultAuth or NotAsked refusal after a jump refusal.
Fix: a master's own prompt shows that the jump connection is up. In `on_question`, when `q.class != JumpHost` and `a.verdict` is `NeedsInput { jump: true }`, clear the verdict before deciding. Add an attempt test: JumpHost, then Password granted, then AuthFailed -> `Rejected(Password)`.

[major] crates/vr-ide/src/commands/ssh_dialogs.rs:569 / UI spec l.589 (REAL) — every jump prompt is called a password
Scenario: this is the first connect through a jump host that is not in known_hosts yet. StrictHostKeyChecking defaults to `ask` for the ProxyJump ssh, and SSH_ASKPASS_REQUIRE=force sends its host-key question to askpass. vr-ide reports JumpHost, the jump fails, and the S5 body says "asked for a password ... use a key or agent for the jump host". A key or agent does not fix this case. Before this task the same case showed "host key unknown" (from the jump's "Host key verification failed." line).
Fix (leader or user decides): (1) Make `jump_body` generic in en and vi, for example "asked for input (a password or a host key confirmation) ... sign in to the jump host once from a terminal, or use a key or agent for it". This is a UI-spec and i18n text change only. (2) Or, in `admit`, match only the existing strict host-key pattern on the jump text in place, without keeping or showing it, and add a second body. That is more code and needs a SEC-S2-16 note.

[minor] crates/vr-ide/src/ssh_conn/askpass.rs:745 + connector.rs:229/244 — the "verdict before refusal" ordering no longer holds on the restart thread
Scenario: the jump stream closes inside `poll`, before `answer()` records `LoginStop::NeedsInput`. If the jump ssh and the master end first (a window of microseconds), the restart shows as a network failure. The retry count stays within the 3-retry limit and no secret is involved (uncertain, timing only). The registry path is safe because poll and `on_question` run in the same `step`.
Fix: keep the stream in a JumpHost `Replier` but make `secret` and `confirm` fail without writing, so that only `refuse` or drop closes it. Or set the restart verdict on JumpHost before `poll` returns.

[minor] crates/vr-ide/src/ssh_conn/askpass_tests.rs:600-645 (BASE-16) — `TreeProc` duplicates `FakeProc` (l.441)
Fix: replace `FakeProc` with `TreeProc` (FakeProc = TreeProc with no fixed parents).

## Files read
- git diff 002706bf ffabdf44 (all 6 files)
- askpass.rs at ffabdf44 l.350-470, 470-540, 600-860
- registry.rs l.290-320, 583-640, 700-800, 880-945
- connector.rs l.170-262
- askpass_child.rs l.1-90
- attempt.rs l.690-720
- vr-remote ssh/master.rs l.505-540
- askpass_tests.rs l.425-475
- UI spec F16 l.121/165/589/897
- threat model SEC-S2-15..19
- dev notes, briefs, decisions D-SSH2-53

## Rule check FR-JUMP
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | The stored secret goes only to the master's own prompt. The JumpHost replier has no stream (askpass.rs:745, test `a_jump_hosts_prompt_is_reported_and_closed_without_a_reply`) |
| SEC-S2-15 | pass | Token, uid and the stable-parent check are unchanged. The master-child grant still needs parent == master. Non-descendants are closed unreported (`a_peer_far_below_the_master_or_outside_it_is_closed`) |
| SEC-S2-17 | pass | JumpHost leaves `host_key_asked` and `secret_asked` untouched (`grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own`) |
| SEC-S2-19 | pass | Gives 0 secrets to a jump prompt (flow_err and attempt tests count `secret:` = 0), stays within 1 grant, retries none (plans == 1) |
| USER-13 | pass | The classification and the mapping are made in code |
| USER-21 | pass | Only placeholders (`box.example`, `/home/dev`, pids 4242/4300) |
| USER-22 | pass | `git grep FR-JUMP crates` at ffabdf44 finds nothing |
| REAL | fail | The S5 body says "password" for a jump host-key prompt (major finding 2). The tests use the real AskpassServer and real /proc |
| BASE-3 | pass | The notes' red proofs A-E match the assertions in the tests |
| BASE-16 | pass (minor) | Reuses `Fail::NeedsInput{jump}` and `jump_body`. TreeProc and FakeProc overlap (minor finding) |

CHANGES_REQUESTED

## Re-check fix 1 (diff ffabdf44..de2805c1)

Earlier findings:
1. [major] Jump verdict masks the master's failure: **fixed**. `registry.rs` `on_question` clears `NeedsInput { jump: true }` when the master's own prompt arrives (`q.class != JumpHost`, after the stale-attempt check). Test `attempt_tests::a_jump_refusal_gives_way_to_the_masters_own_failure` covers Rejected(Password) and NeedsInput{jump:false}.
2. [major] Every jump prompt was called a password: **fixed** per D-SSH2-64. The en `jump_body` matches UI spec l.589 word for word, and vi was updated. F16, `other_classes` and a new 80x24 en+vi fit test assert it.
3. [minor] Verdict before refusal on the restart thread: **fixed**. The jump `Replier` keeps its stream, so `connector.rs:229` ("verdict before refusal") holds again.
4. [minor] TreeProc duplicated FakeProc: **fixed**. FakeProc is removed.

New state:
- **Lingering open stream:** none.
  - Every `Question` is consumed in the same call that polls it (`registry.rs:620` → `on_question`, `connector.rs:201` → `answer`).
  - Both paths reach `let _ = q.reply.refuse()`: through the stale-attempt branch or through `Decision::Refuse(JumpHost)`.
  - A JumpHost decision never takes the `host_key` or `secret_wait` holders.
  - On quit or on an error the `Replier` is dropped, and dropping closes the stream.
- **Writes:** none. `send` is the only path that writes. For a jump replier it returns `NotConnected` before it touches the stream, and the consumed `self` then closes the stream. A jump `refuse` only calls `shutdown`.
- **Can clearing the verdict lose a real jump failure?** No. ssh asks the master's own prompts (host key, password, passphrase, keyboard-interactive) only after key exchange with the saved host, and key exchange needs the full ProxyJump chain to be up. A master prompt therefore proves the jump connection worked. If the master then fails for another reason (drop, rejected password), that is the true cause and it is what the row shows. A jump prompt cannot come after a master prompt in the same attempt.

New finding:
[minor] `$TEAM_WS/02_ui-spec-ssh2.md:897` (spec doc, leader) — the i18n table still lists the old en and vi `jump_body` ("asked for a password"). That disagrees with l.589 and with the shipped toml.
Fix: copy the D-SSH2-64 en and vi text into the l.897 row.

## Files read (re-check)
- git diff ffabdf44 de2805c1 (all 8 files)
- attempt.rs l.40-135 at de2805c1
- UI spec l.589 and l.897
- decisions D-SSH2-64
- dev notes "## Fix round 1"

## Rule check FR-JUMP (re-check)
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | The stored secret goes only to the master's own prompt. The jump replier never writes (`send` guard). Test `a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written` |
| SEC-S2-15 | pass | Admit, token and parent checks are unchanged in this round |
| SEC-S2-17 | pass | Grants unchanged. A jump prompt does not use up the host-key question |
| SEC-S2-19 | pass | 0 secrets to a jump prompt (canary gets NotConnected, 0 bytes read). Stays within 1 grant. The restart verdict is now set before the close |
| USER-13 | pass | The verdict choice is made in code (`on_question`) |
| USER-21 | pass | Only placeholders in the new tests |
| USER-22 | pass | FakeProc is fully removed. No leftover FR-JUMP notes |
| REAL | pass | The jump body is generic and accurate for host-key and password prompts (D-SSH2-64). en and vi fit 80x24 |
| BASE-3 | pass | Tests were red first, plus mutations M1, M2, M3 and M4b with the expected messages (notes r2 and r5) |
| BASE-16 | pass | One ProcView fake left (TreeProc) |

APPROVED
