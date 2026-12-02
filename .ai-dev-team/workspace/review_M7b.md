# Review M7b: user-level override store (D2) and the native leader's snapshot

Branch team/m7b, commit 6771b78, diff `master...team/m7b`. Reviewer, read-only. I ran no build or test.

## Verdict: CHANGES_REQUESTED

The code meets SEC-M7 and SEC-M9. A hand-added or hand-edited entry cannot reach the leader. The grant goes only to the native leader. The settings are exact. No path reaches `.claude/settings*`, `~/.claude`, hooks or permissions. One major finding blocks approval: the notes have no rule-evidence section. Four smaller findings follow.

## Findings

[major] .ai-dev-team/workspace/04_dev_M7b.md — the notes have no `## Rule compliance` section
Scenario: gate step 5 says "per-ID table in the gate report". The notes hold no per-ID rows with evidence for AC-M12, SEC-M7, SEC-M9, USER-13, D125, BASE or COST, so no `pass` can be traced to evidence in the notes.
Fix: paste the gate's per-ID table, with the rule text and evidence, into the notes. This changes the notes only, not the code.

[minor / security low] crates/vr-ide/src/orch/mon_override.rs:603-607, 622 — the entry number overflows when someone adds a block by hand
Scenario: a hand-added heading `## OVR-4294967295 (x)` is dropped from the snapshot as expected, but its number feeds the `fold`. In `apply_d2`, `n` becomes `u32::MAX` and `next.next = n + 1` overflows. In a debug or test build this panics on the approve path (the M9 caller). In a release build it wraps to `next 0`. After that `parse_index` refuses every line (`n < next`), so each later `list`, `apply_d2` and `remove` returns `BadIndex`. Every override then disappears from every leader start until someone repairs the index by hand. The hash gate is meant to make hand edits harmless, and here a hand edit does damage.
Fix: in `heading_number`, treat a number above a sane bound (for example 1_000_000) as `Malformed`, and use `checked_add` for `next`, returning `BadField`/`TooLarge` on overflow. Add a test with that heading.

[minor] crates/vr-ide/src/ai/usage.rs (`rule_path`) and ai/mod.rs:1290 — the fail-closed refusal also drops the prose fallback's settings file
Scenario: a state path containing a character from `#!(){}` is refused (DM7b-4), for example `/home/u/My (work)/…` or a `$XDG_STATE_HOME` holding `#`. `usage_files` returns `None`, so the grant is retired and the leader starts on the prose path. But `usage_files` is not prepared again for that prose start. The prose leader therefore runs with no `--settings` at all: no `enabledPlugins` off-list (D118-6, AC-T9) and no statusLine usage, on every start. Refusing the native grant is right. Losing the plugin off-list is a new way to fall into an existing gap.
Fix: after `team_start::retire` in the "no settings file" branch, call `usage_files(app, tool, None, …)` again for the prose start. Also consider whether `#` and `!` in the middle of a path really need refusing (only `*?[]{}()\` and control characters change a rule). Add a test.

[low] crates/vr-ide/src/ai/spawn.rs:472 (`internal_vars`) — `VR_TEAM_OVERRIDES` is not on the list of variables stripped from children
Scenario: `start_run` sets or removes the variable for sessions it starts. But workers (`orch/worker.rs:609` `child_env`), the monitor, terminals and remote connect inherit vr-ide's own environment. If vr-ide itself was started from a shell that carries the variable (for example from inside a native leader's Bash), those children receive a path that vr-ide did not write. Today only the leader's SKILL Phase 0 reads the variable, so the impact is uncertain. The `mod.rs:1336` comment "an inherited value never reaches any other run" is wider than the code.
Fix: add `mon_override::ENV` to the `internal_vars` filter (`start_run` pushes its own value afterwards), or reword the comment.

[low, residual, no change required by SEC-M7] mon_override.rs:7-9 — the index is tamper-evidence only, not an integrity guarantee
Scenario: the entry hash is plain SHA-256, and the index sits in the same 0700 folder. Any process running as the user can write a block and a matching index line. That includes the leader's Bash after a user approval (the deny rules cover Edit and Write, not Bash) and a worker's allowed cargo build scripts. SEC-M7 only promises that a *hand-added* entry is left out, and the code delivers that.
Fix: none for M7b. Record it in the threat model as accepted residual risk, so M8/M9 never present a "kept" entry as user-approved beyond that.

## Points checked and passed

- **File safety:**
  - `open_team` and `open_dir_at` open folders no-follow, check the owner and refuse a folder others can write.
  - `read_capped` opens no-follow, non-blocking (a FIFO is refused), checks the owner and caps at 64 KiB + 1.
  - `write_atomic` checks the target with lstat, writes a temp file with `O_EXCL|O_NOFOLLOW` and mode 0600, fsyncs it, renames it and fsyncs the folder.
  - The lock is an flock on a 0600 file that is never opened through a link.
  - The index is written first and rolled back if the file write fails.
- **Index gating:**
  - A block is kept only when its number and the SHA-256 of its exact text both match an index line.
  - A duplicate, a malformed heading or an over-cap block is reported as dropped.
  - `render_override` indents every continuation line of `new`, so no `## OVR-` line can be injected.
- **Snapshot:**
  - The run folder is checked by `check_run_dir`.
  - The file is 0400, created with `O_EXCL|O_NOFOLLOW`, and a link already at that name is unlinked, never followed.
  - It is a copy, and `SnapshotFile::drop` removes it, including on every refusal path.
- **Grant:**
  - `--append-system-prompt`, `VR_TEAM_OVERRIDES` and `Read(<snapshot>)` are given only when a grant exists. A grant exists only for claude with `Kind::Team`.
  - The prose leader and an ordinary claude session get none of them; the variable is removed from their environment.
  - The value begins with HEADER, so claude cannot parse it as a flag. 64 KiB is below `MAX_ARG_STRLEN`.
- **Settings:**
  - The allow list is exactly `[TEAM_ALLOW, Read(//snapshot)]`.
  - The deny list is exactly `Edit(//<state>/team/**)` and `Write(//<state>/team/**)`, and it is always present for the native leader.
  - Glob characters and control characters in the path are refused.
  - The tests assert all of this.
- **SEC-M9:** the module never names `.claude`, settings, hooks or permissions (there is a grep test). `usage.rs` writes only its own `--settings` file.
- **`place_audit` widening:** acceptable and consistent with the existing `mon_store`/`mon_digest` entries. The module takes only `<state>` and the run folder, never a workspace path. Its only caller is `start_run` behind a grant, which a remote window never gets. The M9 callers must stay local-only.
- **USER-13:** code does the gating, the delivery through argv, the fail-closed choice and the numbering. The model only reads text.
- **D125:** `target-m7b` is kept. I read no account store, `~/.claude` or `~/.ssh`.

## Rule check M7b

| Rule | Result | Evidence |
|---|---|---|
| AC-M12 | pass | `HEADER` matches word for word (test `the_header_is_the_ranking_text_of_ac_m12`). The flag, variable, Read allow and deny are in `start_run` and `prepare_leader`. The index gate, "dropped: hash not in index", the proposal file and folder-move tests are present. `monitor_status` delivery is left to M5b and the view to M8/M9. |
| SEC-M7 | pass | The checks above; the red proofs R1–R3 failed as expected in qa-artifacts/M7b/red*.log. |
| SEC-M9 | pass | `the_module_never_names_a_settings_or_hooks_path`; usage.rs writes only vr-ide's own `--settings`. |
| USER-13 | pass | Delivery by code, not by a tool call or the model. |
| D125 | pass | The notes keep target-m7b; no store was read. |
| BASE-2 | pass | Contract change (deny added) updated in `team_native_tests::assert_native`. |
| BASE-9 | pass | Fields validated at the boundary (`check_at`, `check_origin`, `check_id`, `usable_sid`, `rule_path`). The overflow finding is minor. |
| BASE-16 | pass | Reuses `sha256_hex`, `check_run_dir`, `check_approval` and `render_override`. |
| BASE-4 (evidence) | fail | No `## Rule compliance` section in the notes (the major finding). |
| COST | n-o | Nothing cost-related is observable in this diff. |

## Files read

- crates/vr-ide/src/orch/mon_override.rs: read
- crates/vr-ide/src/orch/mon_override_tests.rs: read (the parts named above)
- crates/vr-ide/src/ai/usage.rs: read (diff)
- crates/vr-ide/src/ai/usage_leader_tests.rs: read (the prose, settings and refusal tests)
- crates/vr-ide/src/ai/mod.rs: read (diff and the surrounding `start_run`)
- crates/vr-ide/src/ai/team_native_tests.rs: read
- crates/vr-ide/src/place_audit_tests.rs: read
- Followed into: mon_validate.rs `render_override`, spawn.rs `native_args`/`internal_vars`, worker.rs `child_env`/settings, mon_store.rs `repo_key`.

Project files written: this report only.

---

# Round 2: fix round 1 (a9bb886, diffed against 6771b78)

## Verdict: APPROVED

All four round-1 findings are fixed, and the fix round opens no new problem.

| Round-1 finding | Status | Evidence |
|---|---|---|
| [major] no `## Rule compliance` section in the notes | closed | 04_dev_M7b.md now has `## Fix round 1` and `## Rule compliance`, with a row per ID that quotes the rule and gives its evidence. |
| [minor] entry number overflows | closed | `heading_number` treats a number above `MAX_ENTRY_NUMBER` (1_000_000) as `Malformed`, so it never feeds `next`. `apply_d2` uses `checked_add`, so a hand-set `next 4294967295` gives `BadField`, with no wrap and no panic. Test `a_hand_added_huge_entry_number_is_harmless` covers both cases. |
| [minor] the prose fallback loses its settings file | closed | ai/mod.rs prepares `usage_files(app, tool, None, …)` again after `retire`. The test with the state folder `My (work)` asserts that `--settings` is present and that it carries no permissions, no override argv and no override env. |
| [low] `VR_TEAM_OVERRIDES` is inherited by children | closed | It is now in `spawn::internal_vars`, which also feeds worker `child_env`, terminals, remote and login. vr-term applies `env_remove` before `opts.env` (vr-term/src/terminal.rs:351-356), so the native leader's own value still arrives. The test checks that an exact-name match is stripped and that `VR_TEAM_OVERRIDES_X` is kept. |

## Allowing `#` and `!` in the middle of the path

The change is safe to keep; I do not ask for a revert. My reasoning:

- In every pattern dialect claude's Read/Edit rules could be using, these two characters mean something only in two places:
  - **At the start of the pattern:** `#` starts a comment in gitignore, node-ignore and minimatch, and a leading `!` negates the pattern in all of them and in picomatch.
  - **In front of `(` or inside `[…]`:** extglob `!(…)` and the class `[!…]` in minimatch and picomatch.
- `rule_path` always starts the pattern with `//`, and it still refuses `( ) [ ] { } * ? \` and control characters. That leaves both characters no position where they could mean anything, so they are literal.
- The failure mode if this reading were wrong is limited:
  - The rule would not match. That fails open only for the defence-in-depth deny on `<state>/team/**`, and only for a state path that contains `#` or `!`.
  - The real control, the index-hash gate, does not depend on the rule.
  - The allow side, `Read(<snapshot>)`, would only fail closed.

The developer did not check this against the real claude, and I could not either. **Recommendation (not blocking):** at sign-off, QC can confirm with one throwaway probe: a temp HOME, a state folder named `a#b!c`, and a native leader asked to Write under `<state>/team`, which should be denied.

## New in this round: note, not a finding

When the native grant is refused, the prose leader that starts instead gets no workspace grant. `granted` was computed as `None` because a grant existed at that point, whereas an ordinary prose start gets `roots::for_session`. This is stricter, not looser, and the path is rare. Leave it, or recompute `granted` if the leader prefers the two starts to behave the same.

## Rule check M7b (round 2)

| Rule | Result | Evidence |
|---|---|---|
| AC-M12 | pass | Unchanged since round 1; the fix-round tests are green per fix1/lib.log (2758 passed). |
| SEC-M7 | pass | The index gate is unchanged, and a hand edit can no longer break the index. The deny rule is still emitted for `#`/`!` paths (test). |
| SEC-M9 | pass | The round adds no path to settings, hooks or `~/.claude`. |
| USER-13 | pass | The prose fallback and the env stripping are decided by code. |
| D125 | pass | `target-m7b` kept; no store read. |
| BASE-4 | pass | `## Rule compliance` present, with red proofs and gate logs in fix1/. |
| BASE-9 | pass | Bounded heading number, `checked_add`. |

## Files read (round 2)

- crates/vr-ide/src/orch/mon_override.rs: read (diff)
- crates/vr-ide/src/orch/mon_override_tests.rs: read (diff)
- crates/vr-ide/src/ai/usage.rs: read (diff)
- crates/vr-ide/src/ai/usage_leader_tests.rs: read (diff)
- crates/vr-ide/src/ai/mod.rs: read (diff)
- crates/vr-ide/src/ai/spawn.rs: read (diff)
- Followed into: vr-term/src/terminal.rs:335-356 (the order in which env is applied).

Project files written: this report only.
