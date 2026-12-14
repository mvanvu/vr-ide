# Install

## Requirements

- Linux. X11 or Wayland for the window; any terminal for `--tui`.
- To build from source: git and Rust (stable). Install Rust with [rustup](https://rustup.rs):

  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

  If `cargo` is "not found", add it to your `PATH` (put the line in `~/.bashrc` or `~/.zshrc`):

  ```sh
  export PATH="$HOME/.cargo/bin:$PATH"
  ```

- A terminal that supports the kitty keyboard protocol is not needed. In a plain terminal four keys
  cannot be sent; the palette (`F1`) runs their commands. See [Terminal notes](troubleshooting.md#terminal-notes).

## From the latest release (Ubuntu 24.04+, amd64)

Run as your own user, without `sudo`:

```sh
wget -qO- https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh | sh
```

The script checks the release signature and checksum, then runs `sudo apt install` (it asks for your
password). It refuses to run as root. Until the first release is out, install from source.

To read the script first, download it and run it:

```sh
wget -qO vr-ide-install.sh https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh
sh vr-ide-install.sh
```

The package installs `vr-ide`, `vr-ide-update`, the SSH helpers, an app-menu entry and the release
key (fingerprint `2C30E91F97E5A566BEFF373736C30B9165329B85`, also in `packaging/apt/vr-ide.asc`).
It starts no service. Start vr-ide from the app menu or with `vr-ide`.

If you installed from source before, run `cargo uninstall vr-ide` so the old binary does not come
first on your `PATH`. If you ran `vr-ide --install-desktop` before, run `vr-ide --uninstall-desktop` once.

### Update

New releases come with the system updates:

```sh
sudo apt update && sudo apt upgrade
```

Or without apt:

```sh
vr-ide-update
```

Restart open vr-ide windows afterwards. To stop apt from updating vr-ide, add `Enabled: no` to
`/etc/apt/sources.list.d/vr-ide.sources`.

### Remove

```sh
sudo apt remove vr-ide
```

Your settings (`~/.config/vr-ide`) and recovery files (`~/.local/state/vr-ide`) stay. Delete them
yourself if you want.

## From source

Needs Rust, git, `curl` or `wget`, `dpkg-deb` or `ar`, and `tar` with `xz`.

```sh
git clone https://github.com/mvanvu/vr-ide.git
cd vr-ide
scripts/install.sh
```

The script never uses `sudo`. It installs `vr-ide` to `~/.cargo/bin` and the SSH helpers to
`~/.cargo/share/vr-ide/server/`. It stops with a reason if a download does not match its checksum.

Options:

- `--root <dir>`: install to `<dir>/bin/vr-ide`; add that folder to your `PATH`.
- `--without-helpers`: install the app alone. SSH connections then need the helper downloaded on
  first connect (`remote.helper_download`).
- `--build-helpers`: build the helpers yourself (needs zig, `cargo-zigbuild` and the musl targets;
  for maintainers).
- `--no-desktop`: leave the app-menu entry as it is.

`cargo install --path crates/vr-ide` installs the app alone.

Build without installing:

```sh
cargo build --release
./target/release/vr-ide
```

### Desktop launcher

`vr-ide --install-desktop` adds an app-menu entry and icon under `~/.local/share`.
`vr-ide --uninstall-desktop` removes them. Run `--install-desktop` again after moving the binary.

### Update

```sh
cd vr-ide
git pull
scripts/install.sh
```

### Uninstall

```sh
cargo uninstall vr-ide        # add --root <dir> if you used --root
rm -rf ~/.cargo/share/vr-ide  # the helpers
```

Your settings and recovery files stay.

## Which vr-ide runs

If the package and a source install are both on your machine, the one installed last runs. Turn
this off with `prefer_newest_install = false` in `settings.toml`. After a new install, a running
vr-ide shows "A newer vr-ide was installed"; IDE: Reload restarts into it with your session kept.
