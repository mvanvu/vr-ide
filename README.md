# vr-ide

A lightweight, non-modal IDE written in Rust: no modes, one key per command, and a
small memory footprint. It edits files in a tabbed editor next to a file explorer, with find,
replace, project search and a command palette. It opens its own window when a display is
available and runs in the terminal otherwise (see [Window and terminal](#window-and-terminal)).

Contents: [Requirements](#requirements) · [Install](#install) · [Quick start](#quick-start) ·
[Using vr-ide](#using-vr-ide) · [Disk Cleanup](#disk-cleanup) · [Dev team](#dev-team) ·
[Window and terminal](#window-and-terminal) ·
[Configuration](#configuration) ·
[Troubleshooting](#troubleshooting) · [Recovery](#recovery) · [Safety model](#safety-model) ·
[Terminal notes](#terminal-notes) · [Scope and roadmap](#scope-and-roadmap) ·
[Benchmark](#benchmark) · [License](#license)

## Features

- **Platform:** Rust, non-modal, one key per command, small memory; Linux; a native window
  (X11/Wayland) or the terminal (`--tui`, SSH, console); IME input (IBus, Fcitx) for Vietnamese;
  window font settings; `--install-desktop` ([Install](#install), [Window and terminal](#window-and-terminal),
  [Window font](#window-font)).
- **Install:** a Debian package for Ubuntu 24.04+ (amd64) from the GitHub releases, one command
  to install, then updated by `sudo apt upgrade` (or `vr-ide-update`), signed with the release key;
  or from source with `scripts/install.sh` ([Install](#install)).
- **Editing:** tabs, open by path, fuzzy Go to File, new file, Save / Save As, reload; read mode by
  default (`ctrl+i` to edit, `esc` back); undo/redo, selection, long lines, large files; one find
  and replace box for File or Project; command palette and slash commands; tree-sitter syntax
  highlighting; your own keymap and settings ([Using vr-ide](#using-vr-ide),
  [Syntax highlighting](#syntax-highlighting), [Configuration](#configuration)).
- **Files and safety:** explorer with create, rename, copy, move and delete to the system trash;
  several folders in a workspace, recent workspaces, session restore; external changes (reload by
  itself, or ask when the tab has edits); one quit question; atomic saves with a check against the
  disk version; recovery of unsaved text ([Explorer](#explorer), [External changes](#external-changes),
  [Quit guard](#quit-guard), [Recovery](#recovery), [Safety model](#safety-model)).
- **Terminal panel** (``ctrl+` ``): several tabs, every key reaches the shell; `ctrl+click` opens a
  URL, an OSC 8 link or `path:line` ([Terminal](#terminal), [Links](#links-in-terminal-and-ai-tabs)).
- **AI panel** (`f12`): claude, codex, gemini, aider, cursor-agent; several sessions with a folder
  each, with a root picker when the window holds several folders (`ctrl+f12`); several accounts,
  their usage kept current from every vr-ide session and window (with an `as of` time when a
  reading is old), `Remove account…` that skips accounts in use, switching
  account at a limit, auto-clear of context, agent notifications; `ctrl+click` on links; the
  plugin's hang-up and back shortcuts ([AI panel](#ai-panel), [Dev team](#dev-team)).
- **SSH places:** one window with LOCAL and several servers, each with its own link; files,
  explorer, search, terminal and AI follow the active place; copy between places is refused; local-only
  features are locked in an SSH place; recent servers; Forget SSH Target ([SSH sessions](#ssh-sessions),
  [Remote workspace over SSH](#remote-workspace-over-ssh)).
- **Git:** gutter marks, branch with `↑n ↓n`, inline blame and a blame column, also in SSH places
  ([Git](#git)).
- **Welcome screen:** the Vietnamese solar/lunar almanac card with a bordered month grid, CPU, RAM
  and disk meters, recent files and workspaces, AI accounts; adding a workspace never asks and
  never closes running sessions ([Quick start](#quick-start),
  [Starting without a folder](#starting-without-a-folder)).
- **Disk Cleanup:** sizes before, **Clean all** with one confirm and its total, freed size after
  ([Disk Cleanup](#disk-cleanup)).
- **Dev team** (the ai-dev-team plugin): `/team`, also in a plain claude tab; the board and agent
  views; the team monitor with an ON/OFF notice and one pull request per team run
  ([Dev team](#dev-team)).
- **Safety:** the AI accounts folder is kept out of open, Go to File, search, the explorer and
  links ([Safety model](#safety-model)).
- **Not yet:** LSP ([Scope and roadmap](#scope-and-roadmap)).

## Requirements

- **Linux.** It is the supported platform. The code compiles elsewhere (macOS), but that is not a
  target of v1.
- **Rust, stable channel** (the project uses edition 2024, so a recent stable release). Install it
  with [rustup](https://rustup.rs):

  ```
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

  rustup puts `cargo` in `~/.cargo/bin`. The installer normally adds that folder to your `PATH`
  through your shell profile; open a new terminal afterwards. If you passed `--no-modify-path`
  (`sh -s -- --no-modify-path`) or `cargo` is "not found", add it yourself:

  ```
  export PATH="$HOME/.cargo/bin:$PATH"     # put this line in ~/.bashrc, ~/.zshrc, ...
  ```

  Check with `cargo --version`.
- **git** to fetch the source.
- **The native window** needs a display: X11 or Wayland on Linux. It does not need GNOME Terminal
  or GTK. The window is the cargo feature `window`, on by default. `--no-default-features` gives a
  terminal-only build.
- **A terminal** is needed only for `--tui`, a session without a display (SSH, a console) or a
  build without the window. Keyboard-enhancement support (the kitty keyboard protocol: kitty,
  WezTerm, foot, Ghostty, recent Alacritty and others) is not required: every default command works
  without it (four keys do not, but the palette runs their commands). See [Terminal notes](#terminal-notes).

## Install

### From the latest release (Ubuntu 24.04+, amd64)

Run as your own user, without `sudo`:

```sh
wget -qO- https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh | sh
```

The package comes with each published GitHub release of vr-ide; until the first release is out
this command finds nothing to download, and you install [from source](#from-source) instead.

The script is piped into `sh`. To read it first, download it with
`wget -qO vr-ide-install.sh https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh`
and run `sh vr-ide-install.sh`.

The script downloads the latest release's `SHA256SUMS`, its signature `SHA256SUMS.asc` and the
`.deb` into a private temp folder, checks the signature against the release key built into the
script (fingerprint `2C30E91F97E5A566BEFF373736C30B9165329B85`, also in this repository at
`packaging/apt/vr-ide.asc`; vr-ide and project-a share this key) and the `.deb`'s SHA-256, and
stops before `sudo` if any check fails. Then it runs `sudo apt install -y` on the `.deb` (sudo
asks for your password) and removes the temp folder. It refuses to run as root.

The first run does not check the script itself: `vr-ide-install.sh` is trusted on HTTPS alone,
and the signature only protects the steps after it (the `.deb`, and later `vr-ide-update`). To
check it by hand first, download `vr-ide-install.sh`, `SHA256SUMS` and `SHA256SUMS.asc` from the
release page and `packaging/apt/vr-ide.asc` from this repository, then run
`gpg --import vr-ide.asc`, `gpg --verify SHA256SUMS.asc SHA256SUMS` (check that it reports the key
`2C30E91F97E5A566BEFF373736C30B9165329B85`) and `sha256sum -c --ignore-missing SHA256SUMS`.

The package installs `/usr/bin/vr-ide`, `/usr/bin/vr-ide-update`, the remote helpers under
`/usr/share/vr-ide/server/` (uploaded to a server when you open an
[SSH workspace](#remote-workspace-over-ssh)), an app-menu entry and icon, this README under
`/usr/share/doc/vr-ide/`, the release key as `/usr/share/keyrings/vr-ide.gpg` and the apt source
`/etc/apt/sources.list.d/vr-ide.sources` (see Update). It starts no service. Everything vr-ide
itself needs is in the package (the helpers for x86_64 and aarch64 servers, the syntax grammars
compiled into the binary); apt adds only the window libraries a desktop already has and, as
recommended packages, `git`, `openssh-client`, `fonts-dejavu-core` and `xdg-utils`
(`packaging/get/RELEASING.md` lists them). Start vr-ide from the
app menu or with `vr-ide`. If you ran `vr-ide --install-desktop` before, run
`vr-ide --uninstall-desktop` once so the menu starts the packaged vr-ide; if you installed it from
source before, run `cargo uninstall vr-ide` so the `vr-ide` in `~/.cargo/bin` does not come first
on your `PATH`.

**Update:** new releases come with the system updates:

```sh
sudo apt update && sudo apt upgrade
```

The package's apt source points at the apt repository published with each GitHub release (the
latest one only), and apt checks it with the release key above, used for this source only. Run
`sudo apt update` right before `sudo apt upgrade`, as above: once a newer release is out, package
lists read before it can make the download fail (`404 Not Found` or a hash mismatch), and another
`sudo apt update` fixes that. The upgrade does not touch a vr-ide that is running: restart open
vr-ide windows afterwards, since until then they cannot connect to an SSH workspace (the helper
beside them changed).

To stop apt from updating vr-ide, add the line `Enabled: no` to
`/etc/apt/sources.list.d/vr-ide.sources`; the package keeps a file you edited.

Alternatively, update without apt by running the install script the package installs:

```sh
vr-ide-update
```

It checks the latest release the same way as the install command, prints `already up to date`
when you have it, and otherwise installs the new version.

**Remove:**

```sh
sudo apt remove vr-ide
```

This also removes the apt source and the release key, so `apt update` stops checking for vr-ide.
Your settings and keymap (`~/.config/vr-ide`) and the recovery files (`~/.local/state/vr-ide`)
stay; delete them yourself if you want them gone.

### From source

Needs Rust and git ([Requirements](#requirements)), `curl` or `wget`, `dpkg-deb` or `ar`
(binutils), and `tar` with `xz` (all present on Ubuntu with Rust installed). You do not need zig,
`cargo-zigbuild` or any musl target. `scripts/install.sh` installs the app together with the
remote helpers for SSH workspaces (`vr-server` for x86_64 and aarch64 servers): the prebuilt
helpers of this version's GitHub release, fetched over HTTPS before the build and kept only when
their size and SHA-256 equal the values pinned in `crates/vr-remote/server-release.toml`. It
downloads the release's `.deb` (checked against the release's `SHA256SUMS`) and reads the helpers
out of it with `dpkg-deb` (or `ar` and `tar`), without installing the package; a helper the `.deb`
does not carry is downloaded as the release file `vr-server-<triple>`, and one the release carries
nowhere is skipped with a warning. A failed download or a mismatch stops the script before
anything is installed, with the reason.
Each release records its helpers' pins on `master`, so a checkout of `master` taken after a
release and before the next version bump has them; the release tag itself and an unreleased
version do not, and the script then stops and names the choices (see
[Remote workspace over SSH](#remote-workspace-over-ssh)):

```
git clone https://github.com/mvanvu/vr-ide.git
cd vr-ide
scripts/install.sh
```

It never uses `sudo`. The binary is installed to `~/.cargo/bin/vr-ide` (or `$CARGO_HOME/bin`), so
it is on your `PATH` when `cargo` is, and the helpers to `~/.cargo/share/vr-ide/server/`. To install
somewhere else, add `--root <dir>`: the binary lands in `<dir>/bin/vr-ide` and you add that `bin`
folder to your `PATH`. `cargo install --path crates/vr-ide` installs the app alone.

Options:

- `--build-helpers` builds the helpers here with `scripts/build-server.sh` instead of using the
  prebuilt ones. It needs [zig](https://ziglang.org/download/), `cargo-zigbuild`
  (`cargo install --locked cargo-zigbuild`) and the two musl targets, so it is meant for
  maintainers. With zig and `cargo-zigbuild` on your `PATH` the script also builds them by itself
  when this version has no published helpers, or when the helper's sources differ from the release
  tag `v<version>` or that cannot be told (no git checkout, no tag, a `Cargo.toml` it cannot
  read). The sources are vr-server and the workspace crates it uses (found from the `Cargo.toml`
  files, without their `tests/`, `benches/` and `examples/`), `Cargo.lock`, `Cargo.toml` and
  `rust-toolchain.toml`, working tree included. Without zig in that last case it installs the release
  helpers with a warning that they may be older than the app. When the version has no published
  helpers, a `dist/` that already passes `scripts/build-server.sh --check` is used as is.
- `--without-helpers` installs the app alone. On the first SSH connect the app then tries to
  download the release file `vr-server-<triple>` of its version (setting
  `remote.helper_download`); a release without those files (v0.1.0 has the helpers only in its
  `.deb`) and an unreleased version leave SSH workspaces unable to connect.

Build without installing:

```
cargo build --release
./target/release/vr-ide
```

Desktop launcher (GNOME and other freedesktop desktops): `vr-ide --install-desktop` adds an app-menu entry
and icon under `~/.local/share` (honours `$XDG_DATA_HOME`). With the window build the entry starts
vr-ide directly (`Terminal=false`, `vr-ide --session`) and it opens its own window; a terminal-only
build still writes an entry that opens a terminal (GNOME Terminal when installed, else the
launcher's own terminal). `vr-ide --uninstall-desktop` removes exactly those two files. Run
`--install-desktop` again after moving the binary.

An entry that an older vr-ide wrote (GNOME Terminal, or the launcher's own terminal) is updated to
the direct form the first time the window build starts as that same binary, with a notice. An entry
you edited by hand, or one that starts another binary, is left alone.

Update: pull the new source and install again; the old binary and helpers are replaced.

```
cd vr-ide
git pull
scripts/install.sh
```

After the build the script checks the app menu. When the `vr-ide.desktop` entry the menu uses
starts another vr-ide (typically `/usr/bin/vr-ide` of the `.deb`, from
`/usr/share/applications`), it runs the new binary's `--install-desktop`, so your own entry in
`~/.local/share/applications` starts the new build; that entry wins over the system one. It prints
what it did, and names every vr-ide you have running from another binary: quit it and start it
again from the menu. `--no-desktop` leaves the menu entry as it is.

Uninstall:

```
cargo uninstall vr-ide        # add --root <dir> if you installed with --root
rm -rf ~/.cargo/share/vr-ide  # the helpers (<dir>/share/vr-ide with --root)
```

This removes only the program. Your settings and keymap (`~/.config/vr-ide`) and the recovery files
(`~/.local/state/vr-ide`) stay; delete them yourself if you want them gone.

### Which vr-ide runs

With the package and a source install on one machine, the one installed last runs. At start,
vr-ide compares its own file with `/usr/bin/vr-ide` and `~/.cargo/bin/vr-ide` (`$CARGO_HOME/bin`
when set) and, when another of them was installed later (by the file's change time, which dpkg and
`cargo install` both set at install), starts that one instead with the same arguments. IDE: Reload
restarts into the newest install, and a running vr-ide shows once "A newer vr-ide was installed"
when one appears, so a reload applies it with your session kept. Only a file owned by root or by
you that no one else can write counts, and every folder above it must be the same (a sticky folder
such as `/tmp` is fine; group write is fine for your own private group, as umask 0002 gives); it
never moves to an install older than the running one; a build run from a `target` folder or an
install under another `--root` is never switched. `prefer_newest_install = false` in
`settings.toml` turns this off.

## Quick start

```
vr-ide              # open the current directory as the project root
vr-ide <dir>        # open <dir> as the project root
vr-ide <file>       # open <file>; the project root is its enclosing git root
vr-ide --session    # reopen the last session; the first time (or with none saved) no folder is open
```

- vr-ide can run with no folder open ([Starting without a folder](#starting-without-a-folder)).
- The explorer starts hidden: `ctrl+e` shows it with the keys in the tree (arrows move, `enter`
  opens) and hides it again.
- The explorer colours names by kind from the theme: folders in one colour, files by group (source
  code by language family, config/data, docs, images/media, archives/binaries, lock/generated;
  other dotfiles dimmed and italic).
- A file opens in **read mode** (status bar `READ`): you can move, select, copy, find and save, but
  typing does nothing. Press `space` then `i` to edit (`EDIT`) and `esc` to go back to reading;
  `space` `space` opens the command palette and `tab` moves the focus to the next part. A new file
  from `ctrl+n` opens ready to type.
- With no file open, the welcome dashboard shows the project, the keys to start with, an
  `+ AI session` button (the AI picker, like `ctrl+f12`) and, on Linux, a live resource monitor
  (CPU with history and per core, RAM, swap, load, uptime, vr-ide's own CPU and memory, and disk
  usage). It is sampled once a second only while it is on screen. Disk usage is the file system of
  the active workspace folder (your home folder when no folder is open): a `DSK` row with a bar,
  `used/total` and the used percentage, and `NN GiB free` (TiB from 1 TiB). The bar and the
  percentage turn to the warning colour below 15 % free space and to the error colour below
  5 % free (free space as a normal user can write it; the percentage is used / (used + free),
  as `df` shows it). A file system that cannot be read shows `—`; off Linux the dashboard
  has no monitor and says `monitor: Linux only` and `disk: n/a`. In a small terminal the disk
  figures shrink to one row (`DSK`, bar, free space, percentage).
- Under the disk meter a **Disk Cleanup** button opens [Disk Cleanup](#disk-cleanup) (this machine
  only; the compact layout draws it when it has a spare row). The screen also lists the recent
  files and workspaces, the AI accounts with their usage, and a calendar card: the solar date, the
  Vietnamese lunar date with its can chi, Hoàng Đạo and the good hours, a month grid and almanac
  notes, in Vietnamese in every UI language. Whenever the bordered grid fits (from a
  110x33 window for a four-week month, 110x36 for five weeks and 110x39 for six), each day is a
  thin-bordered cell with the solar day above the lunar day, Sundays with a pink border and today
  filled, and almanac notes that no longer fit leave from the bottom; smaller windows keep the
  plain grid. `‹` and `›` on the card's title row (or the "Calendar:" palette commands) show
  another month, a click on the month opens a month/year picker and a click on a day shows its
  almanac ([details](docs/commands.md#calendar)). A narrow
  window shows a week strip instead of the grid, and what does not fit is left out from the
  bottom.
- The **project root** is the folder the explorer shows and the one project search, "Go to File" and
  relative paths in prompts refer to (with several folders, see
  [Workspace](#workspace-several-folders)).
- With no argument it is the current directory; with a directory it is that directory (the path
  is resolved, so `a/../a/b` works).
- With a file it is the nearest parent folder that contains `.git`, walking up from the file's
  folder; if there is none, the file's own folder.
- vr-ide has the options `--tui` (with any of the forms above, see
  [Window and terminal](#window-and-terminal)) and `--session` (alone, or with `--tui`);
  anything else, `vr-ide --help` or `--version` included, is read as a path and fails. A missing
  path prints a message and exits with status 2.
- `vr-ide --session` (what the desktop launcher runs) reopens the last session: the workspace
  folders, the open file tabs (cursor, scroll, read/edit mode), the active tab, the explorer's
  expanded folders and the terminal panel (shown, position, size); each terminal starts as a fresh
  shell in its folder and nothing is re-run. Files are read as they are on disk now; a file that is
  gone is skipped with one notice. With no saved session, or one saved with no folder open, no
  folder is open (see [Starting without a folder](#starting-without-a-folder)). The session is
  saved on quit and about a second after each change to `~/.local/state/vr-ide/session.toml`
  (mode 0600; unsaved text is never stored). Only one `--session` window saves it; a second one says
  so. An unreadable file gives one notice (`Session file unreadable …; started without a
  folder`), starts without a folder and is kept as `session.toml.bad`. Plain `vr-ide` and `vr-ide <folder|file|.vr-workspace>` never read or write
  the session.
- In the terminal it needs an interactive terminal; it cannot run with its input or output
  redirected. The window does not need one.

Press `F1` to open the command palette, which lists every command with its
key. A row whose description is cut shows it in full (up to 3 lines) under the list.
Press `ctrl+q` to quit. If any file has unsaved changes, vr-ide asks first (see
[Quit guard](#quit-guard)). Closing the window is the same as `ctrl+q`.

### Starting without a folder

`vr-ide --session` (the desktop launcher) starts with no folder open when there is no saved
session, when the saved session had none, or when `session.toml` cannot be read. Plain `vr-ide`,
`vr-ide <dir>`, `vr-ide <file>` and `vr-ide <workspace file>` always open what you name (or the
current directory). With no folder:

- The welcome screen says `No folder open` and shows two buttons, each with its key beside it:
  `+ Add workspace` (`shift+f1`) and `+ AI session` (`ctrl+f12`). A click, or the key, runs it.
  The explorer says `No folder open` / `shift+f1: add one`, the status bar says `No folder open`
  and the window title is `vr-ide`.
- **Add workspace** opens the in-IDE folder picker (below), titled `Add Workspace`. The folder you
  pick is added as one more workspace folder, exactly as `/ws add <folder>` does (the palette lists
  it as `Workspace: Add Workspace…`; `shift+f1` works with folders open too). It never asks
  anything and never closes or moves what is open: tabs, terminals and running AI sessions keep
  their folders. A folder that cannot be added gives the error `Add workspace: …` and changes
  nothing. The first folder goes to the front of `/ws recent` like any opened workspace, and
  `/ws open`, `/ws add` and a recent workspace on the welcome screen work as well.
- **AI session** opens the AI picker: tool, then its folder step with only `+ Add folder…`
  (see [AI panel](#ai-panel)). With folders open the welcome screen keeps the `+ AI session`
  button, at the head of its START list, and drops `+ Add workspace`.
- A terminal starts in your home folder, and `/run` types into a terminal there. Project search
  and replace, New File and New Folder have no folder to act on and say
  `<command>: add a workspace folder first (/ws open or /ws add)`.
- A `--session` window saves "no folder" as it is: the next start is empty again, until you
  add a folder.

#### Folder picker

The picker is a popup over the window that lists folders only, so you can choose one without
typing a path. It starts in the parent of the active workspace folder (its siblings are the likely
picks), else in your home folder. Everything else is blocked while it is open: keys, paste and
clicks outside it do nothing.

| Task | Key or mouse |
|---|---|
| Move over `..` and the folders | `up` / `down` / `pageup` / `pagedown`, or the wheel |
| Go into the highlighted folder (or to the typed path) | `enter`, or a double click on it |
| Go up one level | `backspace` with the input empty, or `enter` on the `..` row |
| Filter the list | type: the folders whose name contains the text (ignoring case) stay; a typed `.` also shows hidden folders |
| Type a path | text with a `/` in it, or `~`: `enter` goes there; a relative path is read from the folder shown |
| Open the folder shown (or the typed path) | `ctrl+o`, or the `[Open this folder]` button |
| Show / hide hidden folders | `ctrl+t`, or the `[ ] hidden` toggle (hidden ones start hidden) |
| Cancel | `esc`, or the `[Cancel]` button |

Folders that are links to folders are listed. A folder that cannot be read shows why in the list
(for example `cannot read: permission denied`); the AI accounts folder under
`~/.local/state/vr-ide/accounts/` is listed as `private folder: not listed`, and typing its path
does not open it. A slow folder (a hung mount, a huge directory) shows `reading…` and the window stays
usable; a folder with more than 20 000 entries lists the first 20 000. The picker does not
check what you pick: the owner applies its own rules and reports what it refuses.

### Workspace (several folders)

- `vr-ide dir1 dir2 …` opens each folder as a root of one workspace; a file argument opens the file
  and adds its project as a root unless a folder argument already holds it.
- `vr-ide team.vr-workspace` opens the roots listed in that file; a workspace file is given alone
  (with other arguments vr-ide prints the usage and exits with status 2).
- The explorer then shows one node per folder; a folder that is gone is marked `(missing)` and can
  be removed. Each file operation stays inside its own folder: moving (cut and paste, Move) between
  workspace folders is refused, also through a folder link that leads into another one; copy and
  paste works across them.
- `/ws add`, `/ws remove`, `/ws save`, `/ws open` and `/ws recent` (also in the palette as
  `Workspace: …`) change the folders, see [docs/commands.md](docs/commands.md).
- `/ws open <folder>` switches the window to another folder, `/ws open <file>.vr-workspace` to
  the folders of a workspace file (so does `/ws recent`; a recent workspace on the welcome screen
  adds its folders to the open ones instead, with no question, and a window without a folder
  takes it whole, its workspace file included). Open terminals and AI sessions run in the old folders: "Switching workspace closes 2
  terminals and 1 AI session." asks first (Continue / Cancel, Cancel is the default), then unsaved
  files are asked about; Cancel at either step changes nothing. The window title follows.
- Adding a folder that lies inside a workspace folder (or one that holds workspace folders) is
  refused with one message naming that folder, for example `<new> is inside the workspace folder
  api; nested folders are not added`; nothing is asked and nothing changes. This holds for every
  way of adding (`shift+f1` / Add workspace, `/ws add`, a recent workspace on the welcome screen,
  `+ Add folder…` in the AI picker). Adding a folder that is already a workspace folder is refused
  too.

## Using vr-ide

vr-ide has its own key set: one key per command, each a single key (no `alt`, no key sequences).
vr-ide's own window is the reference: it gets every chord the desktop leaves to the app, so the
defaults include `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i`. In `--tui` a terminal
without the kitty keyboard protocol cannot send those four (it sends `ctrl+i` as `tab`): a
start-up notice lists them and the palette (`F1`) runs the same commands. Every other default is
`ctrl` with a letter, or an F key alone, with `ctrl` or with `shift`. Read mode's `space space` is
built in rather than in the keymap, and `ctrl+h` is an exception (the terminal sends Backspace as
a different byte). The complete list, with command names, is in
[docs/keymap.md](docs/keymap.md); every key can be overridden ([Configuration](#configuration)).
Commands without a default key can be run from the palette (`F1`).
Typing `/` in the palette runs slash commands (`/run`, `/ai`, `/ws add`, `/theme`, `/help`, ...);
the list is in [docs/commands.md](docs/commands.md).
`tab` completes there: command names, paths (`/ws add`, `/ws open`, `/run` file arguments, the
files of `/ssh -i`), `/ssh` hosts and `/ai` tools; a second `tab` lists the candidates, `tab` /
`shift+tab` step through them, `enter` takes one and `esc` closes only the list.

### Files and tabs

| Task | Keys |
|---|---|
| Open a file by path (relative to the project root) | `ctrl+o` |
| Show a file in the explorer (shows, expands, selects and focuses it) | double left click on its tab (two clicks within 400 ms; tabs without a file do nothing extra), or `ctrl+k` |
| Go to File (fuzzy search by name) | `ctrl+p`, or `space` `space` in read mode |
| New file (created on disk at once; there are no untitled buffers; in the active file's folder, else the explorer's selected folder, else the active workspace folder; in the explorer it asks File / Folder first; in a focused terminal it opens a new terminal) | `ctrl+n` |
| Save | `ctrl+s` |
| Save As (a new file name, relative to the project root) | `ctrl+shift+s` |
| Reload the file from disk | palette: Reload File from Disk, or `/reload-file` |
| Restart vr-ide (the installed build) on the same files, terminals and AI sessions; the commands running in terminals run again | palette: IDE: Reload, or `/reload` |
| Close the tab (in a focused terminal `ctrl+w` closes that terminal instead; an AI session gets the key) | `ctrl+w`, or left click the `x` at the end of its label (any tab, without switching to it) |
| Next / previous tab | `f9` / `shift+f9` |
| Command palette | `F1` |

Closing a tab with unsaved changes asks: Save, Discard or Cancel. Discard keeps a copy of your
changes in the [recovery folder](#recovery).

### Editing

Files open in read mode, so a stray key never changes them. `ctrl+i` switches the tab to
edit mode (in `--tui` without the kitty keyboard protocol, which sends it as `tab`, run Enter Edit
Mode from the palette) and `esc` goes back to read mode (it also clears the selection). In read
mode `space` `space` opens Go to File, `space` followed by any other key only shows the hint `space space: go to file`, and `tab`
moves the focus (editor, explorer, terminal; the find box is reached with `ctrl+f` and keeps
`tab` for its fields); in edit mode `tab` / `shift+tab` indent
and outdent. The tab returns to read mode whenever
the editor gets the keys on it again: switching tabs, coming back from the explorer, the find box
or a dialog, or closing the palette without running a command. In read mode, typing and the
editing keys below show the hint "Read mode: ctrl+i to edit" (in `--tui` without the kitty protocol: "Read mode: f1 → Enter Edit Mode to edit"); moving, selecting, copying, find,
Go to Line and save work as usual. The status bar shows `READ` or `EDIT`, and where the terminal
supports it the cursor is a block in read mode and a bar in edit mode. Project replace and reloads
from disk still update open files in either mode.

| Task | Keys |
|---|---|
| Edit mode / read mode | `ctrl+i` / `esc` |
| Go to File from read mode | `space` `space` (or `ctrl+p` anywhere) |
| Command palette | `F1` |
| Focus the next part (read mode) | `tab` |
| Undo / redo | `ctrl+z` / `ctrl+y` |
| Copy / cut / paste | `ctrl+c` / `ctrl+x` / `ctrl+v` |
| Select all | `ctrl+a` |
| Extend the selection | hold `shift` with the arrows, `home`, `end`, `pageup`, `pagedown` |
| Move by word / to start or end of the file | `ctrl+left` `ctrl+right` / `ctrl+home` `ctrl+end` |
| Delete line / duplicate line | `ctrl+d` / `ctrl+l` |
| Move line up / down | `ctrl+up` / `ctrl+down` |
| Indent / outdent (edit mode) | `tab` / `shift+tab` |
| Toggle line comment | `ctrl+/` |
| Go to Line | `ctrl+g` |

Go to Line asks for `line` or `line:column` (1-based, for example `42` or `42:7`).

Terminals send `ctrl+[` as `Esc`, so outdent is `shift+tab`.

### Find and replace (file and project)

`ctrl+f` opens one find box under the tab bar with every result listed under it, like
PhpStorm. Its scope is shown on its left: **File** (the default) or **Project**; `ctrl+f` again
in the box switches between them (with no file open it opens on the project). The editor stays
visible under the box and highlights the matches while the box is open.

| Task | Keys |
|---|---|
| Find in the file / switch the scope to the project and back | `ctrl+f` / `ctrl+f` in the box |
| Move in the result list (the editor shows the match) | `up` / `down` / `pageup` / `pagedown` |
| Go to the selected match (read mode; the box stays open) | `enter` |
| Previous match, staying in the box (kitty keyboard protocol terminals) | `shift+enter` |
| Next / previous match or project result | `f4` / `shift+f4` |
| Replace in the box's scope (File: switches the tab to edit mode; find works in read mode) | `ctrl+r` |
| Search / replace in the active workspace folder (Project scope limited to the folder of the active file, else of the explorer's selected row; every folder when neither is in one) | `ctrl+shift+f` / `ctrl+shift+r` |
| Replace in the file: asks Replace: One / All / Cancel (the box shows "enter replace") | `enter` in the replace field |
| Switch between the find and replace fields | `tab` / `shift+tab` |
| Close the box (back to read mode) | `esc` |

The query says how to search; there are no option buttons:

| Query | Searches for |
|---|---|
| `foo` | the text `foo`, case-sensitive |
| `foo/i` | the text `foo`, ignoring case |
| `/fo+/` | the regular expression `fo+` |
| `/fo+/i` | the regular expression `fo+`, ignoring case |
| `a\/b` | the text `a/b` (`\/` is a literal slash) |

A bad regular expression is shown in the box and nothing is searched.

In File scope the list shows every match as `line  text` (at most 20 000) and follows your
typing. In Project scope press `enter` to search; results stream in as the files are scanned,
grouped by file (and by root when the workspace has several folders), with the count on the box's
first row. `down` moves into the results; `enter` on a result opens the file at the match. Files
matched by `.gitignore` are not searched; hidden files are.

Replacing across files is always previewed first:

1. Press `ctrl+r` in the box on the project (or with no file open), press `ctrl+shift+r` (the active
   workspace folder only), or run Replace in Project from the palette (every folder), fill in the
   search and the replace field.
2. Press `enter` in the replace field: the box lists a preview per file. Nothing is written yet.
3. Move through the preview; `space` checks or unchecks a file (unchecked files are left alone).
4. Press `enter` to confirm. A dialog asks Replace or Cancel; Cancel is the default button.
5. `esc` closes the preview without changing anything. While a preview is being prepared or a
   replace is running, `esc` cancels it; the files it has not reached stay as they were and the
   result lists what was changed.

A file that is open in a tab is changed in its buffer as one undoable edit and is not saved for
you; other files are written to disk. A file that changed on disk after the preview is refused,
not overwritten.

### Explorer

| Task | Keys |
|---|---|
| Show the explorer and focus it / hide it (the editor gets the keys) | `ctrl+e` |
| Focus the explorer | `ctrl+b` |
| Reveal the active file in the tree | `ctrl+k` |
| Cycle focus between the parts (from the explorer or the editor in read mode) | `tab` |
| Back to the editor | `esc` |
| Move, expand, collapse | `up` `down` `pageup` `pagedown` `home` `end`; `right` expands, `left` collapses or goes to the parent |
| Open a file / toggle a folder | `enter` |
| New file or folder (asks File / Folder, File first, then the name) | `ctrl+n` |
| Rename | `f2` |
| Delete (asks first, moves to the system trash) | `delete` |
| Copy / cut / paste | `ctrl+c` / `ctrl+x` / `ctrl+v` |
| Show / hide hidden files, ignored files | `ctrl+h` / `ctrl+f6` |
| Search / replace in the folder under the cursor (a file row: its folder) | `ctrl+shift+s` / `ctrl+shift+r` |
| Go to File limited to that folder (`Explorer: Go to File in Folder`) | `space` `space` |

In the explorer `ctrl+shift+s` and `ctrl+shift+r` win over the global keys (Save As, Replace in
Workspace Folder) only while the explorer has the keys; the find box opens in Project scope with
the folder as its scope, as the right-click menu's Search in Folder and Replace in Folder do. The
second `space` runs Go to File listing only the files under that folder; one `space` alone does
nothing. In `--tui` without the kitty keyboard protocol the palette (`F1`) runs the first two.

`Explorer: Reveal Active File` expands the tree down to the file in the active tab.
`Explorer: Toggle` (show or hide, focus stays where it is) and `Explorer: Move` (asks for the
destination folder, relative to the project root; with several workspace folders it is typed as
shown in the explorer, `folder-name/path`, and must be in the same folder) are palette only.

By default dotfiles and paths matched by `.gitignore` are shown (the ignored ones dimmed); `ctrl+f6`, `/ignored` or `show_ignored = false` hides the ignored ones. Copy, move and rename
never overwrite an existing item. Mouse clicks and the wheel work in the explorer.

A right click on a row selects it and opens a small menu at the pointer with the same actions as
the keys above: New… (File / Folder), Rename…, Copy, Cut, Paste and Delete, each with its key on
the right (taken from your keymap). Actions that cannot apply are dimmed: Paste while nothing is
copied or cut; Rename, Copy, Cut and Delete on the project folder row. A right click below the last
row targets the project folder (New, Paste); one on a row of a multi-selection keeps the selection.
With several workspace folders, the menu of a folder's root row also has **Remove Folder from
Workspace** (not on the last one); it takes the folder out of the workspace and leaves its files and
open tabs as they are.
On a folder or a workspace folder row (not a file) the menu also has **Search in Folder** and **Replace in Folder** (D328): the find box opens in Project scope limited to that folder, which is shown as the scope (`Project: src/ui`), with the cursor in the search field. Results, the replace preview and the replace itself only touch files under that folder (in a multi-folder workspace, only that folder of its root). `ctrl+f` switches to File scope and back to the whole project, and closing the box ends the folder scope.
`up`/`down` (and `home`/`end`) move, `enter` or a left click runs an item; `esc` or a click outside closes the menu.
Inside a terminal whose program asked for the mouse, the right click still goes to the program.

### External changes

If a file you have open changes on disk:

- With no unsaved changes in the tab, it reloads by itself.
- With unsaved changes, the tab is marked and a prompt asks **Reload** (take the disk version; your
  text is first copied to the [recovery folder](#recovery)) or **Keep mine** (keep your buffer;
  saving then asks again before replacing the file).
- If you save a file that changed on disk since you opened it, the save stops and asks **Keep
  mine** (replace the disk version with yours), **Reload** (take the disk version; your text goes
  to the recovery folder first) or **Cancel** (the default). vr-ide never silently overwrites
  someone else's version.

`Reload File from Disk` and `Save (overwrite)` are available from the palette.

### Quit guard

`ctrl+q` quits at once when everything is saved. With unsaved files it lists them and offers Save
all, Discard or Cancel; Discard keeps a copy in the [recovery folder](#recovery). If a project
replace is still running, `ctrl+q` asks Quit anyway or Cancel (Cancel is the default). While
programs run in the [terminal panel](#terminal) it asks "N terminals still running" with Quit anyway
or Cancel (Cancel is the default); quitting hangs up every terminal's process group (SIGHUP, then
SIGKILL for a program that ignores it).

It is one question, never two in a row: running terminals, AI sessions or a running
[Disk Cleanup](#disk-cleanup) and unsaved files are named together, with Save all, Discard and
Cancel. When the question names running work it starts on **Cancel**, so one `Enter` never saves,
quits and stops them. Quitting while a cleanup removes files stops it (the command in progress is
ended), waits a few seconds for its results and prints the summary and the log path after the
screen is restored. `IDE: Reload` is refused while a cleanup runs (press `s` in its view to stop it
first), because a reload asks nothing.

### Terminal

``ctrl+` `` opens a terminal panel under the editor, running your `$SHELL` (`/bin/sh` if it is
unset or does not start) in the project root with `TERM=xterm-256color`. Press it again, wherever
the keys are, to hide the panel (the shells keep running); click the editor to leave the terminal
with the panel shown. `shift+f12` from the editor hides the panel too. No terminal starts until you
open one. Switching to another workspace (`/ws open`, `/ws recent`) closes every terminal, after
asking (see [Workspace](#workspace-several-folders)).

- A focused terminal receives every key, `ctrl+s` and `ctrl+p` included, so `vim`, `htop`
  or `lazygit` work as in any terminal; vr-ide keeps only ``ctrl+` ``, `F1` (the command window),
  `ctrl+f7` (panel position), `ctrl+f8` and `ctrl+f9` (panel size), `F11` (full screen), `ctrl+n` (a new terminal, like
  the `+` button) and `ctrl+w` (close this terminal, like its `x`; it asks first while a program
  other than the shell runs); the other panel keys work from
  the editor. The status bar shows `TERM` while the terminal has the keys (read and edit mode do
  not apply there).
- The `+` after the tabs opens another terminal (in the active file's workspace folder); the `x`
  at the end of a tab closes that terminal (the last one hides the panel); while a program other than
  the shell runs in it, the `x` first asks "Close terminal?" (Close / Cancel, Cancel is the default). `f8` / `shift+f8` move
  to the next / previous one and `ctrl+f8` / `ctrl+f9` grow / shrink the panel (from the editor or a focused terminal; `f8` goes to the program there).
  The tab bar shows each terminal's title (set
  by the program, or the shell's name) and `[N]` once it exited. Long titles such as bash's
  `user@host: ~/dir` are cut from the left so the directory stays; when the tabs do not fit, the
  active one stays in view and `+N` counts the others. Click a tab to switch; drag a tab along
  the bar to move it (it stays the active one, its number and `f8` / `shift+f8` follow the new
  order; past the last tab shown it moves on one place per cell, past those behind `+N`,
  and left of the first tab shown, at the bar's left edge, it moves toward the front the same
  way); drag the rest of the tab bar to resize the panel at the bottom
  (`terminal_height_percent` in settings, 40 % by default, at least 5 rows).
- `ctrl+f7` (from the editor or a focused terminal; or `/term right`, `/term bottom`) moves the
  panel to the right of the editor for the session: the editor's full height,
  `terminal_width_percent` of the editor column (40 %, at least 20 columns); drag the separator
  or use `ctrl+f8` / `ctrl+f9` to change the width. Under 60 editor columns it shows at the
  bottom. `terminal_position = "right"` in settings keeps it.
- `F11` (from the editor or a focused terminal; or "Terminal: Toggle Full Screen" in the command
  window, for a `--tui` host terminal that keeps F11 itself) gives the active terminal tab the
  whole window: only the last row stays vr-ide's (`TERM`, the tab's title and `f11 exit`).
  `F11` again gives back the layout of before (the panel hidden or shown, at its size). Switching
  tabs keeps full screen; closing the last tab ends it; resizing the window resizes the program's
  terminal. With no terminal tab open it only shows a notice.
- When the program exits the panel says "[process exited N] — Enter to restart, ctrl+w to close"
  (shorter on narrow screens: "exited N · Enter · ctrl+w").
- Notices above the status bar: `Esc` goes to the program while a terminal has the keys, so click
  a notice to dismiss it there. The row shows one notice at a time: a short-lived one (a reply to
  a command) comes before the warnings that stay until dismissed, and each is shown for its
  whole 5 seconds before it goes.
- `shift+pageup` / `shift+pagedown` and the mouse wheel scroll back (10 000 lines, setting
  `scrollback`); a key sent to the program or a paste returns to the bottom, while new output
  leaves a scrolled view where it is (the `↑` indicator shows you are scrolled back). Programs that
  use the mouse get it; hold `shift` to select text anyway.
- Dragging the mouse selects and copies to the clipboard; a click on one cell only gives the focus
  (it selects nothing and leaves the clipboard as it was). `ctrl+shift+c` copies the selection (nothing selected: a notice, nothing is sent), `ctrl+shift+v` pastes (bracketed when
  the program asked for it), as does your terminal's own paste; in the window it also works while
  an input method such as project-a is on, including right after a word typed in Vietnamese mode.
- `ctrl+click` on a link opens it ([Links](#links-in-terminal-and-ai-tabs)).
- Colours: the terminal panel and the AI panel follow the theme. In `synthwave` and `dracula` they
  take the editor's own background, text and selection colours; in `dark` and `light`, which leave
  the editor on the colours of your terminal (the window's own palette in the window), the panels
  do the same, so they look like the editor in both. The 16 ANSI colours of each theme are moved
  toward the text colour until they read on the background (at least 3:1). A colour a program sets
  itself (256-colour or true colour) is drawn as it asked. A theme switch repaints both panels at
  once. The AI panel differs from the terminal panel only by an accent (the theme's AI colour) on
  its active tab and its `+`, and on its left border while it does not have the keys.
- With the kitty keyboard protocol `ctrl+space` is a separate key that reaches the program.
- Without it your terminal sends ``ctrl+` `` as NUL, the same byte as `ctrl+space` and `ctrl+@`.
  vr-ide takes NUL as ``ctrl+` `` everywhere, so it hides the panel from inside a terminal too,
  and programs never get `ctrl+space`. If a program needs it (Emacs's mark, a shell binding), set
  `terminal_pass_nul = true`: NUL then goes to the program, a click on the editor leaves the terminal, ``ctrl+` ``
  from the editor shows or hides the panel, and `shift+f12` from the editor hides it. The tab bar's
  hint shows the way out that works in your setup.

#### Links in terminal and AI tabs

`ctrl+click` opens the link under the pointer, in a terminal tab and in an AI session alike. A
plain click keeps its meaning (focus or selection, or the program's own mouse), and neither half
of a `ctrl+click` on a link reaches the program, also when the program asked for the mouse.

| What you click | What happens |
|---|---|
| An `http` / `https` URL in the text (also wrapped over rows; a trailing `.,;:!?'"` is left out, and a trailing `)` or `]` when the URL has no opener for it) | opens in the browser through `xdg-open`, run directly with the URL as one argument (no shell) |
| An OSC 8 hyperlink (`http`, `https`, `file`) | the same for a web link; a `file://` link opens like a path |
| `path`, `path:line` or `path:line:col` | opens in the editor at that line, when it is an existing file under a workspace folder or the folder the session started in (a relative path starts in the folder of the program holding the terminal) |

- With `ctrl` held, the link under the pointer is underlined. An OSC 8 link whose target differs
  from its text shows ` → <target>` on the grid's bottom row (top row when the link is on the
  bottom one), and it opens only once that target has been shown: the first `ctrl+click` shows
  it, the next one opens it.
- Other schemes do nothing, and neither does a link with a control or invisible character (bidi
  override, zero-width) in it.
- A session on an SSH place, or a terminal running `ssh`, `mosh`, `docker` or `kubectl`, opens
  URLs only, never a path on this machine.
- Nothing under the AI accounts folder is looked at, underlined or opened
  ([Safety model](#safety-model)).

### AI panel

`f12` shows a column right of the editor, the window's full height, for terminal coding agents
(claude, codex, gemini, aider, cursor-agent: the `ai_tools` setting; only the ones found on `PATH`
are offered). Each tab is one agent session, and several sessions of one tool can run at once
(`1 claude`, `2 claude·2`). With one workspace folder a session starts there; with two or more, or
none, the picker asks for the folder after the tool (below). Switching to
another workspace closes every session, running or exited, after asking (see
[Workspace](#workspace-several-folders)); a `--session` window then keeps none of them.

| Task | Keys |
|---|---|
| Show the AI panel with the keys / hide it (the agents keep running) | `f12` |
| Start a session (picker: tool, then the folder when the workspace does not have exactly one, then New / Continue last / Choose earlier) | `ctrl+f12`, or the `+` of its tab bar, or `/ai` (picker) or `/ai <tool>`, or the welcome screen's `+ AI session` button |
| Next / previous session | `f7` / `shift+f7` |
| See what changed while the session ran | `f6` (list at the top of its tab), `enter` opens a file as a diff in the editor |
| Keep / revert the selected change (list or diff tab) | `f5` / `shift+f5` |
| Back to the editor (panel stays) | `f3` |
| Panel width while it has the keys | `ctrl+f8` / `ctrl+f9`, or drag its separator |
| Account, usage, rename or close for a session | right-click its tab (below) |
| Rename / close a session | the tab's menu, or palette: AI: Rename Session…, AI: Close Session (or the tab's `x`) |

A focused session takes every key except `f1`, `f3`, `f6`, `f7`, `shift+f7`, `f12`, `ctrl+f12`,
`ctrl+f8`, `ctrl+f9` and ``ctrl+` ``; `ctrl+w`, `ctrl+n` and `f5` reach the agent (`f6` opens the changes list). Continue last and
Choose earlier use the tool's own resume (claude `--continue` / `--resume`, codex `resume --last` /
`resume`: `continue_args` and `resume_args` in `ai_tools`); vr-ide never reads the tools' history.
A user file with the older `ai_presets` list still works: it is read as `ai_tools` (set only one
of the two keys), and its entries need `continue_args` / `resume_args` for Continue last / Choose
earlier.
An agent that exits keeps its screen (`shift+pageup` / `shift+pagedown` scroll it back) and shows
the exit line below it; `enter` starts it again with its continue arguments. With
`vr-ide --session` the panel comes back as it was (shown, width, sessions and their names), each
session started with its continue arguments and sent no input; a session whose tool is no longer
in `ai_tools` or on `PATH`, or whose folder is no longer a workspace folder, is not reopened (one
notice each). While the panel shows, a terminal set to the right sits at the bottom of
the editor column. The tools are started directly (no shell), found only in the absolute
`PATH` entries, and get no `VR_IDE_*` variables.

#### Choosing the folder

A session runs in a workspace folder. The picker asks which one when the workspace does not have
exactly one folder, so a start is never in a folder the workspace does not hold. Adding a folder
later never moves a running session: each keeps the folder it started in.

- One folder: no question; the session starts there.
- Two or more folders: after the tool (and its account), a folder step lists the workspace folders
  (name and path, the path shortened from the left when it is long), then `+ Add folder…`. The
  folder of the active file is highlighted. `up` / `down` move, `enter` or a click picks, `esc`
  steps back to the tools. A tool that can pick up an earlier conversation then shows its New /
  Continue last / Choose earlier step for that folder.
- No folder (a window started without one): the step offers only `+ Add folder…`.
- `/ai <tool>` (with `@account` when the tool has accounts) asks the same step when the workspace
  does not have exactly one folder, and the folder you pick starts a New session at once, with no
  second step.
- `+ Add folder…` opens the [folder picker](#folder-picker) titled `Add Folder` over the AI picker.
  The folder is added with the `/ws add` rules (a folder inside a workspace folder is refused, see
  [Workspace](#workspace-several-folders)), then a New session of that tool and account starts in
  it. `esc` in the popup comes back to the folder step; a folder that is refused says why
  (`AI: Add Folder: …`) and nothing starts; while the check is still running, the session starts
  once the folder is in the workspace.

#### Tab menu

A right click on a session's tab opens a menu under the pointer and makes that tab the active
one. From top to bottom:

- The tab's usage, one window a line as `/ai usage` shows it (`no usage reported yet` before the
  first report; `codex does not report usage` for a tool that reports none). The box's title is
  the tab's account, e.g. `claude@work`.
- For claude and codex, the tool's named accounts, never the tool's own config, with `●` on the
  tab's current one and, for claude, each account's last known usage, the newest any session of
  the account reported in any vr-ide window (`5h 63% · wk 41%`, with `(as of 14:05)` once that
  reading is ten minutes old; else `limited until 15:00`, `limited` or `no usage yet`). Choosing
  another account switches the tab at once, busy or not, by the rules under [Accounts](#accounts)
  (Switch). `Remove account…` turns the menu into the list of accounts to remove, leaving out
  every account a session uses in this or another vr-ide window (when that is all of them, one
  notice says so instead); choosing one asks the remove question described there.
- `Rename…` (the same as AI: Rename Session…) and `Close` (asks first while the agent is running:
  "is running; closing the session ends it.", Close / Cancel, Cancel being the default).

`up` / `down` / `home` / `end` move over the rows that can be chosen (the current account and the
usage lines cannot), `enter` chooses, `esc` or a click outside closes it, and any other key closes
it and then does its usual job. A mouse move highlights a row and a left click chooses it. A
right click on another tab opens that tab's menu. On a short screen the rule lines drop out and the
list scrolls so the selected row stays visible.

#### Accounts

claude and codex sessions can each run on their own account, side by side. vr-ide keeps one
config folder per account, `~/.local/state/vr-ide/accounts/<name>/` (private to you, 0700),
and starts a session on it with `CLAUDE_CONFIG_DIR` (claude) or `CODEX_HOME` (codex) set to that
folder, for that session only; `default` is the tool's own config (no variable). The picker lists
each tool's accounts under it. Once a tool has an account, its own config is no longer offered:
the picker shows only the accounts, `/ai claude` without `@` is refused with the accounts to name
(`/ai: claude has accounts; name one: @alt, @work`), and a saved tab that ran on the tool's own
config is not reopened (one notice names those tabs and the accounts to pick).

- Add: `+ Add account…`, type a name (`a-z 0-9 - _`, up to 32, unique across tools), `enter`: the
  folder is made and a terminal tab opens running the tool's own login with that folder
  (`claude` with `CLAUDE_CONFIG_DIR`, then type `/login`; `codex login` with `CODEX_HOME`). The
  sign-in page opens in your normal browser and signs in the claude.ai / ChatGPT account that
  browser is logged in to: sign out there first, or use a private window, when adding a second
  account. Then pick `tool@name` in the AI panel. vr-ide never reads, copies or stores tokens.
- Use: pick the account in the picker, or `/ai claude @work` (`tab` after `@` completes the names). The tab shows it (`2 claude@work`);
  a restored session reopens on the same account, or not at all (a notice) when its folder is
  missing or not safe — never on `default`.
- Switch: right-click a session's tab ([Tab menu](#tab-menu)) and pick another account. The tab switches at once, busy or
  not, with no question, and keeps its name and folder: it resumes the conversation by its id
  when that account can open it (for claude: the conversation's transcript is in that account's
  history, which the shared history gives every account), else it starts a new conversation with
  the one notice `claude@personal: new conversation; the old one stays on claude@work` (never
  an id claude would only refuse). Without a known id a restart (Enter on an exited tab, a
  reopened tab) of a tool that has accounts also starts a new conversation, never `--continue`.
- Remove: `del` on the account in the picker, or `Remove account…` in a tab's right-click menu
  (then the account; an account a session uses is not listed there). It asks first, and is
  refused, before anything is asked or deleted, while a session on it is open in this or another
  vr-ide window or its login terminal tab still runs. The folder is deleted for good (not to the trash): the tool's login and settings, and
  the web sign-in data an earlier vr-ide version kept for the account under
  `~/.local/state/vr-ide/ai-login/`. Conversation history is shared and stays: only the account's link to it
  is removed (history that could not be shared, see below, lies in the folder and goes with it;
  the question says which applies). The sign-in stays valid at the provider, so run `/logout`
  in a session on that account first if you want it ended.
- History is shared, logins are not: every account of a tool sees the conversations of the
  default account and of each other (`/resume` lists them all). vr-ide makes the account's
  history entry (`projects` for claude, `sessions` for codex) a link to the default account's
  history folder, `${CLAUDE_CONFIG_DIR:-~/.claude}/projects` or `${CODEX_HOME:-~/.codex}/sessions`
  as vr-ide itself was started. An account that already has history gets it moved into that
  folder once, when a session starts on it and no other session uses it; nothing is ever
  replaced. The account stays "not shared" (a warning says why, its files stay where they are)
  when its entry is a link elsewhere or a file, a file exists on both sides, it
  holds links or special files, the two folders are on different file systems, or the shared
  folder is open to others (vr-ide does not change its permissions: run `chmod 700` on it).
  It is tried again on the next start. Removing an account removes only the link.
- A folder that is a symlink, belongs to another user, or is open to others is refused or made
  private (0700) before use. vr-ide switches accounts on its own only at a usage limit (below).

#### Usage

A claude session shows how much of its account's usage limit is used, as claude reports it to its
status line (vr-ide starts claude with `--settings` naming vr-ide itself as the status-line
helper; nothing is read over the network or from claude's files). The tab reads
`2 claude@work 63%`: the 5-hour window, or the weekly one as `91%w` when that is the higher, in the
warning colour from 90 %. When the tab bar runs short the percent goes before any tab is folded
into `+N`; a tab at 90 % or more then shows `!` after its number (`2!`), in the warning colour.

- Reaching 90 % of a window gives one notice per window, e.g. `claude@work used 91% of its 5-hour
  limit (resets 15:00)`.
- `/ai usage` lists the active session's account with both windows and their reset times, in
  local time (`Dec 3 15:00` when a day or more away).
- When the tool shows its limit message, one notice says so, with the reset time when shown.
  When no reset time is known (none on screen, none in a report at 100 %), the account counts as
  limited for an hour, unless claude reports it under 100 % before then.
- Usage is per account, whichever session reported it. Each report is kept with the time it was
  read in vr-ide's account state, shared by every vr-ide window; each window reads it back every
  10 seconds, off the UI thread, while it has a local session (a window whose sessions all run
  on SSH workspaces never opens this machine's account state). A tab whose own last report is
  older than its account's newest reading, from another tab or another vr-ide window on the
  same account, shows that reading
  (and `/ai usage` says it), the tab menu and the welcome screen's accounts list show the
  newest reading of each account, and the automatic switch reads the same shared state, as it
  stands then, when it picks the next account. A reading ten minutes
  old or more carries its time wherever it is shown (`as of 14:05`; in the tab label
  `5h 42% wk 87% (14:05)`); a window whose reset has passed reads as reset,
  never as its old percent.
- Only sessions vr-ide starts report. claude gives its usage only to a status-line command named
  in its settings, its statusLine JSON does not say which account it is, and claude documents no
  command or file that holds the 5-hour and weekly use. A plain `claude` in another terminal
  (on `~/.claude`, or on an account folder with `CLAUDE_CONFIG_DIR`) would need a status line in
  a settings file vr-ide does not change (your `~/.claude/settings.json`, or the one claude keeps
  in the account folder). Its use shows once a vr-ide session on that account reports again;
  until then the account shows its last reading with its time. vr-ide asks claude and the
  provider nothing for this: no request, no prompt, no usage spent.

Other tools (codex, gemini, ...) show no usage; `/ai usage` there says `codex does not report
usage`.

#### Switching accounts at a limit

When a claude session shows its limit message, vr-ide moves it to another account: it ends
claude, waits until it is gone, starts it again in the same tab on the next account with
`--resume <conversation id>`, and types one line (`ai_auto_switch_prompt`, default `Continue where
you left off.`) and Enter once claude's input box is back. A notice says so and stays until
dismissed: `switched from claude@work to claude@personal (claude@work limited until 15:00)`
(`claude` alone is the default account). Reaching 100 %
alone switches nothing; only the limit message does.

- The next account is the one after the current among the named accounts in the picker's order,
  wrapping (the tool's own config, `default`, is never a target). Skipped: accounts limited until a later time, accounts whose history is not
  shared, and accounts vr-ide has not yet seen working — an account counts as working once
  claude has run on it in vr-ide and reported its usage, so sign in and use each account once.
  An account that shows the login screen is taken as not working and the next one is tried.
- The conversation goes along only when the next account can open it, as for a switch by hand:
  its transcript is in that account's history. When it cannot (the id is not known yet, claude
  reports it with its usage, or the transcript is not there), the next account still takes over
  on a new conversation, nothing is typed into it, and the notice ends `; new conversation, the
  old one stays on claude@work` (never an id claude would only refuse).
- Nothing is switched, and a notice says why, when no account is left. When every other account is limited:
  `all claude accounts are limited until 15:00` (the earliest reset of the others); otherwise
  each one with its reason, e.g. `no other claude account can be used now (claude: not used in
  vr-ide yet; claude@home: busy (being removed or set up); claude@team: limited until 15:00)`. The reasons: limited,
  not used in vr-ide yet, history not shared (its warning comes once per account per run),
  busy (being removed or set up), account folder not usable, not logged in. The session stays
  as it is.
- The line is typed only into claude's idle input box: not into a trust, login or permission
  question, and not when you typed, pasted or clicked in the session after the limit. If the
  box does not appear within 30 seconds: `claude@personal is waiting: type to continue`.
- At most three switches per session in 30 minutes; then auto-switch turns itself off for that
  session, with a notice naming `/ai autoswitch on` to turn it back on. A limit in the first minute on the new account counts only once
  claude has reported from it.
- Off: `ai_auto_switch = false` in `settings.toml` for new sessions, or `/ai autoswitch off`
  (`on`) for the active one; its tab then shows `⊘` after the label (`2 claude@work ⊘ 63%`).
- A resumed conversation shows its last lines again; an old limit message among them counts
  only after you (or the typed line) sent a non-empty line to that run; with "Choose earlier" the Enter
  that picks the conversation in its list does not count.

Enter on an exited claude session, and reopening a `--session` window, also resume the tab's own
conversation by its id when claude reported one (the id is kept in the session file); without
an id they use the continue arguments, which with a shared history pick the folder's most
recent conversation of any account and tab. If claude does not find the conversation, the next
Enter falls back to the continue arguments. A run that cannot report (its report files could not
be set up) keeps its id when it ends.

#### Clearing a session's context (auto-clear)

A claude session cannot type `/clear` into its own prompt, so vr-ide does it at a clean stop
point. Every claude session vr-ide starts in a local window gets the environment variable
`VR_IDE_HANDOFF`: a file path, new for every run, in `<state>/ai/handoff/` (a folder only you can
read, `0700`, checked to be yours and not a link). When the session writes a one-line resume
prompt there (at most 1 KiB) at a clean stop point (no agents running, its work committed),
vr-ide, once the session is idle:

1. reads the file and removes it before typing anything (a link, a folder, a file of another
   user or a file over 1 KiB is removed and not used, with a notice);
2. types `/clear` and Enter;
3. waits for claude's input box (up to 30 seconds), then types the resume line (one line, control
   characters dropped; an empty file gives `Continue the work from where you left off.`, for a
   team leader `Read .ai-dev-team/workspace/02_tasks.md and continue the run from its hand-off line.`)
   and Enter;
4. shows one notice: `claude@work: context cleared and resumed`.

Idle means: no output for 20 seconds, claude's idle input box on screen (not a trust, login or
permission question, not scrolled back), you typed, pasted or clicked nothing in that tab for 20
seconds, no account switch under way, and for a team leader no native workers running (a team run
by another vr-ide is left alone). A tab is cleared at most once in 10 minutes. Typing into the tab
after `/clear` leaves the resume line to you.

Context fill: when claude's own indicator (`Context left until auto-compact: 9%`, `Context low
(9% remaining)`) shows `ai_auto_clear_context_left` percent or less (15 by default, 0 never asks)
and the session is idle, vr-ide does not clear blindly: it types one line asking the session to
write its hand-off to `$VR_IDE_HANDOFF` at its next clean stop point, and clears once the file is
there. No hand-off within 15 minutes: one notice, nothing else.

- `ai_auto_clear = false` in `settings.toml` turns the automatic clear off; "AI: Clear Context
  Now" (`shift+f6`, also from a focused AI session) still clears the active claude session at once
  with its hand-off line (or the default line), when claude is at its input box and no team
  workers run.
- Local windows only: an SSH workspace's sessions run on the server, get no `VR_IDE_HANDOFF` and
  are never cleared from here; the command is refused there.
- Hand-off files of ended runs are removed when the run ends, and those of ended vr-ide
  processes at the next claude start.

Workspace access: a claude session vr-ide starts in a local window may read, create and edit
files in every folder of that window's workspace without asking. vr-ide passes
`--add-dir <folder>` for each folder, and its own per-session settings file allows `Read` and
`Edit` on those folders. No permission mode is set: claude's own mode applies. A PreToolUse hook
(`vr-ide hook-roots`) reads the session's current folder list on each file tool call and shell
command (Bash, PowerShell, Monitor):

- The session may write in the folder it was started in (for its whole run), in every folder the
  workspace lists at that moment, and in vr-ide's state folder (`~/.local/state/vr-ide/` by
  default). Any other write is refused, and the reason names the state folder as the place for
  other files. A folder you remove from the workspace is no longer writable for running sessions
  (unless it lies in their start folder); nothing else changes and no session is restarted.
- Reads are never refused, anywhere.
- Writes into vr-ide's config folder are refused, also when it lies in a writable folder.
- Edits under a `.claude/` folder always ask (the team's `.claude/worktrees/<name>/` folders
  count as ordinary folders).
- A path is checked as written, with `..` folded and with every link followed; a writable folder
  is taken as it was when vr-ide first saw it, so replacing it with a link later gains nothing.
- For a shell command the hook works out what it writes, and only for the programs it knows:
  redirections (`>`, `>>`, `&>`; `/dev/null` and the standard streams are fine); every argument
  of `rm`, `rmdir`, `unlink`, `shred`, `truncate`, `touch`, `mkdir`, `mkfifo`, `mknod`, `chmod`,
  `chown`, `chgrp`, `chattr`, `setfacl`, `mv`, `tee`, `gzip`, `gunzip`, `bzip2`, `bunzip2`, `xz`,
  `unxz`, `zstd`, `rename` and PowerShell's file cmdlets; the destination of `cp`, `ln`,
  `install`, `rsync`, `scp` (and the sources of a hard link, `ln` or `cp -l`, which becomes the
  same file); the output of `dd`, `curl`, `wget`, `sort`, `unzip`, `tar`, `mktemp`; `git clone`
  / `init` / `worktree add`, `git rm` / `mv`, and the working folder for the git commands that
  change the working tree (`checkout`, `switch`, `restore`, `reset`, `apply`, `am`, `stash`,
  `clean`, `pull`, `merge`, `rebase`, `cherry-pick`, `revert`, `commit`); `patch` (the working
  folder and the files given); `sed -i` / `perl -i`; a `find` that deletes or runs such a
  command; and the same inside `sh -c` (options before the script are skipped), `eval`,
  `$(…)` or backquotes (also inside double quotes), a subshell right after a keyword
  (`if(…)`), and a here-document or here-string fed to a shell, to `bash -`, `bash /dev/stdin`
  or `. /dev/stdin`. Quoted characters are taken literally, and so are the characters of the
  folder the command runs in. `~user` is that user's home, `~+` the folder the command runs
  in; an unknown user, `~-`, or `~` / `$HOME` without a usable home folder is refused. A
  command, working folder, home folder or `TMPDIR` holding a character of Unicode plane 16's
  private-use area (U+100000 to U+10007F, never typed in practice; icon-font characters are
  fine) is refused, because the hook uses those as stand-ins for quoted characters. Braces
  are expanded the way bash does (`{a,b}`); for a glob (`*`,
  `?`, `[…]`, an extglob group such as `@(…)`) the folder before it is checked, a glob that
  could match vr-ide's config folder is refused and one that could match a `.claude` folder
  asks. Your shell may set `dotglob`, `extglob` or `globstar`, so for the config folder a
  leading `.` may match and `**` spans folders; for `.claude` a leading `.` counts when
  written, when the command mentions `dotglob` or `GLOBIGNORE`, below the first folder level,
  or when a `.claude` folder lies right there.
- Removing, moving or changing the permissions of a folder that holds vr-ide's config folder
  (`rm -rf ~/.config`, `mv`, `chmod`, `chown`, `chgrp`, `chattr`, `setfacl`, `rmdir`, `shred`,
  `rename`, `Remove-Item`, `Move-Item`, `Rename-Item`) is refused, and so is a `find` started
  there that deletes or runs such a program (`find ~ -delete`) and `rsync --delete` into it.
  `mv` and `Move-Item` count only what they move away, not the destination (`mv f ~/` is
  fine). Creating in or copying into such a folder (`cp f ~/`, `touch`, `mkdir`, a recursive
  copy or an extract into it) is not checked against the config folder below it.
- Stricter than bash: an unquoted absolute path that runs through a folder whose name holds
  glob characters (`/home/me/app[v2]/f`) is judged as a glob by the folder before them, so a
  write there is usually refused as outside (quote the path); a relative
  path with `..` after a `cd` to a glob (`cd build*; rm ../f`) is judged as anywhere and
  refused.
- Not seen by the shell check: any other program's writes (a build, `npm install`, `zip`,
  `split`, `awk -i inplace`, `7z`, a script or an interpreter's code), the files named inside a
  patch, paths held in variables (other than `$HOME` / `$PWD`), passed through `xargs` or piped
  into a shell (`echo … | sh`), and a link inside a writable folder that a glob matches. Shell
  commands still ask as claude's own rules say.
- All of this is a guard rail, not a lock: the state folder, which sessions may write, also holds
  each session's own folder-list and settings files, so a session can change its own limits.
- Never granted: your home folder itself, a folder holding vr-ide's state or config folder, and a
  folder whose name has a line break.
- If the folder list cannot be kept current for a running session, its file and shell tools are
  refused and vr-ide restarts it on its conversation at its next idle point.
- The grant needs claude 2.1.295 or later (its `onFailure: "block"` makes a failed hook refuse
  the call); with an older claude, or one whose version vr-ide cannot read from claude's
  `versions/` folder, sessions start without it and vr-ide says so once.
- If the hook cannot read its input (or, for a write or a shell command, the folder list),
  panics, or has not answered within 5 seconds, it refuses the call.
- The native team leader never gets it: its allow list holds only the team tools.
- `ai_edit_all_workspaces = false` in `settings.toml` turns all of this off for new sessions.
- SSH workspace sessions are never changed.

Codex sessions switch the same way, with `codex resume <conversation id>` (never `resume --last`),
and Enter on an exited codex session or a restored tab resumes by that id too. Codex has no status
line for vr-ide, so its id comes from codex's `notify` program: vr-ide starts codex with
`-c notify=["<vr-ide>", "--ai-codex-notify", "<report file>"]`, and after each finished turn codex
runs vr-ide with the turn's details, of which only the conversation id is kept (nothing is read
from codex's files). This replaces your own `notify` setting from `~/.codex/config.toml` for the
sessions vr-ide starts. What follows from it:

- The id is known only once codex finished its first answer in that run; a limit before that
  gives the limit notice and `codex@work: session id not known; not switching accounts`.
- A turn whose text is larger than 128 KiB (a big paste) reports no id: Linux does not let codex
  pass that much to vr-ide in one argument. Any smaller turn before or after it does.
- Enter on an exited codex tab resumes its conversation by id even when you quit before codex
  answered; only codex's own `No saved session found with ID …` drops the id, and the next start
  is then a new conversation (never `resume --last`).
- A codex tab with no id at all (quit before codex's first answer) also starts a new conversation
  on Enter or when its `--session` window reopens, never `resume --last` (which could open another
  tab's conversation), with the notice `codex@work: conversation id not known; started a new
  conversation`.
- Codex does not report usage this way, so a codex tab shows no percent and `/ai usage` has
  nothing for it; limits are seen from codex's limit message only. A codex account counts as
  working once it finished an answer in vr-ide.
- The continue line is not typed into codex (vr-ide does not know codex's input box and
  questions): after the switch a notice says `codex@personal is waiting: type to continue`.
  A sign-in screen is still noticed and the next account tried.
- With codex's sub-agents the id of the last finished turn is kept; should that be a sub-agent's,
  the switch resumes that conversation of the same folder.

The other tools (gemini, aider, cursor-agent) get no limit notice and are not switched.

#### Agent notifications

When an agent rings the terminal bell (BEL) or sends a desktop notification (OSC 9, or OSC 777
`notify`), its tab gets a yellow `◆` and a notice `◆ <tab> (<folder>): <message>  f12 shows it`
appears, also while the panel is hidden (the status bar then shows `◆ <tab>  f12`). `f12` opens
the session that has waited longest; viewing a tab clears its mark and notice. The text comes from
the program, so it is shown with control characters made visible, cut at 200 characters, behind the
tab name, and at most one notice per session per second. The terminal panel's tabs do not mark.

The agent has to send the signal: vr-ide reports itself to the tool as a plain `xterm-256color`
terminal, so a tool that only notifies inside terminals it recognises stays quiet. vr-ide does not
change the tools' configuration; set it yourself if you want the marks. Claude Code: the
`preferredNotifChannel` setting (`terminal_bell` rings BEL when it needs you; `auto` only notifies
in terminals it knows). Codex: the `[tui]` notification settings in `~/.codex/config.toml`
(`notification_method = "bel"` or `"osc9"`). Names change between tool versions; check the tool's
own documentation if the mark does not appear.

**AI changes.** While a session's program runs, vr-ide records which files in its folder change
(`M` modified, `A` created, `D` deleted; `±N` on the tab bar) — by any program except vr-ide's
own editor, so another program's edits in that folder during that time count as the agent's (the
list says so). `f6` lists them; `enter` shows a file as a read-only diff (earlier version against
the file now, with the file's syntax colours). `f5` (Keep) drops the record. `shift+f5` (Revert)
asks first, then writes the earlier version back byte for byte with its permission bits, or moves
a file the agent created to the trash. Both act on the version you were shown: when the file
changed again since then, nothing is kept or reverted and the diff reloads. Revert also refuses
when the file has unsaved edits in the editor, or when a folder now sits at the file's path. A
version Revert could neither keep in place nor prove to be its own is never deleted: the message
names the file it was kept in. The version Revert replaces is not deleted either: it goes to the
trash as `<name>.vr-ide-reverted-…` (one trash entry per Revert), so a program that still had the
file open and writes a moment later writes into that trash copy, not into nothing. Where there is
no trash for the folder, that version stays next to the file under that name and the notice says
where. On file systems without an atomic exchange of two files (NFS, sshfs and other FUSE mounts)
the replaced version gets a second name before it is replaced (a copy where there are no hard
links) and goes to the trash the same way; where neither is possible Revert is refused and the
file stays as it is. The trash works by path, so a file written to in the instant it is
moved there still goes to the trash; the notice then says the trash holds a version you were not
shown. `f5` / `shift+f5` act only in that list or on a diff tab; in a focused session they go to
the agent.

The earlier version is a copy taken when the session starts, only of files that were last written
before that moment and that the ignore rules (`.gitignore`) do not leave out. A file vr-ide first
saw after its change, one over 8 MiB, or one past the limits (256 MiB per session, 512 MiB for all
sessions of all running vr-ide windows, 5 000 files per list, 10 000 watched folders) is still
listed, marked `no earlier` / `too large` / `limit`: Keep only. The list says when it may be
incomplete: while the folder is still being scanned after the session started (a folder not
reached yet is not watched), when the file watcher lost events, and when the folder has more
files or folders than vr-ide follows (200 000 files). Two notices stay until you press `enter`
on them: `Incomplete: scan stopped early` when the program exited before the scan had been
everywhere (what it changed in the folders not reached is not listed), and `Incomplete: files
deleted during scan` when a folder's entries changed, or the folder itself went away, after the
session started and before the scan reached it (a file deleted in that time left no trace). A
file you save in vr-ide's editor and the agent
then rewrites at once is listed `no earlier`: the copy from before your save is not offered, so
Revert cannot undo your save. Copies live in `~/.local/state/vr-ide/ai/` (folder `0700`, files `0600`, also for
secret files such as `.env`) until Keep, Revert or the session's tab closes; what a crash leaves
is removed at the next start. `.git/`, the trash, vr-ide's state and config folders are never
recorded.

"Last written before the session started" is read from the file's change time (ctime), which the
file system sets and a program cannot set back. On a local disk that is this machine's clock. On
NFS and other network file systems it is the server's clock: if the server's clock runs behind
this machine's by more than a moment, a file the agent wrote right after it started can look
older than the session, and its content would be taken as the earlier version. Keep the clocks in
step (NTP) when you run agents in a network folder, or check a diff there before you trust Revert.

### SSH sessions

vr-ide opens SSH sessions with your system `ssh` (OpenSSH), so your `~/.ssh/config`, keys, agent
and known hosts apply as they do in a terminal.

- Open the command window (`F1`) and type `ssh` and a space (or `/ssh `; SSH: Connect to Host is not
  listed in the palette). The list shows the open sessions first, then recently used lines, then the `Host` names
  of `~/.ssh/config` and the files it includes (patterns such as `*` are left out). Type what you
  would type after `ssh ` in a terminal: `/ssh -i credentials/id_example root@app.example.vn`,
  `/ssh -p 2222 user@host`, `/ssh -J jump host`. The first row is what you typed; under the list
  the window shows `runs: ssh …`, the exact command with relative paths shown resolved. Enter
  starts the highlighted row.
- The line is split like a shell splits it, but no shell runs it: `'…'` keeps everything,
  `"…"` keeps everything but `\"`, `\\`, `` \` `` and `\$`, `\` keeps the next character, and
  `~` / `~/…` at the start of a word is your home folder. `$VAR`, backticks, `*`, `;`, `|` and
  redirections are ordinary characters. A line with an unclosed quote, a trailing `\`, a control
  character, more than 4 KiB or 128 words, an option ssh does not know or no valid destination is
  refused (the notice never repeats what you typed) and nothing is run. An old `user@host:port`
  still works and means `-p port user@host`.
- ssh runs on this machine, whichever place is active, in the local workspace folder of the active
  local file (else the first local folder, else your home folder; a file or folder of an SSH
  place never picks it), so relative paths
  such as `-i credentials/key`, `-F config` or `-o IdentityFile=…` resolve as in a terminal
  opened there; if that folder is gone nothing is started. ssh is found on the absolute entries
  of `PATH` only, and the session gets a `PATH` without empty or relative entries.
- The session starts in a new tab of the terminal panel, titled `ssh <destination>` (the host
  word ssh connects to, found with ssh's own option rules). Host-key questions, passwords and
  passphrases are asked by ssh and answered there. vr-ide does not read, store or log what you
  type into a terminal.
- When the login succeeded the tab takes the whole window: only the last row stays vr-ide's
  (`SSH <destination>` and `f11 exit`). Every key goes to the session except the keys a focused
  terminal keeps: `F11` (the IDE layout with the panel), ``ctrl+` `` (back to the editor; the session keeps running), `F1`, `ctrl+f7`,
  `ctrl+f8`, `ctrl+f9` (these three change the panel only in the IDE layout; in full screen they
  just say so). `shift+pageup` / `shift+pagedown` scroll back as in any terminal tab. Notices
  raised meanwhile wait for the IDE layout (the last row counts them) and are shown when it is
  back.
- To return to a session: click its tab in the terminal panel (dragging the tab moves it along
  the bar instead), or choose it in the ssh list. Several sessions can be open, one tab each (at
  most 16).
- When ssh ends (logout, a dropped connection, a failed login) the editor comes back and the tab
  shows `[process exited N]`; Enter there runs the same line again in the same folder. Quitting
  vr-ide or closing the tab of a live session asks first.
- Recently used lines (at most 20, recorded after a successful login, or after a clean exit when
  `ssh_fullscreen = false`) are kept with the folder they ran in, in
  `~/.local/state/vr-ide/ssh-recent`, readable by you only (a file others can write is ignored).
  A recent line chosen from the list (or put in the input from it and not edited) runs again in
  that folder, and the window shows `in <folder>`; the same line typed by hand runs in the
  workspace folder of the active file. A long row is cut in the middle so its first option
  and its destination stay visible. Choosing a row whose line makes ssh run a local program
  (`ProxyCommand`, `LocalCommand`, other `…Command`, `PKCS11Provider`, `SecurityKeyProvider`,
  `-I`, bundled or not) or read a config file of its own (`-F` other than `-F none`) only puts
  it in the input with a warning; Enter then runs it. No password or key is ever
  stored, but a remote command you typed is part of the line.

How the login is detected: vr-ide starts ssh as
`ssh -o ControlMaster=no -o PermitLocalCommand=yes -o LocalCommand=<prints a one-time marker>
<your words>`. ssh runs `LocalCommand` on your machine only after a successful login; the marker
is random per start and never shown, so nothing the remote side prints can fake it. vr-ide adds
nothing after your words and passes no other option: host-key checking and everything else stay
as you configured them. The session stays an ordinary panel tab (a notice says why) when

- your words set `LocalCommand`, `PermitLocalCommand` or connection sharing (`ControlMaster`,
  `ControlPath`, `ControlPersist`, `-M`, `-S`, `-O`), or use `-G`, `-V`, `-Q` or `-f` (vr-ide
  then adds none of its options, since ssh keeps the first value it is given),
- your ssh config sets a `LocalCommand` of its own for that host (vr-ide then adds none; it asks
  `ssh -G <your words>` in the same folder, at most 5 s),
- ssh reuses a shared connection (`ControlMaster` / `ControlPath`; such a session runs no
  `LocalCommand`), or
- `ssh_fullscreen = false` is set in `settings.toml` (ssh is then started without the two
  `LocalCommand` options).

The remote side can draw anything inside the session, including something that looks like
vr-ide. The last row (`SSH <target>`) is drawn by vr-ide and cannot be written by the session.

### Remote workspace over SSH

A vr-ide window can add the folders of a remote Linux server (x86_64 or aarch64) next to its
local folders and work on them like local ones: explorer, editing, terminals, AI sessions, search
and git all run on the server. It uses your system `ssh`, so `~/.ssh/config`, keys and known
hosts apply.

Connect with `ctrl+f1` (**SSH: Connect to Host…**), `/remote host`, or the **SSH: Connect to
Host…** entry on the welcome screen. Pick or type a host, answer ssh's questions once in the login
tab, then pick a folder of the server. The window stays local and gains a section `SSH: host` in
the explorer (a **place**) and a terminal tab on the server; one window can hold several servers.
The status row shows `SSH: host` while that place is the active one. Each place has its own
connection: if one drops, its tabs keep their text and vr-ide reconnects on its own, and
terminals and AI sessions on that server end and restart with Enter. The x of a section header
(or **SSH: Disconnect**) closes one place; **SSH: Forget Target…** (the section's right-click menu)
removes everything vr-ide keeps for a target and never touches `~/.ssh`; recovery copies that
another place on the same server may still use are kept and the question says so. `vr-ide --session`
brings the places back disconnected; Enter on a header reconnects.

What runs where: the editor and its screen run on your machine; files, terminals, AI tools
(`claude`, `codex`, found on the server), search and git of a place run on that server, with the
server's own logins. A path of one place never reaches another: same-named files in two places
are separate tabs, and copying between places is refused.

What is installed on the server: one static helper under `~/.vr-ide-server` (setting
`remote.install_dir`) and nothing else. It runs only while you are connected. Forget the target or
delete that folder to remove it. The helper comes with vr-ide or is downloaded once over HTTPS and
checked by sha256.

Full description, settings, security notes and what is not available yet:
[docs/remote.md](docs/remote.md).

### Git

In a git repository the gutter marks changed lines and the status bar shows the branch with
`↑n ↓n` against its upstream (see `docs/commands.md`). The welcome screen shows the branch too.
With `git_inline_blame = true` in `settings.toml` a dim `Author, 3 days ago • subject` follows the
cursor line once the cursor rests there. `shift+f2` (palette: "Toggle Blame Annotations") shows
or hides a blame column left of the line numbers: author and commit date (UTC) on the first line
of each run of lines from one commit, `Not committed yet` on lines not committed; it applies to
every editor tab for the session, in read and edit mode, follows your edits and is read again on
save. In a server place (SSH) the branch, `↑n ↓n`, gutter and blame come from the server's `git`
([docs/remote.md](docs/remote.md)). When the repository's `.git` lies outside the folder you
opened on the server (the folder is a sub-folder of the repository), vr-ide cannot watch it: one
notice says so, and the branch and marks refresh after your edits in vr-ide only, not when git
changes in a terminal. vr-ide only reads the repository: stage, commit, push,
pull and history are done with git in a terminal tab. Recovery copies that older builds wrote
under `~/.local/state/vr-ide/git-recovery` are no longer listed and can be deleted by hand.

### Disk Cleanup

vr-ide can list and remove what builds and tools leave on disk: Docker leftovers (dangling
images, build cache, stopped containers, tagged images), Cargo `target/` folders and registry,
`node_modules`, and the Gradle, Go, pip, npm, pnpm and Yarn caches.

- Open it with **Disk Cleanup…** in the command palette (`F1`) or the **Disk Cleanup** button on the
  welcome screen. It has no default key (bind `cleanup.open` in `keymap.toml`). It works on this
  machine only, never in an SSH window.
- It scans first and removes nothing until you confirm. Each category is `auto` (listed and
  checked), `ask` (listed, unchecked) or `off` in the `[cleanup]` table of `settings.toml`.
- Every row shows its age, its size (an estimate reads "up to …") and the exact command that
  removes it; a folder that must not go now (open in a window, changed in the last 24 hours, …) is
  shown `blocked` and cannot be checked.
- A total line under the list sums what every row that can be checked would free; while the scan
  runs, categories not measured yet read "measuring…".
- **Clean selected…** opens a confirm dialog that names every item you checked yourself, with
  **Cancel** selected. **Clean all** (`c`) takes every row that can be checked, after one dialog
  with their number and total size (**Remove all** / **Cancel**, Cancel selected); when some may
  hold data it also names them with their sizes and offers **Only the regenerable ones**. After a
  run each row and the total show what was really freed (measured, not the estimate, never more
  than the row's size). `s` (or **Stop**) ends the run at once. The run is low priority, slows down
  while the system is busy and pauses while you type.
- Every command is written to `~/.local/state/vr-ide/cleanup/log-YYYYMMDD.txt` before it runs,
  followed by its result.
- Quitting during a run: see [Quit guard](#quit-guard).

Categories, settings, keys and the log: [docs/cleanup.md](docs/cleanup.md) and
[docs/commands.md](docs/commands.md#disk-cleanup).

### Clipboard

In the window, copy and paste use the system clipboard. If the system clipboard is not available,
the text is kept inside vr-ide only and a notice says so.

In the terminal, copy and paste use the system clipboard when a display is reachable (`DISPLAY` or
`WAYLAND_DISPLAY`). Without one (a plain console, SSH), vr-ide copies with OSC 52 instead: the
terminal puts the text on its own computer's clipboard. Paste then returns the last text copied
inside vr-ide, because terminals rarely let programs read the clipboard; paste from other programs
with your terminal's own paste shortcut (bracketed paste is supported).

## Dev team

vr-ide includes a dev team: Claude Code agents (leader, developer, reviewer, QC, monitor) that
plan, build, review and test a feature in your project. Start it with `/team` (`/team @account` to pick the account;
the command palette does not list the Team commands; `/team board` opens the board, `/team monitor` the Monitor view). It needs the `claude`
tool. With the AI panel focused on a plain local claude session (not a team, no team tab running
in its folder, and `/team` naming no other account), Start Team makes no new tab: that session
becomes the team leader. vr-ide ends the run, waits for the session to be idle, restarts the same
tab on the same account and conversation (`--resume`) as a team run and types
`/ai-dev-team:dev-team` into it once its input box shows; a notice asks you to type it yourself if
it cannot be typed. Otherwise a new team tab opens as before. The team is the ai-dev-team Claude Code plugin: nothing is installed by you, vr-ide pulls it
from its repository (settings `team.plugin_repo` and `team.plugin_branch`), checks it and gives each
local `claude` session a read-only snapshot of it; a team run keeps the snapshot it started with,
and a newer commit applies to the next run. Offline, sessions keep the last snapshot; before the
first download an ordinary session starts without the plugin and the team does not start. A copy
of the plugin installed in your Claude account is turned off in the sessions vr-ide starts (vr-ide's
copy wins; the account's files are never changed). Sessions on an SSH server get no plugin. The
team works on every vr-ide AI account. Local windows only; the native part is Linux only. The
team's project state lives in `.ai-dev-team/`; a folder from an earlier vr-ide version is moved
there once when the team starts. In a project with a `.ai-dev-team/` folder vr-ide also runs
the team natively: the task board (JSON, rendered to markdown), scheduling, task worktrees and
gated fast-forward merges, heavy-command slots shared with `run-heavy.sh`, headless workers, a
team-wide account switch on a usage limit, and a Board tab and Agent tab (`Team: Show Board`,
`Team: Show Agent`). Without it, or in a second vr-ide on the same repo, the team works as
before. Details: [docs/team.md](docs/team.md).

The team monitor is vr-ide's own and is off until you switch it on with `/team monitor on` (`/team monitor off` switches it off)
(it needs the native team; local windows only, refused in an SSH window). Each switch shows a
notice, `Team monitor: ON (it scans while the team works)` or `Team monitor: OFF`, and while it is on the right end of the status
bar shows `Monitor ON` (`MON` in a narrow bar). While it is on, vr-ide
watches the run, decides itself when to scan (at most 4 scans an hour, never ahead of a waiting
review) and gives a read-only model one sanitized digest to judge. The model's findings are
checked by code; a run-fix reaches the team leader only as marked untrusted data, and one that
would rewrite history, delete, push, use the network or change settings is shown to you instead.
Rule changes it proposes (to the plugin's `skills/` and `agents/` Markdown) appear in **Team: Show
Monitor** as a diff vr-ide rendered itself. While the monitor is on, each accepted text change is
committed, checked and pushed to one pull request per team run on the plugin repository (never
to its branch, never forced; without push access the commits stay local with the `git push` /
`gh pr create` commands to run, see [docs/team.md](docs/team.md)), where you review and merge it; `r` there reverts it on the pull request, and `d`
keeps it as a user-level override the next team leader gets instead. A proposal that changes
code becomes a task on the board. `r` on a waiting proposal rejects it with a reason. vr-ide has
no away mode, so nothing answers or approves for you; hang-up mode belongs to the plugin, and
`/team hangs-up`
and `/team iam-back` only type the plugin's command into the active claude tab on this machine
(nothing is typed over a draft or a dialog). Details: [The team
monitor](docs/team.md#the-team-monitor).

## Window and terminal

vr-ide opens its own window (drawn by vr-ide itself, on X11 or Wayland) when all of these hold:
the build has the `window` feature (the default), `--tui` was not given, and a display is
reachable (`WAYLAND_DISPLAY` or `DISPLAY` set and not empty on Linux). Otherwise it runs in the
terminal it was started in: with `--tui`, over SSH or on a console without a display, or in a
`--no-default-features` build. If the window cannot be opened (the display refuses the
connection), vr-ide prints the reason on stderr and runs in the terminal instead.

```
vr-ide              # window when possible, terminal otherwise
vr-ide --tui        # always the terminal
vr-ide --tui <dir>  # --tui goes with any of the forms in Quick start
```

- **Closing the window** is the same as `ctrl+q`, with the same guard (see
  [Quit guard](#quit-guard)). A `SIGTERM` takes the same path, and so does `ctrl+c` in the shell
  that started the window (`SIGINT`): unsaved files ask first.
- **Started from a shell**, the window keeps that shell's foreground until it closes; add `&` to
  get the prompt back. Closing that terminal (`SIGHUP`) leaves the window open, so no work is lost
  when the terminal goes away.
- **Attention.** While the window is not focused, a bell or desktop notification from an embedded
  terminal or agent (see [Agent notifications](#agent-notifications)) asks the desktop for
  attention (a taskbar hint).
- **Keys.** Every chord the operating system delivers reaches vr-ide, so the limits of legacy
  terminals do not apply in the window; see [docs/keymap.md](docs/keymap.md). `super` (`cmd`)
  chords cannot be bound and are ignored: `super+c` never types `c`.
- **Vietnamese and other IME input** goes through the system input method (IBus, Fcitx, the
  compositor's own); the text being composed is shown at the cursor and the candidate list opens
  beside it. `esc` cancels a composition.
- **Font.** `font_family`, `font_size` and `line_height` in `settings.toml` (below) set the font
  of the window; the terminal frontend ignores them (the terminal's own font is used). Saving
  `settings.toml` applies them to a running window.
- **Clipboard.** Copy and paste use the system clipboard (there is no OSC 52 in the window); see
  [Clipboard](#clipboard).
- **Menu entry.** `vr-ide --install-desktop` writes a launcher that starts the window directly and
  carries `StartupWMClass=vr-ide`, so the desktop groups the window with it; see
  [Install](#install).

## Configuration

| File | Purpose |
|---|---|
| `~/.config/vr-ide/settings.toml` | Tab width, spaces vs tabs, theme (`synthwave` by default, `dracula` also paints its own colours; `dark` and `light` share a neutral terminal palette; the terminal and AI panels use the theme's own background, text and selection colours), hidden/ignored files in the explorer, highlight size limit, terminal scrollback (`scrollback`), panel height, position and width (`terminal_height_percent`, `terminal_position`, `terminal_width_percent`) and whether NUL reaches terminal programs in a terminal without the kitty protocol (`terminal_pass_nul`, off), whether a logged-in SSH session takes the whole window (`ssh_fullscreen`, on), and the inline git blame of the cursor line (`git_inline_blame`, off), whether the most recently installed vr-ide runs (`prefer_newest_install`, on; see [Which vr-ide runs](#which-vr-ide-runs)), the interface language (`language`, `"en"` or `"vi"`; `/lang en` or `/lang vi` switches it at once and writes it here), and, for the window only, the font (`font_family`, `font_size`, `line_height`, see below). Built-in values: `crates/vr-config/defaults/settings.toml` |
| `~/.config/vr-ide/keymap.toml` | Key overrides on top of the defaults; see [docs/keymap.md](docs/keymap.md) |
| `~/.config/vr-ide/languages.toml` | File patterns → language for syntax highlighting; see [Syntax highlighting](#syntax-highlighting). Built-in table: `crates/vr-config/defaults/languages.toml` |

These files are optional; a missing key keeps its default. A bad entry is reported in a startup notice
and the rest of the file still applies. Saving `settings.toml` or `keymap.toml` while vr-ide runs (`/config`,
`/keymap`, or any other editor) applies it at once: only the settings whose value in the file
changed, and the whole keymap. A file with an error then changes nothing (the old values stay) and
the error is shown. Example:

```toml
# ~/.config/vr-ide/settings.toml
tab_width = 2
insert_spaces = false
show_ignored = false
```

```toml
# ~/.config/vr-ide/keymap.toml
"f2" = "file.reload"                     # add a key (one key per binding)
"ctrl+q" = ""                            # remove a built-in binding
```

The key spelling, context tables (`[editor]`, `[explorer]`) and every command name are in
[docs/keymap.md](docs/keymap.md).

### Window font

Used by the window only (the terminal frontend draws with the terminal's font):

| Setting | Default | Meaning |
|---|---|---|
| `font_family` | `""` | Font family name, one line of at most 100 characters. Empty is the system monospace font |
| `font_size` | `11.0` | Size in points, 6 to 72 |
| `line_height` | `1.2` | Row height as a multiple of the font size (1.2 at 11 pt gives rows of about 18 px at scale 1), 1.0 to 2.0 |

```toml
# ~/.config/vr-ide/settings.toml
font_family = "JetBrains Mono"
font_size = 12.0
line_height = 1.3
```

A family that is not installed gives a warning and the system monospace font at the size you set.
A value outside its range is reported and the default stays. Changes apply to a running window
when the file is saved.

### Syntax highlighting

Files are coloured by their language with tree-sitter grammars compiled into the binary, in the
active theme's colours (keywords, strings, comments, functions, types, numbers, tags, attributes
and more). Colours do not depend on read or edit mode, and they stay under the selection and find
matches in synthwave and dracula (dark and light show plain text there, since the terminal's palette is unknown).

- Languages: PHP, Blade, Twig, JavaScript (and JSX), TypeScript, TSX, Vue, HTML, CSS, SCSS, Dart,
  Go, Python, Rust, JSON, YAML, TOML, Markdown, XML (and DTD). Embedded code is coloured in its own language:
  `<script>` / `<style>` in HTML and Vue, HTML around PHP, Markdown fenced code by its info string.
  Every language with its extensions, grammar source and licence: [docs/languages.md](docs/languages.md).
- A file with an unknown extension opens as plain text, with no notice.
- The parse runs in the background: a file shows plain on its first frame and gains colours when
  the parse lands; typing never waits for it.
- `max_highlight_bytes` in `settings.toml` (default 10 MiB): larger files open as plain text with a
  one-line notice. A parse that takes longer than 10 s also leaves the file plain, with a notice.
- `languages.toml` maps file names to languages. Each `[id]` table has `extensions` (without the
  dot; the longest match wins), `files` (exact names or `*` / `?` globs; they win over
  extensions), `aliases` (names used in embedded code) and `grammar` (defaults to the id). Your
  file overrides the built-in table field by field, and a new table adds a language that uses a
  compiled-in grammar. A language whose grammar is not in the build is named in a startup notice
  and its files open plain.

```toml
# ~/.config/vr-ide/languages.toml
[javascript]
extensions = ["js", "mjs", "cjs", "jsx", "es6"]   # also colour .es6 files as JavaScript

[php]
files = ["*.ctp"]                                  # CakePHP templates
```

Environment overrides:

- `VR_IDE_CONFIG_DIR`: replaces `~/.config/vr-ide` (the config folder, `XDG_CONFIG_HOME` is honoured otherwise).
- `VR_IDE_STATE_DIR`: replaces `~/.local/state/vr-ide` (state folder, `XDG_STATE_HOME` is honoured otherwise).

## Troubleshooting

- **A key does nothing.** Every default key works in the window; in `--tui` without the kitty
  protocol, `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i` cannot be sent (use the
  palette, `F1`). Your window manager or
  terminal may take one (rebind it in `keymap.toml`). If your own keymap binds a key the terminal
  cannot send, vr-ide shows a notice at start-up; use the palette (`F1`) or rebind it.
- **Typing does nothing and "Read mode: ctrl+i to edit" appears.** The tab is in read mode;
  press `ctrl+i` to edit (in `--tui` without the kitty protocol the hint reads "Read mode: f1 →
  Enter Edit Mode to edit": run that command from the palette). `space` followed by another key
  shows "space space: go to file" and does nothing else.
- **Backspace toggles hidden files.** Your terminal sends Backspace as `ctrl+h` (byte 0x08);
  GNOME Terminal sends 0x7f. Set the terminal's Backspace to send ASCII DEL (0x7f), or rebind
  `explorer.toggle_hidden` in `keymap.toml`.
- **`ctrl+[` does not outdent.** Terminals send it as `Esc`; use `shift+tab`.
- **Copy does not reach the clipboard over SSH.** vr-ide uses OSC 52 there, which your local
  terminal must allow (it is off by default in some, for example tmux needs `set -g set-clipboard
  on`). Inside vr-ide, paste still returns what you last copied in it.
- **A notice about leftover files.** After an interrupted or refused save or move, files named
  `.vr-ide-save-*.tmp`, `.vr-ide-conflict-*` or `.*.vr-tmp-*` may remain next to the original. vr-ide
  never deletes them because they can hold the only copy of someone's data: check them and remove
  them yourself.
- **I lost unsaved text after a crash.** See [Recovery](#recovery).
- **`vr-ide: path does not exist` / `usage: vr-ide [<dir>|<file>]`.** The argument must be an
  existing file or directory, and there can be only one.
- **`cargo: command not found`.** Add `~/.cargo/bin` to your `PATH` (see [Requirements](#requirements)).

## Recovery

If vr-ide panics, it restores the terminal and writes every unsaved buffer to
`~/.local/state/vr-ide/recovery/<timestamp>-<path>` (under `VR_IDE_STATE_DIR` when set). Choosing
Discard on a close or quit prompt also keeps a copy there. Recovery files
are never written into your project.

## Safety model

- Saves are atomic: the new content is written beside the file and renamed over it.
- vr-ide never overwrites a version somebody else wrote. If the file changed on disk after you
  opened it, the save stops and asks; overwriting is an explicit choice (`file.save_overwrite`).
  On Linux filesystems with atomic exchange (`renameat2(RENAME_EXCHANGE)`), a concurrent writer's
  version is never silently replaced or deleted. Elsewhere (non-Linux, some FUSE and network
  filesystems) a tiny window between the last check and the rename remains.
- If another program writes the file in the instant a save (or a project replace) is swapping it
  in, vr-ide puts the other version back or keeps it as `.vr-ide-conflict-*` next to the file, and
  the error names where. A save simply refused because the file changed earlier leaves no copy.
- Deleting in the explorer asks first and moves the item to the system trash.
- Explorer copy, move and rename never overwrite an existing item.
- The AI accounts folder (`~/.local/state/vr-ide/accounts/`, holding each account's login) is kept
  out of reach of the editor, even when a workspace folder contains vr-ide's state folder: it is
  not opened (by path, Go to File, a search result, the explorer, a link or session restore), not
  listed by the explorer or path completion, not walked by Go to File or project search, and not
  shown as a folder in the picker (`private folder: not listed`). The check is by path (links are
  resolved) and by the folder's identity on disk, so the folder reached through a second mount
  of a folder above it (a bind mount of the home folder, for example) is refused as well. Remote
  places are not affected.
- Links in terminals and AI sessions open only `http`, `https` and files under the workspace; a
  program cannot make a link open an address other than the one shown (see
  [Links](#links-in-terminal-and-ai-tabs)).

## Terminal notes

These apply when vr-ide runs in a terminal (`--tui`, no display, terminal-only build); the window
has no such limits.

- A terminal with the kitty keyboard protocol (kitty, WezTerm, foot, Ghostty, recent Alacritty and
  others) is not required: except for the four keys named next, the default keys are `ctrl` keys
  and `F` keys (alone, with `ctrl` or with `shift`), which any terminal can send.
- `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i` are defaults a terminal without it
  cannot send (it sends `ctrl+i` as `tab`); the startup notice lists them, and the palette runs the
  commands. A key you add that such a terminal cannot send is listed too; `F1` always opens the
  palette, from which every command can be run.

## Scope and roadmap

Built now:

- The editor core (undo/redo, selection, long lines, large files), tabs, file explorer, command
  palette, go to file, find and replace in the file and across the project, keymap and settings.
- Syntax highlighting with tree-sitter ([Syntax highlighting](#syntax-highlighting)).
- The terminal panel ([Terminal](#terminal)) and the AI panel with accounts, usage and
  notifications ([AI panel](#ai-panel)); links that open on `ctrl+click`
  ([Links](#links-in-terminal-and-ai-tabs)).
- Git: gutter, branch, inline blame and the blame column ([Git](#git)).
- SSH places: a remote workspace next to the local folders ([Remote workspace over SSH](#remote-workspace-over-ssh)).
- [Disk Cleanup](#disk-cleanup).
- The dev team and its monitor ([Dev team](#dev-team)).

Not yet:

- LSP (completion, hover, definition, references, diagnostics, rename, format, code actions).
  There is no language-server client; `languages.toml` only records the server name of a
  language.

## Benchmark

`scripts/bench-startup.sh [project-dir]` builds a release binary and prints time to first frame
(including pty setup) and max RSS for an empty project, then for a generated 200 KB Rust file (first
frame, RSS at the first frame, max RSS after the colours landed). A third case leaves the
empty project (welcome dashboard with its monitor) open for 4 s and reports max RSS.

Measured on a release build after M4 (syntax highlighting) with a 5 000-file project (50 folders x 100 files; the script takes any folder, this one is generated by hand), median of 5 runs:

| Metric | Result | Target |
|---|---|---|
| First frame | 23 ms | < 100 ms |
| Max RSS | 5 MB | < 60 MB |

Opening a single 100 MB text file (`vr-ide <file>`): first frame in 145 ms, max RSS 210 MB.

With syntax highlighting (M4), a generated 200 KB Rust file opened with `vr-ide <file>`: first frame
23 ms (the parse runs in the background), max RSS 6 MB at the first frame and 17-18 MB after the
colours landed. Release binary: 18.7 MiB stripped (the default), 22.5 MiB unstripped; the
grammars account for about 14.7 MB of it.

## License

vr-ide is released under the [MIT License](LICENSE), Copyright (c) 2026 Mai Vu.

The tree-sitter grammars for Blade, Twig and Vue are vendored under `crates/vr-syntax/vendor/` and
compiled into the binary; each is MIT licensed (Blade: Emran Mashhadi Ramezan, Twig: gbprod
(Gilles Roustan), Vue: Amaan Qureshi), as listed in `packaging/deb/copyright`.
