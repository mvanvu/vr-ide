# PK2 Flat apt repo builder + vr-ide install/update script + their tests
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/pk2 (branch team/pk2 from master 581110a). Nothing staged or committed.

## Progress
- read plan 02_plan-apt.md and vr-telex sources (build-flat-repo.sh, embed-key.sh, vr-telex-install.sh, tests/apt/run.sh, tests/get/run.sh)
- wrote the three packaging scripts (ported, vr-ide names), embedded the key with embed-key.sh itself
- wrote tests/get/run.sh and tests/apt/run.sh; bash -n + shellcheck clean
- ran both tests in a scratch tree with PK1 stand-ins: PASS / PASS; mutation checks red; ran in the worktree (pre-PK1): expected failures only

## Files changed (all new, mode 755)
- packaging/apt/build-flat-repo.sh — signed flat apt repo (Packages, Packages.gz, Release, InRelease, Release.gpg) for one `vr-ide_<ver>_amd64.deb`; signs only with the key pinned in packaging/apt/vr-ide.asc (APT_PINNED_KEY overrides, tests only), then re-verifies InRelease and Release.gpg with gpgv against that key alone before writing anything to <out-dir>.
- packaging/get/vr-ide-install.sh — install/update script (shipped by PK1 as /usr/bin/vr-ide-update and as release asset vr-ide-install.sh). Embeds the release key (copy of ../vr-telex/packaging/apt/vr-telex.asc, fpr 2C30E91F97E5A566BEFF373736C30B9165329B85, D227).
- packaging/get/embed-key.sh — writes packaging/apt/vr-ide.asc into the install script; `--check` mode for tests. Adds explicit "no such file" errors for key/script.
- tests/get/run.sh — 121 checks (fake releases over 127.0.0.1, stubs for sudo/apt/dpkg-query/dpkg/id).
- tests/apt/run.sh — 63 checks (throwaway key, GitHub-like redirecting loopback server, apt-get in a throwaway APT_CONFIG root).

## Deviations from vr-telex (with reason)
- No `vr-telex-setup` step: vr-ide has no per-user setup; after `sudo apt install -y <deb>` the script prints how to start (`vr-ide`), update (`vr-ide-update` or `sudo apt update && sudo apt upgrade`) and remove (`sudo apt remove vr-ide`).
- Root is still refused (vr-telex's reason was the per-user setup; here the reason is least privilege: downloads and checks run as the user, only apt gets root via sudo).
- Test seams renamed: VR_IDE_RELEASE_URL (official URL or http://127.0.0.1:<port>/ only), VR_IDE_TEST_KEY (refused unless the URL is loopback).
- Extra tests over vr-telex: downloads land in a 700 temp dir (wget spy); a signed+hashed .deb holding another package is refused; offline run (wget fails) refused with the network reason; default run really targets the official URL; Debian version order (0.10.0-1 > 0.9.0-1); embed-key refuses a private key; builder default pin = packaging/apt/vr-ide.asc; builder refuses another package's file name; InRelease does not verify with another key.
- README checks (tests/get) and release.yml checks (tests/apt) print `skip` until PK3 adds them (README naming vr-ide-install.sh / .github/workflows/release.yml existing); once present they are enforced.

## How the tests run (exact commands)
Gate (after PK1 merges, from the repo root): `bash tests/get/run.sh` and `bash tests/apt/run.sh` (CI may pass the real .deb: `bash tests/apt/run.sh target/debian/vr-ide_<ver>-1_amd64.deb`). Needs dpkg-deb, apt-ftparchive, apt-get, gpg, gpgv, python3, wget, curl, perl; no root, no network, host apt state untouched. Keep logs: VR_IDE_GET_KEEP=1 / VR_IDE_APT_KEEP=1.

PK1 dependencies: tests/get needs packaging/apt/vr-ide.asc (= ../vr-telex/packaging/apt/vr-telex.asc byte for byte); tests/apt needs packaging/deb/vr-ide.sources with exactly `URIs: https://github.com/mvanvu/vr-ide/releases/latest/download/` and `Signed-By: /usr/share/keyrings/vr-ide.gpg` (else it stops with `error: missing ...`/`URIs is not ...`).

### Evidence
Scratch tree with PK1 stand-ins (`bash .ai-dev-team/workspace/qa-artifacts/PK2/sync-tree.sh` copies the PK2 files + README, vr-telex.asc as vr-ide.asc, a stand-in vr-ide.sources), then `bash tests/get/run.sh`, `bash tests/apt/run.sh` there:
```
get rc=0
apt rc=0
== get: 121 ok, 0 FAIL
skip  README install/update/remove lines (README has no Install section naming vr-ide-install.sh yet)
PASS
== apt: 63 ok, 0 FAIL
skip  release.yml checks (.github/workflows/release.yml does not exist yet)
PASS
no temp leftovers
```
In the worktree itself (PK1 not merged yet) — expected failures only:
```
tests/get: rc=1, 117 ok
FAIL  packaging/apt/vr-ide.asc exists
FAIL  the script embeds exactly packaging/apt/vr-ide.asc
FAIL  packaging/apt/vr-ide.asc holds one key, fingerprint 2C30E91F97E5A566BEFF373736C30B9165329B85
FAIL  embed-key.sh --check passes on the committed script
tests/apt: error: missing .../packaging/deb/vr-ide.sources (the package's apt source)
```
Lint: `bash -n` on all five, `sh -n packaging/get/vr-ide-install.sh`, `shellcheck` on all five → SHELLCHECK-CLEAN.
Key: `bash packaging/get/embed-key.sh --check packaging/get/vr-ide-install.sh ../vr-telex/packaging/apt/vr-telex.asc` → holds; `cmp` of the embedded block with vr-telex.asc → SAME.

Mutation (red) checks, in the scratch tree, restored by re-sync (`cmp` vs worktree → restored):
- install script skips the sha256 compare → `FAIL wrong sha256 for the .deb: exits non-zero` / `no sudo / apt call`
- test key accepted with any URL → 4 FAILs on the test-key-with-official-URL cases
- builder skips the pinned-key check → `FAIL refuses a signing key that is not the pinned one`, `FAIL default pin is packaging/apt/vr-ide.asc ...`

## Notes for PK3
- release.yml publish job: `APT_GPG_KEY=<fpr> GNUPGHOME=... APT_GPG_PASSPHRASE=... packaging/apt/build-flat-repo.sh <dir>/vr-ide_<ver>-1_amd64.deb <dir>`; upload with a line matching `^ +files=\(.*Packages Packages\.gz Release InRelease Release\.gpg` (tests/apt checks `packaging/apt/build-flat-repo.sh` and that regex once release.yml exists).
- Release assets (latest): `vr-ide_<ver>-1_amd64.deb`, `vr-ide-install.sh`, `SHA256SUMS` (lists the .deb and vr-ide-install.sh, `sha256sum` format, exactly one `vr-ide_*_amd64.deb`), `SHA256SUMS.asc` (armored detached signature with the pinned key), Packages, Packages.gz, Release, InRelease, Release.gpg.
- Also keep publishing the vr-server helper assets `vr-server-<triple>` on the tagged release: crates/vr-remote/src/fetch.rs downloads `https://github.com/mvanvu/vr-ide/releases/download/v<version>/vr-server-<triple>`.
- README Install section, exact lines tests/get will enforce once README names vr-ide-install.sh: `wget -qO- https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh | sh`, `vr-ide-update`, `sudo apt remove vr-ide` (each on its own line, e.g. in code blocks).
- test.yml: run `bash tests/get/run.sh` and `bash tests/apt/run.sh [deb]`.
- RELEASING.md: port ../vr-telex/packaging/get/RELEASING.md; key rotation = replace packaging/apt/vr-ide.asc, then `packaging/get/embed-key.sh`.

## Out-of-scope issues noticed
- None in code. Reading $TEAM_STATE/project-profile.md was denied by the permission classifier; not needed for shell scripts (USER-20: no cargo).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| flat apt repo builder | ../vr-telex/packaging/apt/build-flat-repo.sh | ported, vr-ide names/description/default pin |
| install/update script | ../vr-telex/packaging/get/vr-telex-install.sh | ported, setup step dropped, VR_IDE_* seams |
| key embedder | ../vr-telex/packaging/get/embed-key.sh | ported, vr-ide defaults, missing-file errors |
| tests | ../vr-telex/tests/{apt,get}/run.sh | ported + extra security cases |

## Security requirements (brief)
| Requirement | Status | Evidence |
|---|---|---|
| installs only what SHA256SUMS.asc verifies with the embedded key (gpgv) | pass | vr-ide-install.sh: gpgv --keyring <embedded key> with empty GNUPGHOME; tests/get "signed by another key (also in ~/.gnupg/trustedkeys.gpg)", "SHA256SUMS changed after signing", "no SHA256SUMS.asc", "loopback release without the test key (pinned key used)" all refused, no sudo |
| downloads into a private temp dir | pass | umask 077 + mktemp -d; tests/get "all three downloads land in a private temp dir (mode 700)"; "temp dir removed" on every path |
| verifies hashes of the exact files it installs (no TOCTOU) | pass | sha256 of $TMP/$deb, then dpkg-deb fields, then `sudo apt install -y $TMP/$deb` from a dir only the user can write; tests/get "the .deb apt gets is the released one (sha256)" recorded by the sudo stub at call time; mutation removing the compare turns it red |
| builder signs then verifies with the pinned key | pass | build-flat-repo.sh refuses a non-pinned signing key and re-verifies both signatures with gpgv + pinned key only; tests/apt "refuses a signing key that is not the pinned one", "default pin is packaging/apt/vr-ide.asc", "InRelease verifies with the key", "does not verify with another key" |

## Self-review
- Diff limited to the five PK2 files; no crates/**, packaging/deb/*, packaging/apt/vr-ide.asc or .github.
- Passphrase never on a command line (pipe to --passphrase-fd 0), never printed (tests/apt checks).
- Test seams cannot weaken a real run: test key only with a loopback base URL; any other base URL refused before download.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git add/commit/stash/checkout/reset run; `git status --short` shows `?? packaging/`, `?? tests/` untracked |
| BASE-16 | pass | `## Reuse` table: all four pieces ported from ../vr-telex with vr-ide names |
| BASE-24 | pass | no merge conflict in this task; nothing staged |
| COST-8 | pass | files written whole with Write, two small Edit calls; scratch scripts only under $TEAM_WS/qa-artifacts/PK2/ |
n-a: none
