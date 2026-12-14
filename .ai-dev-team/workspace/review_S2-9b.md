# Review S2-9b — Askpass classify + grant policy (code + security)

Scope: `git -C .worktrees/s2-9b diff d3e5d729 a29f9555` (askpass.rs, askpass_tests.rs, tests/askpass_child.rs).
I checked the prompt format strings against the installed client (`strings /usr/bin/ssh`, OpenSSH_9.6p1, the spike's version).

## Findings

[major] crates/vr-ide/src/ssh_conn/askpass.rs:216 — Passphrase prompt never matches an identity path longer than 100 bytes
Scenario: ssh builds this prompt as `"Enter passphrase for key '%.100s': "` (format string in /usr/bin/ssh, OpenSSH 9.6p1), so it cuts the path to 100 bytes. A Key connection whose absolute identity path is 101 bytes or longer (a key under a deep project or home folder) gets the cut prompt. `classify` compares it with the full path, so the result is `Other` → `Refuse(NotAsked)`. The stored or typed passphrase is never given, and every connect fails with the "refused" message. The check fails closed, so this is not a security hole, but key login stops working for a path the store accepts.
Fix: in `classify`, build the expected prompt from the identity path cut to its first 100 bytes, the same way C's `%.100s` cuts it. If the cut splits a UTF-8 character, `admit` already closes the request as non-UTF-8, which is fine. Add a test with a 101-byte path: the cut form gives `Passphrase` and the full form gives `Other`. Another option is to have the store/form (S2-14) reject identity paths over 100 bytes with a fixed message. Either way the limit must be visible somewhere.

[minor] crates/vr-ide/src/ssh_conn/askpass_tests.rs (the_host_key_prompt_allows_one_matching_dns_line_only) — "keys of different type" sample is not ssh's real shape
Scenario: ssh prints line 1 as `...can't be established` with no period, and `but keys of different type are already known for this host.` as a separate line 2 (separate strings in /usr/bin/ssh). The test puts everything on one line instead. The code also rejects the real form, because `strip_suffix("' can't be established.")` fails, but no test proves it.
Fix: replace the sample with the real two-line form, or add it as a second sample.

[minor] crates/vr-ide/src/ssh_conn/askpass.rs:132 — `GHost` duplicates FR-GHOST's `vr_remote::ssh::master::SshNames` (BASE-16)
Scenario: both structs have the same four fields (`user`, `hostname`, `host_key_alias`, `port`). The two were built in parallel, and S2-10b will have to copy one into the other at every register.
Fix (S2-10b, after FR-GHOST merges): make `GHost` a re-export or type alias of `SshNames`, or add one `From<&SshNames>` impl. The contract does not change.

Notes for the leader (not defects of this diff):
- Merge order: `team/s2-10` attempt.rs still imports `askpass::Asked` and calls the 3-argument `register`. Whichever of S2-9b and S2-10 merges second will not compile until that merge commit is fixed, or S2-10b's work moves into it.
- The DNS wording checks out: the binary has `%s host key fingerprint found in DNS.`, so `Matching host key fingerprint found in DNS.` is ssh's real line. A `No matching` line is rejected (fail closed, D-SSH2-10).
- ssh also cuts the host in the host-key question to 200 bytes (`'%.200s (%s)'`). A longer alias would fail closed. I did not file this because no real host name reaches that length.
- D-SSH2-18 shape for S2-10b/S2-11 is sound. The `entry` snapshot taken at register is the one the master was started with. `Prompt.attempt` is the key for each attempt's `Grants`. `Decision::AskHostKey` carries no host, so the dialog has to take it from the entry (SEC-S2-17). S2-11's restart callback must call `register` again with the entry and `GHost`, and use `Grants::new(auth, false)`. Passphrase matching depends on the master getting `-i` with the entry's identity path byte for byte, which master.rs does today.

## Files read
- crates/vr-ide/src/ssh_conn/askpass.rs (diff + Replier), askpass_tests.rs (diff), tests/askpass_child.rs (diff)
- crates/vr-ide/src/cleanup/log.rs (quote_argv), crates/vr-ide/src/ssh_conn/store.rs (key_file), crates/vr-remote/src/ssh/master.rs (-i argv)
- team/s2-10 attempt.rs (grep), team/fr-ghost master.rs (SshNames)
- notes 04_dev_S2-9b.md, board rows, plan "### Askpass (S2-9)", spike S2-1 (1) + classify table, D-SSH2-8/10/14/15/18, SEC-S2-15..20, AC-3..6, USER-21/22

## Rule check S2-9b
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-15 | pass | socket/peer/token checks unchanged; `Registration` gains a clone of the entry (no secret fields) and `GHost` |
| SEC-S2-16 | pass | exact-match classify, no trimming; `(u@h)`-prefixed kbd imitations → Other; `Grants` gives at most one secret prompt per attempt and counts refused ones (`mem::replace` before the kind check); Default → `DefaultAuth`; wrong kind → `WrongSecret`. The long-path miss (major) fails closed |
| SEC-S2-17 | pass | host part must equal `host_key_name()` from ssh -G; address limited to a strict charset; fingerprint exactly `SHA256:` + 43 chars of `[A-Za-z0-9+/]`, then `.`, nothing more; host key only when user-started, before any secret prompt, once |
| SEC-S2-19 | pass | `Decision::Secret` counted when decided; a second secret prompt → `SecondSecret`; `HostKeyNotUserStarted` lets S2-10b stop automation |
| SEC-S2-20 | pass | `Prompt` holds only `class`; the text is borrowed from the client's `Zeroizing` buffer and dropped with it; chmod hint goes through `quote_argv` then `sanitize` (test with ESC/BIDI/`;rm`) |
| AC-3 | pass | password and kbd `Password:` forms → `Password` → `Secret(Password)` |
| AC-4 | pass | host-key question parsed into type + fingerprint; `AskHostKey` |
| AC-5 | n-a | changed key is classified from ssh's exit 255 (SEC-S2-18, S2-10b), not by askpass; no askpass path touches it |
| USER-21 | pass | placeholders only (u@h, 192.0.2.10, aliasx, id_example); local.md has no private-terms list to grep |
| USER-22 | pass | `Asked` removed entirely: no alias, stub or leftover reference in crates/ |

CHANGES_REQUESTED

## Re-check round 1 (875eaf4d)

Scope: `git -C .worktrees/s2-9b diff a29f9555 875eaf4d` (askpass.rs +17, askpass_tests.rs +89) and notes "## Fix round 1".

### Earlier findings
1. [major] long identity path — fixed. `passphrase_prompt` builds `"Enter passphrase for key '" + path.as_bytes()[..min(len,100)] + "': "`, and `classify` compares bytes. This is what C's `%.100s` does (it cuts bytes, not characters). Fail-closed checks:
   - ≤100 bytes: the cut is the whole path, so behaviour is unchanged. A 100-byte path matches its full form, and its 99-byte form → Other.
   - 101 bytes: the 100-byte form → Passphrase. The full form, the 99-byte form, an ellipsis variant and a trailing-`\n` variant → Other.
   - cut inside a multibyte character: the expected bytes are not UTF-8, so no `&str` prompt can equal them. `admit` (askpass.rs:749, `from_utf8(prompt).ok()?`) closes the real non-UTF-8 prompt before `classify` runs. The lossy form, the 99/101-byte forms and the full form → Other (all tested).
   - No trimming or prefix/`starts_with` match was added. The compare is still exact equality.
2. [minor] two-line "keys of different type" — fixed. ssh's real form (line 1 has no period, the notice is line 2) is tested with three middles. The one-line form and the notice placed after the fingerprint line are tested too. All give Other.
3. [minor] GHost/SshNames — moved to S2-10b, as the brief says. Not part of this round.

Red proof: the notes show red1-unit.log with 2 failures on a29f9555 / M9, and g3 with fmt/check/clippy/unit 42 + child 8 at exit 0. I did not rerun them (COST-2).

### New defects
None.

### Open item (shared 100-byte prefix) vs D-SSH2-23
D-SSH2-23's stated reason is wrong. `IdentitiesOnly=yes` does not stop ssh from loading `IdentityFile` lines in the user's ssh_config. ssh_config(5) says it limits ssh to the identities "explicitly configured in the ssh_config files or passed on the ssh command line", and only drops extra agent keys. So the S2-10b test cannot prove "only the entry's identity" with that option, and the decision should not claim it.

The leftover risk is low enough to accept without that claim:
- a passphrase handed out for a look-alike prompt goes only to the same local ssh process, which already gets it for the entry's key. It never reaches the server.
- ssh reads `-i` before the config files, so the entry's key comes first in its identity list.
- `Grants` allows one secret per attempt (SEC-S2-16/19), so ssh's second ask is refused.

Recommendation, not blocking S2-9b: keep `IdentitiesOnly=yes` in S2-10b because it cuts down agent-key tries. Reword D-SSH2-23 to accept the residual for the three reasons above. Drop any S2-10b test that asserts config `IdentityFile` lines are ignored. The only real way to exclude them is `-F none`. That would break the match with `ssh -G` names (GHost), so I do not recommend it.

## Files read (round 1)
- round diff a29f9555..875eaf4d (askpass.rs, askpass_tests.rs)
- askpass.rs:749 (`admit` UTF-8 gate, grep), crates/vr-remote/src/ssh/master.rs (`-i` argv, grep)
- 04_dev_S2-9b.md "## Fix round 1", decisions.md D-SSH2-23

## Rule check S2-9b (round 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-16 | pass | passphrase match is exact byte equality against ssh's `%.100s` form; no trimming or prefix match; 99/100/101-byte and split-character cases → Other except the exact cut; one secret per attempt unchanged |
| SEC-S2-17 | pass | host-key parser unchanged; ssh's real two-line "different type" form and the one-line/after-fingerprint variants → Other (tested) |
| AC-3 | pass | password/kbd paths untouched; Key passphrase now also works for identity paths over 100 bytes (AC-3's saved-secret reuse no longer breaks there) |
| USER-21 | pass | new tests use placeholders only (`/home/u/...`, `id_example`, `h`, 192.0.2.10) |

APPROVED
