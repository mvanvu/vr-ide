# Install

## Requirements

- Linux (X11 or Wayland for the window; any terminal for `--tui`).
- To build from source: git and Rust (stable). Install Rust with [rustup](https://rustup.rs):

  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

  If `cargo` is "not found", add it to your `PATH` (in `~/.bashrc` or `~/.zshrc`):

  ```sh
  export PATH="$HOME/.cargo/bin:$PATH"
  ```

- In a plain terminal four keys cannot be sent; the palette (`F1`) runs their commands. See [Terminal notes](troubleshooting.md#terminal-notes).

## From the latest release (Ubuntu 24.04+, amd64)

Run as your own user, without `sudo`:

```sh
wget -qO- https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh | sh
```

The script checks the signature and checksum, then runs `sudo apt install` (it asks for your password). It refuses to run as root. Until the first release is out, install from source.

To read the script first:

```sh
wget -qO vr-ide-install.sh https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh
sh vr-ide-install.sh
```

The package installs `vr-ide`, `vr-ide-update`, the SSH helpers, an app-menu entry and the release key (fingerprint `2C30E91F97E5A566BEFF373736C30B9165329B85`). It starts no service.

If you installed from source before, run `cargo uninstall vr-ide`. If you ran `vr-ide --install-desktop`, run `vr-ide --uninstall-desktop` once.

### Update

```sh
sudo apt update && sudo apt upgrade
```

Or without apt:

```sh
vr-ide-update
```

Restart open vr-ide windows afterwards. To stop apt updating vr-ide, add `Enabled: no` to `/etc/apt/sources.list.d/vr-ide.sources`.

### Remove

```sh
sudo apt remove vr-ide
```

Your settings (`~/.config/vr-ide`) and recovery files (`~/.local/state/vr-ide`) stay.

## From source

Needs Rust, git, `curl` or `wget`, `dpkg-deb` or `ar`, and `tar` with `xz`.

```sh
git clone https://github.com/mvanvu/vr-ide.git
cd vr-ide
scripts/install.sh
```

The script never uses `sudo`. It installs `vr-ide` to `~/.cargo/bin` and the SSH helpers to `~/.cargo/share/vr-ide/server/`.

Options:

- `--root <dir>`: install to `<dir>/bin/vr-ide`; add that folder to your `PATH`.
- `--without-helpers`: app only. SSH then downloads the helper on first connect (`remote.helper_download`).
- `--build-helpers`: build the helpers yourself (needs zig, `cargo-zigbuild`, musl targets).
- `--no-desktop`: leave the app-menu entry as it is.

Build without installing:

```sh
cargo build --release
./target/release/vr-ide
```

### Desktop launcher

`vr-ide --install-desktop` adds an app-menu entry and icon. `vr-ide --uninstall-desktop` removes them. Run `--install-desktop` again after moving the binary.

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

If the package and a source install are both present, the one installed last runs. Turn this off with `prefer_newest_install = false` in `settings.toml`. After a new install, a running vr-ide shows "A newer vr-ide was installed"; IDE: Reload restarts into it.
