# S2-9b Askpass classify + grant policy
Worktree /home/rainy/DEV/vr-ide/.worktrees/s2-9b (team/s2-9b @d3e5d729).

- Files changed: crates/vr-ide/src/ssh_conn/askpass.rs, crates/vr-ide/src/ssh_conn/askpass_tests.rs,
  crates/vr-ide/tests/askpass_child.rs (compile follow-up of the Prompt/register change, see Deviations).
- Tests added: see Failure cases (U = src/ssh_conn/askpass_tests.rs, E = tests/askpass_child.rs).
- Commands run + result: see Final run.
- Deviations from the plan (with reason): see "Contract change (needs leader ruling)".
- Out-of-scope issues noticed: vr-remote `MasterConfig` (S2-6) parses no `user` / `hostname` / `hostkeyalias` /
  `port` from `ssh -G -N`; classify needs them (GHost). S2-10 cannot get them without a vr-remote change.

## Contract change (needs leader ruling)
The plan line `poll() -> Vec<Prompt { attempt, class: PromptClass, reply }>` + `classify(prompt, entry, g_host)` with
`register(token, master_pid, attempt)` cannot be built as written: poll has no entry / ssh -G names to classify with.
Proposed (implemented here):
1. `register(&mut self, token: &Token, master_pid: i32, attempt: u64, entry: &SavedConnection, g_host: &GHost)`.
2. `pub struct GHost { user: String, hostname: String, host_key_alias: Option<String>, port: u16 }` (ssh -G -N values).
3. `PromptClass { Password, Passphrase, HostKey { key_type: String, fingerprint: String }, Other, OtherBuild }` —
   `OtherBuild` replaces S2-9's `Asked::OtherBuild` (the `Asked` type is removed; `Prompt.asked` → `Prompt.class`).
4. Grant policy: `Grants::new(&AuthKind, user_started: bool)`, `Grants::decide(&mut self, &PromptClass) -> Decision
   { Secret(SecretKind), AskHostKey { key_type, fingerprint }, Refuse(Refusal) }`, `Refusal { NotAsked, OtherBuild,
   DefaultAuth, WrongSecret, SecondSecret, HostKeyNotUserStarted, HostKeyAfterSecret, SecondHostKey }`.

## Progress
- step 0: read brief, board row, plan Askpass, S2-9 notes, spike S2-1 (1) + classify table, D-SSH2-8/10/15, SEC-S2-15..20.

- step 1: code (classify, host_key_question, fingerprint_line, is_host_address, Grants/Decision/Refusal, register +
  entry/g_host, Prompt.class, ExeRefused Display via quote_argv + sanitize) and tests written; rustfmt applied;
  verify run `qa-artifacts/S2-9b/run.sh g1` (logs g1-*.log) started.

- step 2: g1 green: fmt 0, check 0, clippy 0, unit `41 passed; 0 failed`, child `8 passed; 0 failed`.
- step 3: red proofs `qa-artifacts/S2-9b/red.sh` running (backup/askpass.rs, 8 mutations M1..M8, one unit run
  red-unit.log, restore by cp + cmp → red-mutations.txt). If interrupted: `cmp backup/askpass.rs` with the worktree file
  first; cp back if different.

- step 4: red proofs done (red-mutations.diff, red-unit.log): M1 trim before match → classify_matches_only_the_exact_spike_forms
  FAILED; M2 fingerprint length `>=` → the_fingerprint_is_sha256_with_exactly_43_characters FAILED; M3 host taken from the
  prompt → the_host_key_prompt_must_name_the_entrys_host FAILED; M4 second-secret check off →
  grants_give_at_most_one_secret_per_attempt FAILED; M5 kind check off → grants_match_the_secret_to_the_auth_kind FAILED;
  M6 any "... found in DNS." line → the_host_key_prompt_allows_one_matching_dns_line_only FAILED; M7 no sanitize →
  the_chmod_hint_quotes_and_sanitizes_the_path FAILED; M8 user-started check off →
  grants_ask_the_host_key_only_for_a_user_started_attempt_before_any_secret FAILED. `33 passed; 8 failed`. Restored from
  backup/askpass.rs, cmp identical (the g1 green run was on these bytes; no edit after it).

## Left
- none (pending the leader's ruling on the contract change above; S2-10 must be told the new register/PromptClass shape).

## Final run (g1, qa-artifacts/S2-9b/g1-*.log)
fmt exit 0 · check --all-targets exit 0 · clippy --all-targets -D warnings exit 0 ·
`cargo test -p vr-ide --lib ssh_conn::askpass`: `test result: ok. 41 passed; 0 failed` ·
`cargo test -p vr-ide --test askpass_child`: `test result: ok. 8 passed; 0 failed`. Nothing left running.
Place audit: no new disk or process line (classify/grant/hint are pure; no fs/Command added).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shell quoting for the chmod hint | capabilities.md, `grep -rn "fn shell_quote\|fn quote"` | reused `cleanup::log::quote_argv` (pub); reload.rs `shell_quote` is private (off limits) |
| display filter | capabilities.md | reused `ui::safe_text::sanitize` |
| secret kinds, auth kinds | ssh_conn/model.rs | reused `SecretKind`, `AuthKind`, `SavedConnection` |

## Failure cases
(U = crates/vr-ide/src/ssh_conn/askpass_tests.rs, E = crates/vr-ide/tests/askpass_child.rs)
- prompt not exactly a known form classified as a secret prompt (fail closed → Other): U::classify_matches_only_the_exact_spike_forms (trailing/leading space dropped, extra newline, other user/host, kbd `(u@h) Verification code: `, kbd imitating passphrase/password, relative or other identity path, `[host]:port` user mismatch)
- host and fingerprint taken from ssh's prompt instead of parsed and checked against the entry: U::the_host_key_prompt_must_name_the_entrys_host (other host, alias vs hostname, port 22 bare vs `[h]:p`, entry/ssh -G port mismatch, ESC/BIDI in host)
- second secret granted in one attempt: U::grants_give_at_most_one_secret_per_attempt
- password granted to a passphrase prompt (and the reverse; Default never): U::grants_match_the_secret_to_the_auth_kind
- regex accepting trailing text after the fingerprint: U::the_fingerprint_is_sha256_with_exactly_43_characters
- VerifyHostKeyDNS lines (D-SSH2-10): U::the_host_key_prompt_allows_one_matching_dns_line_only
- "keys of different type are already known" → Other: U::the_host_key_prompt_allows_one_matching_dns_line_only
- host key question for an automatic attempt / after a secret / twice: U::grants_ask_the_host_key_only_for_a_user_started_attempt_before_any_secret
- raw prompt text kept after classify: `Prompt` holds only `class`; U::a_polled_prompt_carries_only_its_class (Debug shows no prompt text), Asked type removed
- reply buffer not zeroized: U::replies_and_prompts_live_in_zeroized_buffers (Replier::secret takes Secret; request buffer Zeroizing<Vec<u8>>, classify borrows it)
- chmod hint with ESC/BIDI or spaces in the path: U::the_chmod_hint_quotes_and_sanitizes_the_path
- size limits on input: 8 KiB request cap unchanged (S2-9 tests)
- ownership by id / auth check fails closed: classify returns Other on any parse failure; poll closes on non-UTF-8
- time limit on outward calls: n-a (no new outward call)
- crash halfway / concurrent writer: n-a (no file written)

## Self-review
- classify: no trim/normalize; each known form is an exact string compare against names from GHost/entry; the host-key
  question is parsed line by line in a fixed order with nothing else allowed; the host part must equal the name ssh
  derives from ssh -G (alias, or hostname / `[hostname]:port`), the address part is a strict charset (or ssh's proxy
  text); the entry's port must equal ssh -G's port. Parse failure → Other (fail closed).
- The prompt bytes are classified in place in the client's Zeroizing buffer (`std::str::from_utf8` borrow) and dropped
  with it; Prompt holds only `class` (key type + fingerprint, both validated ASCII).
- Grants: a secret prompt counts as asked even when refused; Default never gets a secret; kind must match auth;
  host key only user-started, once, before any secret prompt. Decision::Secret is counted when decided, so a failing
  keyring read cannot open a second grant.
- Hint: path sanitized everywhere it is shown; chmod argument quoted by `cleanup::log::quote_argv`, then sanitized.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | U::classify_matches_only_the_exact_spike_forms (password, kbd password, passphrase), U::grants_match_the_secret_to_the_auth_kind, E::a_granted_secret_is_printed_once… (class Password) |
| AC-4 | pass | U::the_host_key_prompt_is_parsed_into_type_and_fingerprint, U::grants_ask_the_host_key_only_for_a_user_started_attempt_before_any_secret |
| AC-6 | pass | U::grants_ask_the_host_key… (automatic attempt → HostKeyNotUserStarted, the refusal reason S2-10 maps to its state) |
| USER-13 "vr-ide code is the primary decision maker" | pass | classification and every grant / refusal decided by code (classify, Grants::decide); no model step |
| USER-20 "there is NO one-Rust-build-at-a-time rule in this repo" | pass | every cargo call through run-heavy.sh (run.sh, red.sh), target in qa-artifacts/S2-9b |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | placeholders only (u@h, 192.0.2.10, /home/u/.ssh/id_example, aliasx) |
| BASE-1 | pass | askpass.rs + askpass_tests.rs; tests/askpass_child.rs only for the compile follow-up of the Prompt/register change (reported) |
| BASE-3 | pass | 8 mutations, 8 target tests FAILED (red-unit.log) |
| BASE-6 | pass | comments describe behaviour only |
| BASE-14 | pass | cargo runs as background tasks, turn ended while waiting |
| BASE-16 | pass | Reuse table: quote_argv, sanitize, model types reused |
| BASE-19 | pass | notes kept per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt only on the three changed files |
| BASE-51 | pass | mutations on backup/askpass.rs copy, restored by cp, cmp identical |
| BASE-54 | pass | logs, scripts, target only under qa-artifacts/S2-9b |
| BASE-56 | pass | only classify, grant policy and the hint; nothing for attempt/registry |
| COST-5 | pass | nothing left running |
| COST-26 | pass | related tests only (ssh_conn::askpass unit, askpass_child) |
| COST-31 | pass | ## Failure cases written before code, each with a test or n-a |

Threat model rules:
- SEC-S2-15 pass: S2-9 socket checks unchanged; the 31 earlier unit + 8 e2e tests green on the new shape
- SEC-S2-16 pass: U::classify_matches_only_the_exact_spike_forms (kbd imitating passphrase/password, Verification code, other user/host → Other), U::grants_match_the_secret_to_the_auth_kind, U::grants_give_at_most_one_secret_per_attempt
- SEC-S2-17 pass: U::the_host_key_prompt_must_name_the_entrys_host (ESC/BIDI host → Other), U::the_fingerprint_is_sha256_with_exactly_43_characters, U::the_host_key_prompt_allows_one_matching_dns_line_only, U::grants_ask_the_host_key_only_for_a_user_started_attempt_before_any_secret
- SEC-S2-19 pass: U::grants_give_at_most_one_secret_per_attempt, U::grants_match_the_secret_to_the_auth_kind (Default never, no password to a passphrase prompt)
- SEC-S2-20 pass: U::a_polled_prompt_carries_only_its_class (Debug of polled prompts has no prompt text), U::the_chmod_hint_quotes_and_sanitizes_the_path

## Fix round 1
Findings (review_S2-9b.md): 1 [major] passphrase prompt cut to 100 bytes by ssh (`%.100s`); 2 [minor] real two-line
"keys of different type" shape untested. GHost/SshNames dedupe is not in this round (S2-10b).

### Progress
- step 1: tests added in src/ssh_conn/askpass_tests.rs: new `the_passphrase_prompt_matches_sshs_100_byte_cut_of_the_path`
  (100/101-byte paths, multibyte path cut on a boundary and inside a character); `the_host_key_prompt_allows_one_matching_dns_line_only`
  now checks ssh's real two-line form (line 1 without period, notice on line 2; with NOT_KNOWN, DNS + NOT_KNOWN, none),
  keeps the one-line sample, and the notice after the fingerprint line.
- step 2: red proof `qa-artifacts/S2-9b/red1.sh` (backup/askpass.rs = a29f9555 bytes; mutation M9 makes the old code
  accept the real two-line form, red1-mutation.diff; one unit run red1-unit.log; restore by cp + cmp). If interrupted:
  cmp backup/askpass.rs with the worktree file first, cp back if different.
  Result (red1-unit.log): exit 101, 40 passed / 2 failed — the passphrase test fails on the unfixed code
  (askpass_tests.rs:1057, Other vs Passphrase for the 101-byte cut), the host-key test fails under M9
  (askpass_tests.rs:1020, HostKey vs Other for the real two-line form); "restored, cmp identical".
- step 3 (fix, src/ssh_conn/askpass.rs): `PASSPHRASE_PATH_MAX = 100`; `passphrase_prompt(path)` builds ssh's
  `Enter passphrase for key '%.100s': ` as bytes from the path's first 100 bytes; `classify` compares
  `prompt.as_bytes()` with it. A cut inside a multibyte character gives non-UTF-8 bytes that no `&str` prompt
  equals; the server already closes a non-UTF-8 prompt before `classify` (`admit`, `from_utf8(prompt).ok()?`),
  so that case fails closed, as the reviewer accepted. The host-key code is unchanged (it already refuses the
  real form: `strip_suffix("' can't be established.")` fails on line 1).
- step 4: process restart after step 3; the continuing developer checked the worktree (askpass.rs differs
  from backup only by the step-3 fix, no mutation left) and ran the gates as g3 (qa-artifacts/S2-9b/g3-*.log).

### Final run (g3, qa-artifacts/S2-9b/g3-*.log)
fmt exit 0 (askpass.rs, askpass_tests.rs, tests/askpass_child.rs); check exit 0; clippy -D warnings exit 0;
unit `ssh_conn::askpass` 42 passed / 0 failed (both new/changed tests ok); `--test askpass_child` 8 passed.
askpass.rs differs from backup/askpass.rs (= a29f9555) only by the step-3 fix; no experiment left.

### Open for the leader
- The cut match means a prompt for any key file whose path shares the entry's first 100 bytes gets the
  entry's passphrase (only the user's own key files under that 100-byte prefix; the passphrase goes to the
  user's own ssh). Whether the master's ssh (S2-10) may load other identity files from the user's ssh config
  (`IdentityFile` lines; `IdentitiesOnly` does not drop those) is a plan question; nothing in the plan says so yet.
