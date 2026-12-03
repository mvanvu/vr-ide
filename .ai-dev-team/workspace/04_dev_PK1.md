# PK1 Debian package (cargo-deb metadata, deb assets, tests/deb/run.sh)
Worktree: .claude/worktrees/pk1 (branch team/pk1 from master 581110a). Mode: implement, side be. Not committed (leader commits).

## Progress
- read: plan 02_plan-apt.md; vr-telex crates/vr-telex/Cargo.toml [package.metadata.deb], packaging/deb/*, tests/deb/run.sh; vr-ide scripts/{install.sh,build-server.sh}, crates/vr-remote/{build.rs,src/builds.rs}, crates/vr-ide/src/desktop.rs, README Install/Requirements.
- wrote: crates/vr-ide/Cargo.toml metadata, packaging/deb/{postinst,postrm,copyright,vr-ide.desktop,vr-ide.sources,vr-ide.gpg}, packaging/apt/vr-ide.asc; shellcheck clean
- wrote tests/deb/run.sh; shellcheck clean
- verified run.sh on a dpkg-deb-staged package (cargo-deb not installed, and not allowed here): PASS; 3 mutation runs FAIL as intended
- cargo check --workspace --all-targets (one queued run through run-heavy.sh): exit 0, no warnings
- capabilities.md line added
- cleanup of scratch dirs denied (BLOCKED-STEP, rm -rf): left in qa-artifacts/PK1/ — gnupg/, out/ (staged .deb), out-m1/, out-m2/, dist-mut/, wt-mut/ (tree copy); the leader may delete them

## Files changed (repo-relative)
- crates/vr-ide/Cargo.toml — `description` (Debian summary) + `[package.metadata.deb]`
- packaging/deb/postinst (755), packaging/deb/postrm (755) — no prerm/preinst (nothing to do)
- packaging/deb/vr-ide.sources, packaging/deb/vr-ide.desktop, packaging/deb/copyright
- packaging/deb/vr-ide.gpg (binary keyring = `gpg --dearmor` of the .asc; byte-identical to vr-telex.gpg)
- packaging/apt/vr-ide.asc (copy of ../vr-telex/packaging/apt/vr-telex.asc, D227)
- tests/deb/run.sh (755)
- Team files: $TEAM_WS/04_dev_PK1.md, $TEAM_STATE/capabilities.md (one line), $TEAM_WS/qa-artifacts/PK1/stage-deb.sh (throwaway stager)

## Assets
| Source (repo) | Installed at | Mode | Note |
|---|---|---|---|
| target/release/vr-ide | /usr/bin/vr-ide | 755 | built by cargo-deb (release, default features = window) |
| packaging/get/vr-ide-install.sh (PK2) | /usr/bin/vr-ide-update | 755 | missing until PK2 merges: cargo deb fails on it until then |
| dist/server/x86_64-unknown-linux-musl/vr-server | /usr/share/vr-ide/server/x86_64-unknown-linux-musl/vr-server | 644 | from scripts/build-server.sh; where builds.rs looks first |
| dist/server/aarch64-unknown-linux-musl/vr-server | /usr/share/vr-ide/server/aarch64-unknown-linux-musl/vr-server | 644 | same; uploaded to servers, never run locally (install.sh also uses 0644) |
| packaging/deb/vr-ide.desktop | /usr/share/applications/vr-ide.desktop | 644 | = `--install-desktop` output for /usr/bin/vr-ide without the per-user marker |
| assets/vr-ide.svg | /usr/share/icons/hicolor/scalable/apps/vr-ide.svg | 644 | same bytes the binary embeds |
| packaging/deb/vr-ide.sources | /usr/share/vr-ide/vr-ide.sources | 644 | template; postinst copies it to /etc/apt/sources.list.d/vr-ide.sources |
| packaging/deb/vr-ide.gpg | /usr/share/keyrings/vr-ide.gpg | 644 root:root | Signed-By only |
| README.md | /usr/share/doc/vr-ide/README.md | 644 | |
| docs/*.md | /usr/share/doc/vr-ide/docs/ | 644 | README's relative links keep working |
| packaging/deb/copyright | /usr/share/doc/vr-ide/copyright | 644 | via `license-file` |

The helper manifest (dist/server/manifest.toml) is NOT shipped: crates/vr-remote/build.rs compiles its sha256/size into the binary, which is the only trust anchor (builds.rs reads no hash from disk). Consequence: `scripts/build-server.sh` must run before `cargo deb`, in the same checkout, so the binary carries the hashes of the helpers packaged beside it; a packaged helper that does not match refuses every remote connect (`HelperFileMismatch`). tests/deb/run.sh proves it by finding each packaged helper's sha256 as raw bytes in /usr/bin/vr-ide.

## Decisions
1. Apt source NOT a dpkg conffile (brief said "conffile"): ported vr-telex's proven design (BASE-16) — postinst copies the packaged template to /etc/apt/sources.list.d/vr-ide.sources only when absent (atomic via .dpkg-new, never through a symlink), keeps an edited file ("Enabled: no") and says so; postrm deletes it on remove and purge. Reason (vr-telex D-APT-3): a conffile survives `apt remove` while its keyring (a package file) does not, and a source without its key makes every `apt update` fail. The user's edit is kept across upgrades, which is what the brief asks of the conffile. Leader: confirm, or say if a real conffile is wanted.
2. Depends: `$auto` + the window libraries the binary dlopens (sonames found in the binary: libX11.so.6, libX11-xcb.so.1, libXcursor.so.1, libXi.so.6, libxkbcommon.so.0, libxkbcommon-x11.so.0, libwayland-client.so.0 → libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0). Depends rather than Recommends: the menu entry is `Terminal=false`, so without them a menu start fails silently. `readelf -d` NEEDED is only libc/libm/libgcc_s/ld-linux, which $auto covers. No libfontconfig (fontconfig-parser is pure Rust).
3. Recommends: git (Git panel runs `git`), openssh-client (SSH sessions / remote workspace run `ssh`), fonts-dejavu-core (first preferred monospace family in crates/vr-window/src/font.rs).
4. Section `editors`; summary from `[package] description`.
5. Desktop entry + icon shipped as files; no postinst work: hicolor-icon-theme and desktop-file-utils have dpkg file triggers for these folders. Same file id as the per-user entry, so an old `--install-desktop` entry overrides instead of duplicating; first-install postinst tells such users to run `vr-ide --uninstall-desktop`.
6. Upgrade note in postinst: a vr-ide window left open across an upgrade still has the old compiled hashes, so the upgraded helper in /usr/share/vr-ide mismatches and its remote connects fail until restart; postinst says "Restart vr-ide windows that are open" on upgrade (`$2` non-empty).
7. copyright (DEP-5): `Files: *` 2026 Mai Vu, MIT (same holder as vr-telex's LICENSE, same GitHub owner; vr-ide has no LICENSE file in the repo — the workspace says `license = "MIT"`); one stanza per vendored grammar under crates/vr-syntax/vendor/ (blade, twig, vue; the vue upstream e-mail dropped). Leader/user: confirm the holder name, and consider adding a LICENSE file to the repo (out of scope).
8. tests/deb/run.sh takes the .deb as its argument (no build inside, unlike vr-telex's), plus optional `--build-log` for cargo-deb's warnings. PK2's vr-ide-install.sh: comparison skipped with a PENDING banner while missing; `VR_IDE_DEB_STRICT=1` (CI) fails instead. Owners: accepts 0/0 and root/root (cargo-deb writes numeric ids; a named tar is the same owner).
9. The keyring's UID reads "vr-telex apt repository" (same key by D227). Fine for apt; noted for the user.

## What the gate must run (exact)
Prerequisite missing on this machine: **cargo-deb is not installed** (`cargo deb --version` → "no such command: `deb`"). vr-telex uses cargo-deb 3.8.0. I did not install it (BASE-17); the leader/user decides: `cargo install --locked cargo-deb@3.8.0`. zig and cargo-zigbuild are present (~/.local/bin/zig, ~/.cargo/bin/cargo-zigbuild); dist/ exists only in the main checkout, not in worktrees.
Also: PK2's packaging/get/vr-ide-install.sh must be in the tree (cargo deb errors on a missing asset), so the gate runs after PK1+PK2 are merged.
```
cd <integrated checkout>
scripts/build-server.sh                                   # dist/server/{<triple>/vr-server,manifest.toml}
mkdir -p "$TEAM_WS/qa-artifacts/gate-deb"
cargo deb -p vr-ide --locked --output "$TEAM_WS/qa-artifacts/gate-deb" 2>&1 | tee "$TEAM_WS/qa-artifacts/gate-deb/cargo-deb.log"
VR_IDE_DEB_STRICT=1 bash tests/deb/run.sh "$TEAM_WS/qa-artifacts/gate-deb/vr-ide_0.1.0-1_amd64.deb" \
  --build-log "$TEAM_WS/qa-artifacts/gate-deb/cargo-deb.log"
shellcheck tests/deb/run.sh packaging/deb/postinst packaging/deb/postrm
```
(build-server.sh and cargo deb are heavy: through `$TEAM_BIN/run-heavy.sh`. tests/deb/run.sh runs the unpacked x86-64 binary once with `--install-desktop` into a temp XDG_DATA_HOME, env -i, empty PATH.)
Expected first-run risks at the gate (cargo-deb not available here to prove them): a cargo-deb warning about the asset glob or a file-list difference (e.g. if cargo-deb 3.8 adds a changelog) — run.sh prints the exact diff.

## Tests (tests/deb/run.sh) and evidence
Run on a package staged with dpkg-deb from the same assets (`$TEAM_WS/qa-artifacts/PK1/stage-deb.sh`, binary ~/.cargo/bin/vr-ide which carries the dist/ hashes, helpers from the main checkout's dist/), log `$TEAM_WS/qa-artifacts/PK1/run2.log`:
```
PENDING: not in the repo yet (task PK2): packaging/get/vr-ide-install.sh
ok    dpkg-deb -c: exactly the expected files, modes and owners (0/0 = root)
ok    package installs no service (no systemd unit, init script, autostart or cron file)
ok    helper x86_64-unknown-linux-musl: its sha256 is compiled into usr/bin/vr-ide
ok    helper aarch64-unknown-linux-musl is static and stripped (scripts/build-server.sh --check-binary)
ok    desktop-file-validate accepts the menu entry
ok    menu entry and icon equal what 'vr-ide --install-desktop' writes (path, marker aside)
ok    keyring holds one key, the release key 2C30E91F97E5A566BEFF373736C30B9165329B85
ok    maintainer scripts call no network, service, session or package tool
ok    idempotent: postinst configure again exits 0 and changes nothing under /etc
ok    upgrade over an edited source: the edit is kept
ok      ... writes nothing through the symlink
PASS (pending: packaging/get/vr-ide-install.sh from task PK2 not compared)      [118 ok, exit 0]
```
Mutations (each on copies, never on worktree files; BASE-51):
- m1 (binary without helper hashes, gate1 release build): `FAIL helper x86_64-…: its sha256 is compiled into usr/bin/vr-ide`, same for aarch64 → `FAIL: 2 check(s) failed`, exit 1 (m1.log)
- m1 strict: `error: VR_IDE_DEB_STRICT=1 and packaging/get/vr-ide-install.sh (task PK2) is missing in the repo`, exit 1
- m2 (tree copy wt-mut: postinst calls curl, desktop Comment changed; aarch64 helper replaced by the x86 one): `FAIL helper aarch64-… is a 64-bit ELF for its architecture`, `FAIL menu entry and icon equal what 'vr-ide --install-desktop' writes`, `FAIL maintainer scripts call no network…` (+ `curl -fsS https://example.invalid/` logged) → 3 failed, exit 1 (m2.log)
- no argument: usage text, exit 2
Lint: `shellcheck tests/deb/run.sh packaging/deb/postinst packaging/deb/postrm` → clean; `sh -n` clean.
Compile check (USER-20, the one allowed run): `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` → `Finished dev profile … in 0.21s`, exit 0, 0 warnings (log qa-artifacts/PK1/check.log); TOML of [package.metadata.deb] parsed with python tomllib: every asset source exists except PK2's file and dist/ (built at the gate).

## Tests for the gate
- tests/deb/run.sh on the real cargo-deb package (commands above): proves control fields, exact file list/modes/owners, helper hashes compiled in, desktop entry drift, keyring = .asc, apt source fields, copyright stanzas, maintainer scripts lifecycle (install, idempotent re-run, upgrade, edited source kept, remove/purge, symlink and planted .dpkg-new), no network/service/session tool calls, cargo-deb warnings.

## Deviations from the plan
- Apt source not a conffile (decision 1). No prerm (nothing to do on remove; vr-telex's prerm only reminded users of vr-telex-setup).

## Out-of-scope issues noticed
- A running (old) vr-ide refuses remote connects after an upgrade replaced the packaged helper (HelperFileMismatch on a packaged path). Postinst tells users to restart; an app-side fallback (cache/download, or a message naming the restart) would be a vr-remote change.
- No LICENSE file in the repo although the workspace declares MIT; no third-party notices file (Apache-2.0 crates such as alacritty_terminal may carry NOTICE requirements).
- cargo-deb missing on this machine (gate prerequisite).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| deb metadata, maintainer scripts, apt source, test harness | ../vr-telex packaging/deb, crates/vr-telex/Cargo.toml, tests/deb/run.sh | ported (same structure and names, vr-ide specifics) |
| signing key | ../vr-telex/packaging/apt/vr-telex.asc | copied (D227); keyring dearmored, byte-identical to vr-telex.gpg |
| static/stripped ELF check of helpers | scripts/build-server.sh `--check-binary` | reused from run.sh |
| dist/ location override | scripts/build-server.sh `VR_SERVER_DIST` | same variable in run.sh |
| desktop entry text | crates/vr-ide/src/desktop.rs build_entry (via the binary's --install-desktop) | file equals its output; run.sh checks drift |
| icon | assets/vr-ide.svg | shipped as is |
| capabilities.md | grep deb/packag/apt/desktop | nothing packaging-related; PK1 line added |

## Security requirements (brief)
| Requirement | Status | Evidence |
|---|---|---|
| maintainer scripts idempotent | pass | run.sh "idempotent: postinst configure again exits 0 and changes nothing under /etc", "remove again: postrm remove exits 0" |
| `set -e` | pass | packaging/deb/postinst:12, postrm:8; run.sh "stops on the first error (set -e)" |
| no network in postinst | pass | stubs for curl/wget/gpg/apt*/ssh/git/nc log calls: "maintainer scripts call no network…" ok; m2 proves the check fails on a curl call |
| keep a user-edited apt source | pass | "upgrade over an edited source: the edit is kept" (not a conffile, decision 1) |
| keyring read-only root:root 0644 | pass | file list `-rw-r--r-- 0/0 ./usr/share/keyrings/vr-ide.gpg`; binary, public key only, fingerprint checked |
| package installs no service | pass | "package installs no service" + no systemctl/invoke-rc.d/deb-systemd-* calls |
| symlink attacks on /etc/apt/sources.list.d (CWE-59) | pass | "postinst leaves an existing symlink in place", planted .dpkg-new symlink not written through |

## Self-review
- Diff limited to the board's files; no PK2/PK3 files written (no packaging/apt/build-flat-repo.sh, packaging/get/*, tests/apt, tests/get, .github).
- Every asset in Cargo.toml is in run.sh's expected list and vice versa; same() compares every non-built asset with its repo source.
- Nothing left running: the only background task (cargo check) finished; no server, watcher or browser started.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged or committed: `git status --short` shows ` M crates/vr-ide/Cargo.toml`, `?? packaging/`, `?? tests/` |
| BASE-14 | pass | the long command (cargo check) ran as a background task; no sleep/poll loop |
| BASE-15 | pass | no process stopped; nothing of mine left running |
| BASE-16 | pass | ported vr-telex's design (Reuse table); capabilities.md line added |
| BASE-17 | pass | cargo-deb missing → reported to leader, not installed; no tool written to $TEAM_TOOLS |
| BASE-24 | pass | no merge, nothing staged |
| COST-8 | pass | project files written with Write/Edit only (no heredocs); few batched reads |
| COST-13 | pass | throwaway stager and logs in $TEAM_WS/qa-artifacts/PK1/ only |
| USER-20 "Rust builds never run in parallel and never per task … (amended) each task may run ONE queued compile check" | pass | one cargo command: `run-heavy.sh cargo check --workspace --all-targets` (exit 0); no cargo test/build/deb |

## Fix round 1
Review of d9b83df: four minors, applied in the same worktree (Edit only, no cargo). Files changed this round: packaging/deb/postinst, tests/deb/run.sh, crates/vr-ide/Cargo.toml (uncommitted, on top of d9b83df).
1. fixed — packaging/deb/postinst: `SHIPPED_SHA256` lists the sha256 of every vr-ide.sources template ever shipped (today one: 19349c4c…aaff9). On configure: absent → write; equal to the template → nothing; a regular file (never a symlink/FIFO: `[ -f ] && [ ! -L ]` before hashing) whose sum is listed → replaced through the same `.dpkg-new` + `mv` write, with "updated …" message; anything else → kept with the "kept your …" message. Tests added: "postinst lists the packaged apt source's sha256 as shipped" (guards forgetting to add a new sum); a copy of the packaged postinst gets the sum of a made-up older template (URIs …/download/v0.0.1/) added, then: stale shipped template replaced (0644, no .dpkg-new left) and the message printed; the same older template with "Enabled: no" appended is kept; a symlink to a listed template is left in place.
2. fixed — tests/deb/run.sh: static check per maintainer script, after taking out quoted text (the messages) and comments: `(^|[^a-z-])(curl|wget|apt(-get|-key)?|gpg|gpgv|systemctl|service|invoke-rc\.d|update-rc\.d|deb-systemd-(helper|invoke)|ssh|nc)([^a-z-]|$)`; prints the offending line.
3. fixed — the two bare `run_script postinst configure` calls are now checks ("purge: postinst configure exits 0", "leftover .dpkg-new: postinst configure exits 0"); the new stale block's set-up runs are checks too.
4. fixed — Cargo.toml `recommends = "git, openssh-client, fonts-dejavu-core, xdg-utils"` (ai/login.rs runs xdg-open); RECOMMENDS in run.sh adds xdg-utils (the throwaway stager's control line too).
Not touched: product code (the open-window HelperFileMismatch finding is PK4).

### New states (round 1)
- Replacing an unedited older source on upgrade: writes through `.dpkg-new` + rename (no partial file, no symlink followed: a leftover .dpkg-new is removed first, a symlink at the target is never hashed or replaced); an interrupted run leaves either the old or the new file, and a rerun is idempotent (equal → nothing). A FIFO/device at the path is not hashed (`-f` guard), so no hang in is_shipped. Tests: stale replaced, edited kept, symlink kept, planted .dpkg-new symlink (existing).

### Commands + output
- `shellcheck tests/deb/run.sh packaging/deb/postinst packaging/deb/postrm` → clean; `bash -n tests/deb/run.sh`, `sh -n packaging/deb/postinst` → clean.
- Stager re-run (qa-artifacts/PK1/fix1-run.log): 134 ok, 0 FAIL, exit 0, `PASS (pending: packaging/get/vr-ide-install.sh from task PK2 not compared)`; new lines include `ok Recommends lists xdg-utils`, `ok postinst names no network, service or package tool outside comments and messages`, `ok postinst lists the packaged apt source's sha256 as shipped`, `ok upgrade over a stale shipped template: replaced by the packaged one (0644, no .dpkg-new left)`, `ok upgrade over an edited older template: the edit is kept`.
- Red, on copies (BASE-51): wt-old = d9b83df's postinst → `FAIL postinst lists the packaged apt source's sha256 as shipped`, `FAIL … replaced by the packaged one`, `FAIL … postinst says so` (+ the stale-copy set-up) — 4 failed, exit 1 (fix1-wt-old.log). wt-wget = postinst with `/usr/bin/wget -q https://example.invalid/ || true` → the PATH-stub check still says `ok … call no network`, the new static check `FAIL postinst names no network …` with `13:/usr/bin/wget …` — exit 1 (fix1-wt-wget.log).
- No cargo command this round (USER-20). Scratch copies left in qa-artifacts/PK1/ (wt-old, wt-wget, out-wt-old, out-wt-wget) besides the earlier ones; rm was denied before.

### Rule compliance (round 1)
Rows above unchanged and still hold: BASE-11/24 (nothing staged; `git status --short`: M crates/vr-ide/Cargo.toml, packaging/deb/postinst, tests/deb/run.sh), BASE-16 (vr-telex design kept, extended), COST-8 (Edit tool only on project files; the mutated copies were written by redirect under $TEAM_WS), USER-20 (no cargo this round). Nothing left running.
