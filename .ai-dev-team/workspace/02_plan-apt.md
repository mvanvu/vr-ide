# Plan: vr-ide as a Debian package updated by `apt upgrade` (mirrors ../vr-telex)

Source of the pattern: /home/rainy/DEV/vr-telex — packaging/{deb,apt,get}, tests/{deb,apt,get}/run.sh,
.github/workflows/{release,test}.yml, packaging/get/RELEASING.md, crates/vr-telex/Cargo.toml [package.metadata.deb].

Flow: tag v<version> on master → CI builds the .deb with cargo-deb (+ the musl vr-server helpers from
scripts/build-server.sh, packaged at /usr/share/vr-ide/server/<triple>/vr-server, where crates/vr-remote/src/builds.rs:101
already looks: <exe dir>/../share/vr-ide/server) → tests → owner-approved publish job signs SHA256SUMS and a flat apt repo
(Packages, Packages.gz, Release, InRelease, Release.gpg) and uploads them with the .deb, the helpers and vr-ide-install.sh to
the GitHub Release (latest). The package writes /etc/apt/sources.list.d/vr-ide.sources + /usr/share/keyrings/vr-ide.gpg, so
`sudo apt update && sudo apt upgrade` installs new releases; /usr/bin/vr-ide-update = the install script.

Signing key (D227): reuse the vr-telex release key (fingerprint 2C30E91F97E5A566BEFF373736C30B9165329B85, public key
../vr-telex/packaging/apt/vr-telex.asc) copied as packaging/apt/vr-ide.asc; the owner adds the secret to vr-ide's
`apt-release` environment (owner steps, held for the user).

Rows:
| ID | Title | Owner | Files | Model |
|---|---|---|---|---|
| PK1 | Debian package: cargo-deb metadata, deb assets (binary, helpers, desktop entry, apt source, keyring, maintainer scripts, copyright), tests/deb/run.sh | be | crates/vr-ide/Cargo.toml [package.metadata.deb], packaging/deb/*, packaging/apt/vr-ide.asc, tests/deb/run.sh | opus |
| PK2 | Flat apt repo builder + install/update script + their tests | be | packaging/apt/build-flat-repo.sh, packaging/get/{vr-ide-install.sh,embed-key.sh}, tests/apt/run.sh, tests/get/run.sh | opus |
| PK3 | CI release/test workflows + RELEASING.md + README Install section | be | .github/workflows/{release,test}.yml, packaging/get/RELEASING.md, README.md (Install) | opus, after PK1+PK2 |
Gate: bash tests/deb/run.sh, tests/get/run.sh, tests/apt/run.sh (local, no network/root) on a locally built .deb (cargo-deb), shellcheck if present.
Held for the user (outward/owner): create GitHub environment apt-release + reviewer, secret APT_GPG_PRIVATE_KEY, tag ruleset, first tag push / release approval.
