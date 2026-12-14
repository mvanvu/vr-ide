# Review S2-23 (delta 1, docs)

## Findings
[major] docs/remote.md:37-38 — form is documented with an "optional jump host" field that does not exist
Scenario: the form fields are Name, Host, Port, User, Sign in, Key file/Passphrase, Start folder (crates/vr-ide/src/commands/ssh_form.rs:195-235, store.rs Draft:174-190 has no jump field); the jump host comes only from ~/.ssh/config (jump_body text: "A jump host set in ~/.ssh/config"). A user looks for a form field that is not there.
Fix: drop "an optional jump host" from the form sentence; in the jump-host paragraph say a jump host is read from `~/.ssh/config` (ProxyJump).

[minor] docs/remote.md:89-91 — jump-host paragraph lags the generic D-SSH2-64 text
Scenario: fr-jump en_dialogs.toml:23 says the jump host asked for input "(a password, a host key confirmation or other input)" and to "sign in once from a terminal to trust the jump host's key, and use a key or agent for it". Docs list only "a jump-host password" and omit the host-key / trust-once advice.
Fix: "...is refused. For a jump host (set in ~/.ssh/config) the Details text says vr-ide answers only the saved host's own prompts: sign in once from a terminal to trust the jump host's key, and use a key or agent for it."

[minor] docs/remote.md:37, 54-56, 90 — new lines exceed the 100-column wrap of the file; rewrap.

## Verified against code
- Default auth on a new form: Draft::default (ssh_form.rs:152-157), options order Default/Password/Key (ssh_form.rs:216-218); store_default text matches "ssh agent and ~/.ssh/config". OK.
- Connect: row_connecting / row_starting texts (explorer_ssh.rs:145,162); tab only after connect (D-SSH2-39 d, D-SSH2-54); failure = status line. OK.
- README welcome bullet matches keymap.md:76 (+ Add workspace only); no ctrl+f1 / SSH: Connect to Host left. OK.
- keymap.md SSH lines (ctrl+n, ctrl+w, f9, f11, terminal keys) consistent with remote.md; no /ssh, /remote, ssh.connect found.
- Host key guard 500 ms: ssh_dialogs.rs:27. OK.

## Rule check S2-23
| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | grep of README/docs: no /ssh, /remote, ssh.connect, ctrl+f1 SSH button, login tab |
| SEC-S2-29 | pass | libdbus-1-3 note unchanged, correct |
| USER-5 | pass | docs only |
| USER-21 | pass | placeholder hosts only (host.example, 192.0.2.10) |
| USER-22 | pass | no retired-name lists/stubs added |

CHANGES_REQUESTED

## Re-check 1 (db742074)
- Major (jump host form field): fixed. docs/remote.md now says a jump host is not a form field and comes from `ProxyJump` in `~/.ssh/config`. Code agrees: the form and Draft have no jump field; vr-ide passes no `-J` and runs the system ssh with the user's config (vr-remote/src/ssh/argv.rs has no jump option, only a denylist of overrides), so ssh applies ProxyJump itself. Claim holds (ProxyCommand would also work, not claimed).
- Minor (jump paragraph): fixed; the text now matches fr-jump en_dialogs.toml:23 ("set in ~/.ssh/config", trust the jump host's key from a terminal, use a key or agent). The list in the first sentence still says only "a jump-host password"; acceptable, the Details text covers the rest.
- Minor (wrap): fixed in README.md and docs/remote.md; no new overlong lines in the diff.
- Delta adds nothing else.

| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | no /ssh, /remote, ssh.connect, ctrl+f1, login tab in the diff |
| SEC-S2-29 | pass | libdbus note untouched |
| USER-5 | pass | docs only |
| USER-21 | pass | placeholders only |
| USER-22 | pass | no stubs or retired-name lists |

APPROVED
