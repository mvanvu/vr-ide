# Review S2-26e (commit 10f7ef0)

Verdict: APPROVED (2 minor findings)

## Findings
[minor] crates/vr-ide/src/remote/lifecycle.rs:473-487 — counts() keeps a Leave::Quit case nobody calls
Scenario: counts is called only with Leave::Place (leave_facts:496, ssh_conn/actions.rs:691,905). After the edit, counts(Quit) would return remote_terminals = 0, and the `leave == Leave::Quit` argument to doc_name is dead.
Fix: take `id: PlaceId` in counts and drop the Quit arms (in_leave stays: leave_when_saved still uses Quit).

[minor] crates/vr-ide/src/remote/lifecycle.rs:562 (answer_leave) / commands/dialog.rs:251 — Leave::Quit arms of RemoteLeave are dead
Scenario: the only constructor of DialogAction::RemoteLeave is ask_disconnect_place (Leave::Place). Removing ask_leave's Quit branch leaves the `Leave::Quit => app.exit_messages.push` arm in answer_leave unreachable. go(Quit)/in_leave(Quit) stay live through answer_quit -> leaving=Some(Quit) -> leave_when_saved.
Fix: optional, same task family: RemoteLeave(PlaceId) and answer_leave on a PlaceId. Not blocking.

## Behaviour check
- quit_work_text: old = ssh + (local = running - remote: quit_one/quit_many) + cleanup; new = ssh + running_parts(false) = same local sentence then cleanup, remote skipped. Same text and order for all inputs.
- running_message: running_parts(true) = remote, local, cleanup in the old order, empty -> None. Same.
- ask_leave Quit branch: callers are close_place_asking (Place id) only; ssh_conn/actions.rs and commands do not call it; no key binding or palette command reaches it (the quit path is app.quit -> ask_quit_connections / answer_quit, untouched). Quit prompts unchanged.
- Removed rleave keys: no use left in crates (src, tests, toml), docs/, README; no format!("rleave.…") built keys (all rleave uses are literal t/tf calls). No key list outside the toml files.
- Request/from_env: no remaining use; internal_vars still used (registry.rs per notes). Module doc updated.
- Scope: 8 files all on the row; item 7 (vi.toml spaces) correctly not applied.
- BASE-6: new docs describe present behaviour; no history wording. USER-21: none. USER-22: no stub or mention left.
- e2e_sshd.rs: reuses common::RealSshd/SshdSetup/keygen/sshd_missing; local Sshd/keygen/user removed. Not run by me (qc runs). The target is now `-p port 127.0.0.1` through the shared wrapper rather than a Host alias: reading only, I see no reason it fails; the notes report e2e_sshd 1/1 pass.

## after_key judgement
Not a correctness or security defect; a documented defence-in-depth gap.
- Reader: parse_master_config reads only `ssh -G` stdout (the user's own ssh config after Include/Match expansion), not remote-controlled text; ssh -G does not contact the server. Values cannot hold a newline, so a user/remote cannot forge a second line.
- split_whitespace also treats \x0b, \x0c and Unicode spaces as a leading separator, so "\x0bhostname h" matches key hostname and after_key yields "h". With no space or tab after the key ("\u{2003}hostname\u{2003}h") after_key gives "" and one_word refuses it (Malformed).
- Even if such a line were present, ssh -G always prints the real `hostname` line, so the `seen` check makes the pair Malformed (fail-closed); it could only matter if ssh printed none, which then fails as Missing.
- Optional hardening (not required): match the key with `line.split_once(SSH_SPACE)` instead of split_whitespace in parse_master_config so both use one splitter. uncertain: none.

## Files read
crates/vr-ide/src/commands/app.rs, commands/terminal.rs, i18n/en.toml, i18n/vi.toml, remote/connect.rs, remote/lifecycle.rs, crates/vr-remote/src/ssh/master.rs, crates/vr-remote/tests/e2e_sshd.rs (diff), plus tests/common/mod.rs (RealSshd API), dialog.rs and ssh_conn/actions.rs callers by grep.

## Rule check S2-26e
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 8 files, all row items |
| BASE-6 | pass | docs state present behaviour |
| BASE-16 | pass | RealSshd and running_parts shared; no new duplicate |
| BASE-20 | pass | greps: no use of removed keys, counts_text, Counts::is_empty, local_terminals, Request/from_env; no dynamic rleave keys; docs clean |
| BASE-56 | pass (2 minor) | counts/answer_leave keep dead Quit arms |
| USER-22 | pass | no stub or mention left |
| USER-21 | pass | none named |

## Quick pass 1 (commit b1cb168)
Verdict: APPROVED.
- Minor 1 closed: counts(app, id: PlaceId) counts the same terminals and unsaved docs as counts(Leave::Place(id)) did; both callers (leave_facts in lifecycle.rs and ssh_conn/actions.rs x2) updated; no other caller.
- Minor 2 closed: answer_leave's Keep-copy notice is app.info for every call; the only RemoteLeave value built is Leave::Place, so the removed exit_messages arm was unreachable. No behaviour change.
- Nothing new introduced.
- RemoteLeave left typed as Leave: acceptable (minor, no action). answer_leave/go still accept Leave::Quit, which leave_when_saved needs for the quit path; narrowing RemoteLeave to PlaceId would force test changes for no behaviour gain. Residual: answer_leave(Quit) would now show the kept-copy text through info, but no code path calls it that way.
