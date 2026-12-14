## Review S2-26a

Diff: `git -C .worktrees/s2-26a diff 770bbc27..656574c0` (21 files). Line numbers are at 656574c0. No suites run; the logs in qa-artifacts/S2-26a/ were read.

The compiler now holds the core claim. `ssh` is a private field of `argv.rs`, and argv.rs has no child module. Outside that module, a read, a write, a literal, a struct update or a pattern naming `ssh` does not compile. The hand-written Debug leaves the path out. `has_absolute_ssh` returns only a bool. Clone and PartialEq give no path back (a PartialEq guess needs a `new` call, which ENDPOINTS audits). There is no serde, Hash, Default or Deref. `command()` stays `pub`, and the `Command` it returns could expose `get_program()`. Every `.command(` call and every `SshEndpoint::command` path is pinned by SPAWNS/ENDPOINTS, and no product site returns that `Command` to a caller. All 16 `new(` sites pass their arguments in field order. The two PathBuf arguments (ssh, cwd) and the two `Vec<OsString>` arguments (target, env_remove) are in the right places everywhere. Apart from the literal → `new` change, the test edits change nothing a test checks: master.rs builds the struct update as a mutated clone, and tests/install.rs rebuilds the relative-ssh endpoint through `new`.

### Findings

[minor] crates/vr-ide/tests/ssh_sources.rs:763 — `endpoint_builds` misses three ways to build an endpoint
Scenario:
1. `<SshEndpoint>::new(p, …)`: `rest` starts with `>`, so the line is not picked.
2. A generic `impl<T> From<T> for SshEndpoint` in vr-remote that rustfmt breaks into a `where` clause. `SshEndpoint` then ends the line with no ` {`. Inside it, `Self::new(t.into(), …)` is only checked in argv.rs. Callers then build with `let ep: SshEndpoint = p.into();`, and none of those lines is picked.

In each case, code outside argv.rs builds an endpoint with any ssh path, and ENDPOINTS stays green. No such form exists today, and each needs code written on purpose. The private field still blocks every read.
Fix:
- In `endpoint_builds`, also pick `SshEndpoint` when the trimmed rest is empty or starts with `>`, and any line with `for SshEndpoint`.
- Add `"    <SshEndpoint>::new(a, b, c, d, e)"` and `"impl<T> From<T> for SshEndpoint"` to `ssh_sources_endpoint_build_forms`.

[minor] crates/vr-ide/tests/ssh_sources.rs:893 — PATH_READS cannot see a read written outside argv.rs and expanded inside it
Scenario: macro_rules field access is privacy-checked where the macro expands. Suppose a `macro_rules! p { ($e:expr) => { $e.ssh.clone() } }` sits in another file and argv.rs calls it as `pub fn program(&self) -> PathBuf { p!(self) }`. Or argv.rs uses `include!("x.rs")`. Either way the path is read and handed out with no `.ssh` text in argv.rs, and PATH_READS and ENDPOINTS stay green. argv.rs has no macro call or `include!` today.
Fix: in `ssh_sources_every_endpoint_path_read_is_listed`, fail on any `include!` line in argv.rs and on any macro call (`ident!(`) outside a short list (`vec!`, `format!`, `matches!`, `debug_assert!`, …). Add one red self-test line.

### Notes (not filed)
- `ENDPOINTS` and `FIND_SSH` still spell `"crates/vr-remote/src/ssh/argv.rs"` instead of `ENDPOINT_FILE`.
- The Debug test only proves that the full path is absent. `path_env` still shows ssh's directory, which is not the program path SEC-S2-26 covers.

## Files read
- full diff 770bbc27..656574c0 (21 files)
- crates/vr-ide/tests/ssh_sources.rs: `test_only`/`test_attr`/`code_lines` (40-60, 244-270), `product_code`/`against`/SPAWNS (321-450), 680-960
- crates/vr-remote/src/ssh/argv.rs 85-150; master.rs 75-95, 660-690 (where `ep.command` is used); crates/vr-ide/src/reload.rs 495-515 (`get_program` user, not an endpoint)
- grep: every `SshEndpoint::new(` site, `.command(` / `get_program` users, `pub use … SshEndpoint`, `mod`/`include!`/`macro_rules` in argv.rs
- 04_dev_S2-26a.md; review_S2-24.md re-check 2; decisions D-SSH2-68, D-SSH2-70; qa-artifacts/S2-26a red1.log, red-M1.log, green-final.log

## Rule check S2-26a
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-26 | pass | argv.rs:22 `ssh: PathBuf,` is private, and argv.rs has no child module. PATH_READS = `Command::new(&self.ssh)` + `self.ssh.is_absolute()`. ENDPOINTS lists the 2 `plan()` callers + the argv.rs items. The hand-written Debug leaves the path out (master.rs test, red M1). There is no Clone/serde/pattern route. The audit gaps above are minor (no reachable form). |
| BASE-3 | pass | red1: audit before product, 2 failed with the expected lines. M1: five mutants, each caught by its own check (`pub(crate)`, accessor, `let _f = SshEndpoint::new;`, `}` dropped, derived Debug), then restored with cmp OK. green-final: 13/0, 30/0, 37/0. |
| BASE-16 | pass | `endpoint_builds` replaces the old `SshEndpoint {` filter, which is removed. `endpoint_path_reads` is edited in place, and its `next` and exclusion logic is dropped with the scope. `against` is reused. |

APPROVED

## Re-check 1

Fix diff: `git -C .worktrees/s2-26a diff 656574c0..7d29c549` (ssh_sources.rs only). Line numbers are at 7d29c549. No suites run; red.log, green.log (14/0) and the dev notes "Quick pass 1" were read.

Closed:
- **Minor 1 (`endpoint_builds` forms): closed.**
  - `<SshEndpoint>::` is flagged.
  - `before.trim_end().ends_with(" for")` (ssh_sources.rs:766) picks every `impl … for SshEndpoint`, whether or not the brace is on the same line. That includes the rustfmt `where` split and its indented `    for SshEndpoint` continuation.
  - That is enough for the `where`-clause form. Without a trait impl, an `.into()`/`From` builder cannot exist, and an inherent `impl SshEndpoint` keeps its ` {` on the line. Today the only `for SshEndpoint` line is the listed Debug impl.
  - Red: `<SshEndpoint>::new` failed first.
- **Minor 2 (macro / include! in argv.rs): closed.**
  - `endpoint_file_macros` (871) flags every `name!(`/`[`/`{` call in argv.rs that is not on the list. `include!` is never on it, including when nested inside `vec![…]`.
  - `!=` and the `!(…)` negation are left alone.
  - `macro_rules! x {` defined in argv.rs is not a call, and the `.ssh` in its body is still counted by PATH_READS.
  - Today argv.rs product code calls only `vec!` (line 195), so there is no false red.
  - Red: `rd!(ep)` failed first.
  - The allowed names are std macros whose expansion holds no field access of their own. A `.ssh` read could only come from an argument written in argv.rs, where PATH_READS sees it.
- **Note `ENDPOINT_FILE`: done** for FIND_SSH and ENDPOINTS.

### Findings
[minor] crates/vr-ide/tests/ssh_sources.rs:950 — derive and attribute lines on `SshEndpoint` are not pinned (missed in my first pass, not opened by this fix)
Scenario:
- Adding `Deserialize` to `#[derive(Clone, PartialEq, Eq)]` (argv.rs:18) lets any module build an endpoint with any ssh path. `let ep: SshEndpoint = serde_json::from_str(s)?` and `from_str::<SshEndpoint>(…)` are not picked: `>(` is not `>::`.
- Adding `Serialize` or `Hash`-style output, or any attribute proc macro, would hand the path out.

ENDPOINTS, PATH_READS and the macro check all stay green. vr-remote has no serde dependency today, so nothing is reachable.
Fix: in `ssh_sources_every_endpoint_path_read_is_listed`, require that the line above `pub struct SshEndpoint {` is exactly `#[derive(Clone, PartialEq, Eq)]` and that it has no other attribute. Add one red case for it.

Note (not filed): the allow-list matches only the last path segment. A crate-local `#[macro_export] macro_rules! format` called as `crate::format!(self)` from argv.rs would pass. Accepting a listed name only when the prefix is empty or `std::` would close this.

## Files read (re-check 1)
- the fix diff 656574c0..7d29c549
- argv.rs: grep of macro calls, `for SshEndpoint`, `<SshEndpoint>`, derive/attribute lines
- vr-remote Cargo.toml (serde)
- notes "Quick pass 1"; red.log; green.log

## Rule check S2-26a (re-check 1)
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-26 | pass | The `<SshEndpoint>::`, `for SshEndpoint` and macro/include! routes are now audited, with no false red (14/0). The derive pin is still open as a minor, and no such route is reachable today. |
| BASE-3 | pass | red.log: `endpoint_build_forms` failed on `<SshEndpoint>::new`, and `endpoint_file_macro_forms` failed on `rd!(ep)`. Both are green in green.log, 14/0. |
| BASE-16 | pass | The macro scan reuses `own` and the `wrong` list. `endpoint_builds` is extended, not copied. |

APPROVED

## Re-check 2

Fix diff: `git -C .worktrees/s2-26a diff 7d29c549..2e30a736`. One file, ssh_sources.rs, +71/-2, and every hunk is in the new attr/macro code. The file head matches 770bbc27 (the `//!` header is intact), so the perl slip left nothing behind. The worktree is clean apart from the untracked `dist/`. No suites run; red2.log and green2.log (15/0) were read.

Closed:
- **Minor (derive/attribute pin): closed.**
  - `endpoint_attr_problem` requires the attribute lines right above `pub struct SshEndpoint {` to be exactly `["#[derive(Clone, PartialEq, Eq)]"]`.
  - `code_lines` drops blank and comment lines, so a doc comment between two attributes cannot cut the chain.
  - A derive rustfmt splits over several lines ends in `)]`, which leaves the list empty, so it fails. An attribute on the struct's own line, or a `#[cfg(test)]` on the struct, means the struct line is not found, and the field check then fails with "no `ssh` field".
  - A hand-written `impl Deserialize for SshEndpoint` is caught by `for SshEndpoint` (ENDPOINTS).
  - Red first: the Deserialize case failed.
- **Note (macro prefix): done.**
  - A listed name passes only when it is bare or prefixed `std::`/`core::`; `crate::`, `self::`, `super::` and `$crate::` are flagged.
  - Red first: `crate::format!` failed.

Notes (not filed, no reachable form):
- A bare listed name can still resolve to a non-std macro. Two ways:
  - a `macro_rules! format { … $e.ssh … }` written in ssh/mod.rs before `pub mod argv;` (textual scope shadows the prelude);
  - a `use crate::rd as format;` in argv.rs.

  Both would carry a read past the macro check. Closing them would take flagging any product `macro_rules!` that defines a name on `ENDPOINT_MACROS`, and any `use … as <listed name>` / `use …::<listed name>` in argv.rs.
- `::std::format!` would be flagged (a false red, which fails safe).

## Files read (re-check 2)
- the fix diff 7d29c549..2e30a736; the head of ssh_sources.rs at 2e30a736 compared with 770bbc27; `code_lines` (ssh_sources.rs 244-300); argv.rs 14-22
- notes "Quick pass 2"; red2.log; green2.log

## Rule check S2-26a (re-check 2)
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-26 | pass | The derive line is pinned, and crate-prefixed macros are flagged; 15/0 with no false red. The remaining macro-shadowing route is a note, with no reachable form. |
| BASE-3 | pass | red2.log: `endpoint_attr_forms` failed on Deserialize, and `endpoint_file_macro_forms` failed on `crate::format!`. green2.log: 15/0. |
| BASE-16 | pass | The new check reuses `own` and `wrong`; no logic is duplicated. |

APPROVED
