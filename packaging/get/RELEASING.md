# Releasing (maintainers)

Users install and update with `vr-ide-install.sh` (README > Install); the package ships the
same file as `/usr/bin/vr-ide-update`. It downloads from
`https://github.com/mvanvu/vr-ide/releases/latest/download/`:

- `vr-ide_<version>-1_amd64.deb`
- `vr-ide-install.sh`
- `SHA256SUMS` (both files above) and `SHA256SUMS.asc` (detached, armored signature)

and installs only when `SHA256SUMS.asc` verifies with the key embedded in the script.

The package also writes the apt source `/etc/apt/sources.list.d/vr-ide.sources` (from
`packaging/deb/vr-ide.sources`) with the key `/usr/share/keyrings/vr-ide.gpg`
(`packaging/deb/vr-ide.gpg`), so `apt update && apt upgrade` reads the flat apt repository
published with each release: `Packages`, `Packages.gz`, `Release`, `InRelease` and
`Release.gpg` (`packaging/apt/build-flat-repo.sh`), beside the .deb. apt asks for
`<base>/./InRelease`, `<base>/./Packages.gz` and `<base>/<deb name>`; GitHub redirects each to
the asset of the latest release. Only the latest version is offered.

Each release also carries the remote helpers `vr-server-x86_64-unknown-linux-musl` and
`vr-server-aarch64-unknown-linux-musl`: the same files the package installs under
`/usr/share/vr-ide/server/<triple>/vr-server`. An app of that version that finds no helper beside
it downloads `https://github.com/mvanvu/vr-ide/releases/download/v<version>/vr-server-<triple>`
(`crates/vr-remote/src/fetch.rs`) and keeps it only when its size and SHA-256 equal the values
compiled into the app, so they need no checksum file and no signature. In all, a release has
eleven files. (v0.1.0 was published without the two separate helper files: its helpers exist only
inside its .deb, where they match the committed pins.)

`scripts/install.sh` (the install from source) installs the same two helpers beside the app it
builds, so users never need zig. Before the build it downloads the release's `SHA256SUMS` and the
.deb it names, checks the .deb's SHA-256 against it, and reads
`./usr/share/vr-ide/server/<triple>/vr-server` out of the .deb to stdout (`dpkg-deb
--fsys-tarfile`, or `ar` + `tar`; nothing is installed). A helper the .deb does not carry comes
from the separate `vr-server-<triple>` file. Each helper is kept only when its size and SHA-256
equal the pins in `crates/vr-remote/server-release.toml` of the checkout; a mismatch or a failed
download stops it before anything is installed, and a triple the release carries nowhere is
skipped with a warning.

What the official package carries, so a user installs nothing else for vr-ide itself:

| Runtime piece | In the .deb | Source |
|---|---|---|
| `vr-ide` binary (the tree-sitter grammars are compiled in) | `/usr/bin/vr-ide` | `cargo deb` |
| remote helper, x86_64 and aarch64 (static musl) | `/usr/share/vr-ide/server/<triple>/vr-server` | `dist/server/` from `scripts/build-server.sh --release` |
| updater | `/usr/bin/vr-ide-update` | `packaging/get/vr-ide-install.sh` |
| app-menu entry and icon | `/usr/share/applications/`, `/usr/share/icons/hicolor/scalable/apps/` | `packaging/deb/vr-ide.desktop`, `assets/vr-ide.svg` |
| apt source and release key | `/usr/share/vr-ide/vr-ide.sources`, `/usr/share/keyrings/vr-ide.gpg` | `packaging/deb/` |
| README and docs | `/usr/share/doc/vr-ide/` | `README.md`, `docs/*.md` |

`Depends` holds only base-system libraries a desktop already has: `libc6` and `libgcc-s1`
(`$auto`, from `dpkg-shlibdeps`) and the window libraries the binary opens at run time, which
`dpkg-shlibdeps` cannot see: `libx11-6`, `libx11-xcb1`, `libxcursor1`, `libxi6`,
`libxkbcommon0`, `libxkbcommon-x11-0`, `libwayland-client0`. `Recommends` (installed by apt by
default) names the programs vr-ide starts for optional features: `git` (Git panel),
`openssh-client` (SSH sessions and workspaces), `fonts-dejavu-core` (the preferred window font;
any installed monospace font works) and `xdg-utils` (opening links and the agent login page).

## Publishing a release

1. Bump `[workspace.package] version` in `Cargo.toml` and refresh `Cargo.lock`
   (`cargo update --workspace --offline` or any build), merge to `master`. Leave
   `crates/vr-remote/server-release.toml` alone: the release workflow builds the helpers, writes
   that manifest and commits it to `master` itself once the release is published (D229). A
   manifest committed by hand for the new version is refused when its hashes differ from the
   release build (a checkout would compile hashes that no published helper has).
2. Tag that `master` commit `v<version>` and push the tag.
3. `.github/workflows/release.yml` runs four things:
   - `test`: the whole `.github/workflows/test.yml` on the tagged commit (rustfmt, clippy,
     shellcheck, `cargo test --workspace`, the `remote_guard` sweep, `tests/get/run.sh`,
     `tests/apt/run.sh`).
   - `build`, beside it: refuses a tag that is not on `master` or whose version is not the
     workspace version, installs the Rust toolchain `rust-toolchain.toml` pins, zig
     (sha256-pinned; community mirrors first, then ziglang.org), cargo-zigbuild and cargo-deb
     3.8.0, runs `scripts/build-server.sh --release` (the helpers, and this version's release
     manifest in the runner's checkout; the manifest is kept as the build artifact
     `server-release` and shown in the job summary), then `cargo deb -p vr-ide --locked`, so the
     packaged binary carries the hashes of exactly these helpers; the .deb's name must match the
     tag. Then `tests/deb/run.sh` (with `VR_IDE_DEB_STRICT=1` and cargo-deb's log),
     `tests/get/run.sh` and `tests/apt/run.sh` on the real .deb, and a check that the helpers to
     publish are the ones inside the .deb.
   - `publish`, after both: waits for the owner's approval (environment `apt-release`), writes
     `SHA256SUMS`, signs it with the release key (only the pinned fingerprint is accepted) in a
     temp GnuPG home removed on exit, checks the signature with gpgv against
     `packaging/apt/vr-ide.asc`, builds and signs the apt repository with the same key
     (`packaging/apt/build-flat-repo.sh`, which checks both signatures with the pinned key), and
     uploads the eleven files to the GitHub Release (created as the latest release). It ends
     green only when the release is published (not a draft) and is the latest release.
   - `record-manifest`, after `publish`: waits for the owner's approval (same environment),
     checks that the manifest names this version and the SHA-256 and size of both published
     `vr-server-<triple>` assets, then commits only `crates/vr-remote/server-release.toml` to
     `master` through the GitHub contents API ("Release the remote helper for v<version>"). It
     never replaces a manifest of a newer version, nor other hashes for the same version; a
     re-run when `master` already has this file changes nothing. From then on
     `scripts/install.sh` on `master` installs these prebuilt helpers (checked against the
     committed pins), and a from-source build of this version can download them.
4. If the `publish` job fails, re-run only that job ("Re-run failed jobs"): it reuses the build
   job's files, so the files it replaces on the release keep the same hashes and apt clients never
   see an `InRelease` that does not match. A release left as a draft by an earlier run is
   published (and made the latest) once all files are up; the job fails if the release is still a
   draft or not the latest at the end. A full re-run rebuilds the .deb and the helpers, and the
   `publish` job refuses to replace a published .deb or helper with different bytes; for a new
   build, bump the version and tag again. Only a draft that holds such different files (nothing
   of it was ever public) may be deleted with `gh release delete <tag>` (the tag stays) before
   running the whole workflow again. If `record-manifest` fails, re-run only that job.

Local tests: `bash tests/get/run.sh` (throwaway keys, local HTTP server, stubbed sudo and apt; no
network, no root), `bash tests/apt/run.sh [deb]` (throwaway key, a local server that redirects
like GitHub, apt-get in a throwaway apt root) and, on a built package,
`bash tests/deb/run.sh <deb> --build-log <cargo-deb log>` (see its header for the build steps).

## Signing key

- vr-ide signs with the project-a release key (decision D227: one owner, one key in custody).
  Fingerprint `2C30E91F97E5A566BEFF373736C30B9165329B85` (RSA 4096, sign + certify, no subkeys),
  expires 2029-11-26. Public key: `packaging/apt/vr-ide.asc` (a copy of project-a's
  `packaging/apt/project-a.asc`; its user id names the project-a apt repository); the same key is
  embedded in `packaging/get/vr-ide-install.sh` (`tests/get/run.sh` fails when the two differ)
  and packaged as `packaging/deb/vr-ide.gpg` (`tests/deb/run.sh` checks it).
- The secret key lives only in a dedicated GnuPG home outside the repository (below `$KEYHOME`)
  and in the secret `APT_GPG_PRIVATE_KEY` (+ `APT_GPG_PASSPHRASE` if it has one) of the GitHub
  environment `apt-release`, in each of the two repositories.

### Renewing before it expires

Do this a few months before the expiry date, together with project-a (same key: renew it once,
then do steps 2-5 in both repositories). The fingerprint does not change.

1. Extend the expiry (here by 3 years):
   `gpg --homedir "$KEYHOME" --quick-set-expire 2C30E91F97E5A566BEFF373736C30B9165329B85 3y`
2. Re-export the public key into the repository:
   `gpg --homedir "$KEYHOME" --armor --export 2C30E91F97E5A566BEFF373736C30B9165329B85 >packaging/apt/vr-ide.asc`
3. Regenerate the embedded copy and the packaged keyring:
   `packaging/get/embed-key.sh` and
   `gpg --dearmor <packaging/apt/vr-ide.asc >packaging/deb/vr-ide.gpg`, then
   `bash tests/get/run.sh` and `bash tests/deb/run.sh <deb>`. Commit the three files.
4. Update the CI secret (piped, never written to a file):
   `gpg --homedir "$KEYHOME" --armor --export-secret-keys 2C30E91F97E5A566BEFF373736C30B9165329B85 | gh secret set APT_GPG_PRIVATE_KEY --env apt-release --repo mvanvu/vr-ide`
5. Publish a release. gpgv does not reject signatures made by an expired key, so old
   `vr-ide-update` copies keep working; the new script carries the renewed key. apt does reject
   them (EXPKEYSIG): the release with the renewed keyring must be published, and installed by
   `apt upgrade`, before the old expiry date, or users on apt updates have to run
   `vr-ide-update` once.

A new key (new fingerprint) is the same steps with the new key; installed copies of
`vr-ide-update` only trust the old key, so publish one last release signed with the old key whose
script embeds the new key, before switching the secret. Moving vr-ide to a key of its own is the
same procedure; project-a is not affected.

## Release gate (one-time setup by the owner)

The signing key is readable only by the `publish` job, which runs in the environment
`apt-release`; the `build` job refuses a tag whose commit is not on `master`. These steps are done
once, by the repository owner, with `gh` logged in as that owner. Until they are done (and the
first `v*` tag is published) there is no package: README > Install > From source is the only
route.

1. Create the environment with the owner as required reviewer and only `v*` tags allowed to
   deploy to it:

   ```sh
   owner_id=$(gh api users/mvanvu --jq .id)
   gh api -X PUT repos/mvanvu/vr-ide/environments/apt-release --input - <<JSON
   {"reviewers": [{"type": "User", "id": $owner_id}],
    "deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
   JSON
   gh api -X POST repos/mvanvu/vr-ide/environments/apt-release/deployment-branch-policies \
     -f name='v*' -f type=tag
   ```

2. Store the key in the environment (piped, never written to a file) and keep no
   repository-wide copy:

   ```sh
   gpg --homedir "$KEYHOME" --armor --export-secret-keys 2C30E91F97E5A566BEFF373736C30B9165329B85 |
     gh secret set APT_GPG_PRIVATE_KEY --env apt-release --repo mvanvu/vr-ide
   gh secret set APT_GPG_PASSPHRASE --env apt-release --repo mvanvu/vr-ide   # only if the key has one; prompts
   gh secret list --repo mvanvu/vr-ide                     # must not list APT_GPG_*
   gh secret list --env apt-release --repo mvanvu/vr-ide   # must list them
   ```

3. Let only repository admins (the owner) create, move or delete `v*` tags:

   ```sh
   gh api -X POST repos/mvanvu/vr-ide/rulesets --input - <<'JSON'
   {"name": "release tags", "target": "tag", "enforcement": "active",
    "conditions": {"ref_name": {"include": ["refs/tags/v*"], "exclude": []}},
    "rules": [{"type": "creation"}, {"type": "update"}, {"type": "deletion"}],
    "bypass_actors": [{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]}
   JSON
   ```

   (`actor_id` 5 is the Admin role.)

4. If `master` is protected (a branch ruleset or protection that requires pull requests or
   blocks direct pushes), let the `record-manifest` job through: add the GitHub Actions app as a
   bypass actor of that rule (its commit is owner-approved through `apt-release`). Otherwise the
   job fails after the release is out; the manifest it wanted to commit is in the run's summary.

5. Check: push a test tag on a commit that is not on `master` (for example
   `git tag v0.0.0-gate <branch commit> && git push origin v0.0.0-gate`): the `build` job fails at
   "Refuse a tag that is not on master" and nothing is published. Delete the tag afterwards
   (`git push origin :refs/tags/v0.0.0-gate`).

6. Publish the first release (Publishing a release, above) and approve its `publish` and
   `record-manifest` jobs. From
   then on the README's install command works.
