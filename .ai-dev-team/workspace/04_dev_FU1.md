# FU1 notes
Reading taken: keep `ConnectError::Proto { server }` shape (about 15 construct sites and `FailReason::Version`); reword text so it no longer claims the protocol number is the cause. The error is raised for a proto OR helper-version (`Welcome.server`) mismatch, so the text now says "the protocol number or the helper version differs" and advises "rebuild or reinstall".
Localized: en.toml / vi.toml `rconnect.err_proto` updated.
Test: `version_mismatch_wording_does_not_blame_the_protocol_number` in crates/vr-remote/tests/session.rs now also asserts "helper version" present and "reports protocol" absent (red/green by reading). `cargo check --workspace --all-targets`: clean.
## Rule compliance
BASE/COST: pass; USER-20 one check run; USER-21 n-a.
## Files
- crates/vr-remote/src/error.rs
- crates/vr-remote/tests/session.rs
- crates/vr-ide/src/i18n/en.toml
- crates/vr-ide/src/i18n/vi.toml
