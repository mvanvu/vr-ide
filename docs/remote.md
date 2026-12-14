# SSH connections in the explorer

The explorer has an **SSH** section that lists your saved connections. Click one to connect: its
server folder appears in the explorer and a terminal on the server opens full screen. Files,
editing and saving, project search, go to file and the git views all work on the server like on a
local folder. vr-ide uses your system `ssh` (OpenSSH), so your `~/.ssh/config`, keys, agent and
known hosts apply as in a terminal. This page is the full description; the short version is in the
[README](../README.md#ssh-connections-in-the-explorer).

- [Requirements](#requirements)
- [Add or edit a connection](#add-or-edit-a-connection)
- [Connect](#connect)
- [Host key](#host-key)
- [Details and failures](#details-and-failures)
- [Terminals](#terminals)
- [Disconnect](#disconnect)
- [Remove](#remove)
- [Secret store](#secret-store)
- [After a restart](#after-a-restart)
- [The helper: what is installed, built and downloaded](#the-helper)
- [Releasing the helper (maintainers)](#releasing-the-helper-maintainers)

## Requirements

- On your machine: `ssh` (OpenSSH client) 8.4 or newer on `PATH`. For an app without a local
  helper file (see [The helper](#the-helper)) also `curl`.
- On the server: Linux on x86_64 or aarch64, a `sh`, a checksum tool (`sha256sum`, `shasum` or
  `openssl`), a home folder you can write and that allows running programs (not `noexec`). No
  root, no sudo, nothing to install by hand.
- Optional on the server: `git` (git views).
- Optional on your machine, to keep a password or key passphrase: a Secret Service (GNOME
  Keyring, KWallet) or the Linux kernel keyring; see [Secret store](#secret-store).

## Add or edit a connection

Click `+` on the SSH header (or press `enter` on the header or on `+ Add connection`). The form
asks for a name, host, port, user, the sign-in method (Default, password or key file), the
key file when you pick one and the start folder. A new connection starts on Default, which uses
your own ssh keys and agent. A jump host is not a form field: it comes from `ProxyJump` in your
`~/.ssh/config`. Example values: host `host.example` or `192.0.2.10`, key file
`/home/user/.ssh/id_example`, start folder `/home/user/project-a`.

- **Save** stores the entry; the row `○ name` appears sorted by name.
- **Test connection** tries the connection and shows one result line. It saves nothing except a
  host key you accept.
- **Edit** is in the row's menu (or the `Edit` action of a status line). A saved secret shows as
  `•••••••• saved (type to replace)`. When the host, port, user, sign-in method or key file
  changes, the secret field empties and asks for it again; putting the fields back brings
  `saved` back. The stored secret is replaced or deleted on **Save** only; Cancel keeps it.
- In a password or passphrase field `backspace` clears the whole value and copy / cut are
  refused. `tab` / `shift+tab` move between fields, `enter` saves, `esc` cancels.

## Connect

Click the row (or `enter`, then Connect). The row shows `◌ connecting…` and the secret is read
silently from the [secret store](#secret-store). The SSH tab opens full screen only once the
connection is up: the row goes through `◌ starting helper…` and turns `●`, and the server folder
fills the tree. A failed attempt opens no tab; the row shows the problem as a status line.
Connect, Retry and Test connection are the only things that start a login; vr-ide never retries a
failed sign-in by itself.

Up to 16 connections can be open in one window. The 17th is refused with a notice and the row
stays `○`.

## Host key

The first time you connect to a server, an **Unknown Host Key** dialog shows the connection
name, host, port, key type and fingerprint. It starts on **Cancel** and ignores input for 500 ms
after it opens and after each focus move; only `left` (or `tab`) to **Accept**, then `enter`,
accepts. Cancel, `esc` or 2 minutes without an answer cancels the attempt. Accepting lets `ssh`
write the key to your `known_hosts`.

When the key of a known server **changed**, the row's status line shows `host key changed · Details`.
Details explains it and offers a `ssh-keygen -R host.example` command to copy. There is no
accept button for a changed key: fix `known_hosts` yourself and connect again.

## Details and failures

A problem shows as a status line under the row (the row itself carries the `!`), for example
`password rejected · Edit · Retry`, `offline · Retry`, `keyring locked · Retry` or
`server asked for input · Details`. Click
the line (or put the cursor on it and press `enter`) to run its main action. **Details** opens a
dialog with the full text. A failed sign-in is tried once only; nothing is tried again until you
Retry or Edit.

When a connection drops, the row shows `◌ reconnecting (1/3)` to `(3/3)` and the open SSH tabs
show a lost banner; after a reconnect the tabs offer `enter` to restart their shell, and when it
gives up the row shows `offline · Retry`. An automatic reconnect that meets a failed sign-in,
a locked keyring or an unknown host key stops at once and shows the matching status line.
A row that keeps its place and tabs after a failure (offline, server not supported) also offers
**Disconnect** in its menu, right after Retry; it closes the place and its tabs and leaves the row
not connected.

A server or jump host that asks for input vr-ide does not answer (a one-time code, an unknown
prompt, a jump-host password) is refused. For a jump host set in `~/.ssh/config` the Details text
says that vr-ide answers only the saved host's own prompts: sign in once from a terminal to trust
the jump host's key, and use a key or agent for it.

## Terminals

A terminal on a saved connection opens from the connection's explorer menu (**New Terminal**) or
with `ctrl+n` in one of its SSH tabs; panel terminals are always local. An SSH tab is a tab in the
editor tab strip and starts full screen. A connection holds at most 16 tabs.

In an SSH tab every key goes to the server program except the `[terminal]` keys: `ctrl+n` opens
another SSH tab on the same connection, `ctrl+w` closes that tab only (the connection stays),
``ctrl+` `` shows or hides the local panel, `f1` opens the command window and runs commands on that
connection, `f11` toggles full screen. See [keymap.md](keymap.md#terminal). To leave an SSH tab:
`f11` (out of full screen), then `f1` and Explorer: Focus, Next Tab or Focus Editor, or click the
explorer or another tab. Closing the last tab leaves the connection open; Disconnect is in its
explorer menu.

## Disconnect

Open the row's menu and choose **Disconnect**. Its tabs close, then the helper, then the
connection; the row returns to `○`. A dialog asks first only when a file of the connection has
unsaved changes or one of its tabs runs a program other than the shell; it starts on Cancel.
Reloading or quitting with live connections asks the same way and disconnects all of them.

## Remove

**Remove…** in the row's menu deletes the entry and its stored secret. It also deletes the helper folder on
the server when the connection is connected in this window; otherwise the helper stays there. A connected entry also lists its unsaved files and running programs; the
dialog starts on Cancel. vr-ide never touches `~/.ssh`.

## Secret store

A password or key passphrase you type in the form can be kept so that connecting needs no
typing. vr-ide never writes it to a file and never shows it.

- **Secret Service** (GNOME Keyring, KWallet, through D-Bus): the form says `Kept in the system
  keyring.` This needs `libdbus-1-3`, which the package depends on.
- **Kernel keyring** (no Secret Service, but a login-session keyring): the secret is kept until
  you log out, then asked once.
- **In memory** (neither): the secret is kept until vr-ide closes, then asked once.
- With no store at all, Save with a secret is refused; the Default sign-in method (agent, keys)
  still works.

When the secret is gone (reboot, a new run), a user-started connect asks once and then connects.
When the keyring is locked, vr-ide waits up to 30 seconds for you to unlock it; then a
user-started connect asks once, and an automatic one stops with `keyring locked · Retry`.

## After a restart

The connection rows come back from the saved list, all `○`, and the folders you had expanded are
remembered. Nothing connects and no secret is read until you click a row; no SSH tab is replayed.
With saved connections and no open folder, the explorer is shown with the cursor on the SSH
header.

## The helper

vr-ide talks to the server through one small static program, `vr-server` (the helper), started
over your ssh connection. It is the only thing installed on the server:

- `~/.vr-ide-server/<version id>/vr-server` and a small
  `install-id` file there. The folder is `remote.install_dir`.
- Nothing else: no service, no cron entry, no shell profile edit, no listening socket, nothing in
  `/tmp`, no sudo.
- It runs only while you are connected: it ends when the connection ends.
- To remove it, use **Remove…** on a connected connection or delete the folder (`rm -r ~/.vr-ide-server`). The
  next connect installs it again.

The connect copies the helper only when the same version is not installed there or its checksum
does not match; the sha256 of the file on the server must equal the hash compiled into vr-ide.
The server must not allow others to replace it: the folder (and every parent up to `$HOME`) must
be yours, not a link and not writable by group or others, or nothing is run.

### Where vr-ide gets the helper

In this order, using the first file whose size and sha256 match the values built into the app:

1. `<prefix>/share/vr-ide/server/<triple>/vr-server` next to the installed app
   (the package and `scripts/install.sh` put it there), or `server/<triple>/` beside the
   executable;
2. in a debug build, `dist/server/<triple>/vr-server` of the source tree;
3. the download cache `$XDG_CACHE_HOME/vr-ide/server/…` (default `~/.cache`);
4. a download (release builds only, and only when `remote.helper_download` is on).

A helper file beside the app that does not match refuses before anything is uploaded. Users never
need zig.

### Building it

`scripts/build-server.sh` builds static musl helpers for x86_64 and aarch64 into
`dist/server/<triple>/vr-server` and writes `dist/server/manifest.toml` (sha256 and size); the
app built afterwards carries those hashes. It needs `zig` and `cargo-zigbuild`. `--check` verifies
`dist/` against the manifests without building, `--check-binary <file>` refuses a file that is not
a static, stripped ELF. `scripts/install.sh` does not build by default: it installs the prebuilt
release helpers of its version (read out of the release `.deb`, checked against the release's
`SHA256SUMS`, else the release files `vr-server-<triple>`), each kept only when its size and
sha256 equal the pins in
`crates/vr-remote/server-release.toml`, and builds only with `--build-helpers`, or, with zig and
`cargo-zigbuild` on `PATH` (maintainers), when the version has no published helpers or when
`git diff v<version>` over vr-server and the workspace crates it uses (derived from the
`Cargo.toml` files, their `tests/`, `benches/` and `examples/` excluded), `Cargo.lock`,
`Cargo.toml` and `rust-toolchain.toml` shows changes (or cannot be run).
Without zig in that case it warns that the release helper may be older than the app.

### Downloading it

An app that carries release hashes and has no local helper file (for example one installed with
`cargo install`) downloads the helper of its own version once, on first connect, from
`https://github.com/mvanvu/vr-ide/releases/download/v<version>/vr-server-<triple>` using
`curl` (HTTPS only, at most 5 redirects, TLS 1.2 or newer, a size cap and a time limit). The
connection row shows "Downloading the helper (n %)". The file is kept in the download cache only if
its size and sha256 equal the compiled values; anything else is deleted and never uploaded. This
download is the only network access of vr-ide itself. Without curl, or with downloads off or
failing, the message names the ways to get the helper: install curl, enable
`remote.helper_download`, or run `scripts/build-server.sh`.

## Releasing the helper (maintainers)

The helpers are released with the app, by the release workflow
(`.github/workflows/release.yml`); the steps, approvals and re-runs are in
[packaging/get/RELEASING.md](../packaging/get/RELEASING.md). In short:

1. Bump the workspace version, merge to `master`, tag that commit `v<version>` and push the tag.
   Do not edit `crates/vr-remote/server-release.toml` by hand.
2. The `build` job runs `scripts/build-server.sh --release`: both helpers, packaged in the .deb,
   and this version's `server-release.toml` (version, sha256 and size per triple) in the runner's
   checkout, so the packaged app carries exactly these hashes.
3. The `publish` job uploads the helpers as release assets `vr-server-x86_64-unknown-linux-musl`
   and `vr-server-aarch64-unknown-linux-musl` (no checksum file: the app keeps a downloaded
   helper only when its size and sha256 equal the compiled values).
4. The `record-manifest` job checks the manifest against the published assets and commits only
   `crates/vr-remote/server-release.toml` to `master` (D229). From then on a from-source build of
   that version carries the release hashes and downloads the helper of its own version from the
   release when none is installed beside it.

The version in the manifest must equal the workspace version; `scripts/build-server.sh --check`
reports a mismatch. A local `scripts/build-server.sh` build whose helpers equal the recorded
release compiles as the release manifest (`server-release.toml`) instead of the dev one.
