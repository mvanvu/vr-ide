# SSH connections

The explorer has an **SSH** section with your saved connections. Click one to connect. The server
folder appears in the explorer and a terminal on the server opens full screen. Files, search and
git views work on the server like on a local folder. vr-ide uses your system `ssh`, so your
`~/.ssh/config`, keys and agent apply. Short version: [usage](usage.md#ssh-connections-in-the-explorer).

- [Requirements](#requirements)
- [Add or edit a connection](#add-or-edit-a-connection)
- [Connect](#connect)
- [Host key](#host-key)
- [Problems](#problems)
- [Terminals](#terminals)
- [Disconnect and remove](#disconnect-and-remove)
- [Secret store](#secret-store)
- [The helper](#the-helper)

## Requirements

- Your machine: OpenSSH `ssh` 8.4 or newer. `curl` too, if the app has no local helper file.
- The server: Linux (x86_64 or aarch64), `sh`, a checksum tool, and a writable home folder that
  allows running programs. No root needed.
- Optional on the server: `git`.

## Add or edit a connection

Click `+` on the SSH header. Fill in name, host, port, user, sign-in method (Default, password
or key file) and start folder. Default uses your own keys and agent. A jump host comes from
`ProxyJump` in `~/.ssh/config`. Example: host `host.example`, key `~/.ssh/id_example`, folder
`/home/user/project-a`.

| Action | Result |
|---|---|
| **Save** | Stores the entry. |
| **Test connection** | Tries it and shows one result line. Saves nothing. |
| **Edit** | In the row's menu. A saved secret shows as `•••••••• saved`. Type to replace it. |

Keys: `tab` / `shift+tab` move, `enter` saves, `esc` cancels.

## Connect

Click the row. It shows `◌ connecting…`, then `●`. A failed attempt opens no tab and shows the
problem under the row. vr-ide never retries a failed sign-in by itself. You can open up to 16
connections per window.

## Host key

On first connect an **Unknown Host Key** dialog shows the fingerprint. It starts on **Cancel**.
Press `left` to **Accept**, then `enter`. Accepting writes the key to your `known_hosts`.

If the key of a known server **changed**, vr-ide refuses. **Details** shows an
`ssh-keygen -R host.example` command. Fix `known_hosts`, then connect again.
If ssh keeps the key in another file, no command is shown.

## Problems

A problem shows as a line under the row, such as `password rejected · Edit · Retry` or
`offline · Retry`. Click the line to run its main action. **Details** shows the full text.

- A dropped connection asks once: **Reconnect** or **Not now**. Reconnect tries 3 times. Not now
  keeps your tabs and unsaved text; the row shows `offline · Retry`. Click **Retry** to reconnect.
  If you edited the connection meanwhile, Reconnect still goes to the old server. **Retry** uses
  the edit. If the old server can no longer be signed in to, Reconnect stops and the row shows
  `connection edited · Connect`: **Connect** uses the edit.
- `no saved password · Connect`: Reconnect needs a password vr-ide has not saved. **Connect** asks
  for it.
- Open tabs show a lost banner. Press `enter` in a tab to restart its shell.
- Prompts vr-ide cannot answer (one-time codes, jump-host passwords) are refused. Use a key or
  agent for the jump host.

## Terminals

Open one with **New Terminal** in the connection's menu or `ctrl+n` in an SSH tab (16 tabs max).

| Key | Action |
|---|---|
| `ctrl+n` | New SSH tab on the same connection |
| `ctrl+w` | Close this tab only |
| ``ctrl+` `` | Show or hide the local panel |
| `f1` | Command window |
| `f11` | Toggle full screen |

All other keys go to the server. More: [keymap](keymap.md#terminal).

## Disconnect and remove

- **Disconnect** is in the row's menu. It closes the tabs and the connection. A dialog asks
  first if files are unsaved or a program is running.
- **Remove…** deletes the entry, its stored secret and (when connected) the helper folder on the
  server. vr-ide never touches `~/.ssh`.
- After a restart all rows are `○`. Nothing connects until you click.

## Secret store

A password or passphrase you save is never written to a file and never shown.

| Store | Kept |
|---|---|
| System keyring (GNOME Keyring, KWallet) | Until you remove it |
| Kernel keyring | Until you log out |
| Memory | Until vr-ide closes |

When the secret is gone, vr-ide asks once. With no store, only the Default method works.

## The helper

vr-ide runs one small program, `vr-server`, on the server over your ssh connection.

- It lives in `~/.vr-ide-server/` and nothing else is installed: no service, no cron, no profile
  edit, no open port, no sudo.
- It runs only while you are connected.
- To remove it, use **Remove…** or run `rm -r ~/.vr-ide-server`. The next connect reinstalls it.
- The server copy must match the checksum built into vr-ide. The folder must be yours and not
  writable by others, or nothing runs.

vr-ide finds the helper next to the app (the package and `scripts/install.sh` put it there), then
in the download cache. A release build may download it once from the project's GitHub release
with `curl` when `remote.helper_download` is on. A file with the wrong size or checksum is
never used. This is the only network access of vr-ide itself.

To build helpers from source: `scripts/build-server.sh` (needs `zig` and `cargo-zigbuild`).
Maintainers: release steps are in [RELEASING.md](../packaging/get/RELEASING.md).
