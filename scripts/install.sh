#!/usr/bin/env bash
# Installs vr-ide for the current user from this checkout. Never uses sudo and never installs
# system packages: when something is missing it prints the command for you to run.
#
#  1. builds the remote helper with scripts/build-server.sh when zig and cargo-zigbuild are
#     present (so the app built next carries the helper's sha256);
#  2. cargo install --locked --path crates/vr-ide --root <root>;
#  3. copies the helpers to <root>/share/vr-ide/server/<triple>/vr-server, where the app looks
#     for them. Without zig the app alone is installed and downloads the helper of its own
#     version on first connect (when this checkout carries a release manifest for it).
#
# Usage: scripts/install.sh [--root <dir>] [--no-login-window]
#   --root <dir>        install prefix (default: $CARGO_INSTALL_ROOT, else $CARGO_HOME, else ~/.cargo)
#   --no-login-window   build without the AI login window (no WebKitGTK / GTK needed)
set -euo pipefail
export LC_ALL=C

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
triples=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)

usage() {
  cat <<'EOF'
usage: scripts/install.sh [--root <dir>] [--no-login-window]
EOF
}

die() {
  printf 'install: %s\n' "$*" >&2
  exit 1
}

root="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}"
login_window=1
while [ $# -gt 0 ]; do
  case "$1" in
    --root)
      [ $# -ge 2 ] || {
        usage >&2
        exit 2
      }
      root="$2"
      shift 2
      ;;
    --no-login-window)
      login_window=0
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      exit 2
      ;;
  esac
done

if [ "$(id -u)" -eq 0 ]; then
  die "run this as your own user, not as root or with sudo: it installs into your home folder"
fi
case "$root" in
  /*) ;;
  *) root="$PWD/$root" ;;
esac

# Overrides meant for tests and packagers would make the app's hashes disagree with the helpers
# this script installs.
unset VR_SERVER_MANIFEST VR_SERVER_IGNORE_DIST VR_SERVER_DIST VR_SERVER_RELEASE_MANIFEST

command -v cargo >/dev/null 2>&1 ||
  die "cargo not found: install Rust with rustup (https://rustup.rs), open a new terminal, run this again"

features=()
if [ "$login_window" = 1 ]; then
  missing=()
  if command -v pkg-config >/dev/null 2>&1; then
    pkg-config --exists webkit2gtk-4.1 || missing+=(libwebkit2gtk-4.1-dev)
    pkg-config --exists gtk+-3.0 || missing+=(libgtk-3-dev)
  else
    missing+=(pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev)
  fi
  if [ ${#missing[@]} -gt 0 ]; then
    cat >&2 <<EOF
install: the AI login window needs system libraries that are not installed.
Install them yourself (Debian / Ubuntu), then run scripts/install.sh again:

  sudo apt install ${missing[*]}

Or install without the login window: scripts/install.sh --no-login-window
EOF
    exit 1
  fi
else
  features=(--no-default-features --features window)
fi

# The installed app must be able to get a helper: either it carries the hashes of the helpers
# copied beside it (dist/), or the release hashes of its version (VR_SERVER_IGNORE_DIST=1 makes
# crates/vr-remote/build.rs skip dist/). Dev hashes without their files would never download.
helpers=0
if command -v zig >/dev/null 2>&1 && command -v cargo-zigbuild >/dev/null 2>&1; then
  "$repo/scripts/build-server.sh"
  helpers=1
elif [ -f "$repo/dist/server/manifest.toml" ] &&
  "$repo/scripts/build-server.sh" --check >/dev/null 2>&1; then
  echo "install: zig or cargo-zigbuild not found: using the helpers already in dist/" \
    "(they pass scripts/build-server.sh --check)."
  helpers=1
else
  echo "install: zig or cargo-zigbuild not found and dist/ holds no matching helpers:" \
    "installing the app without a local helper (dist/ ignored)."
  export VR_SERVER_IGNORE_DIST=1
fi

cargo install --locked --path "$repo/crates/vr-ide" --root "$root" "${features[@]}"

share="$root/share/vr-ide/server"
if [ "$helpers" = 1 ]; then
  for t in "${triples[@]}"; do
    mkdir -p -- "$share/$t"
    cp -f -- "$repo/dist/server/$t/vr-server" "$share/$t/vr-server.tmp.$$"
    chmod 0644 -- "$share/$t/vr-server.tmp.$$"
    mv -f -- "$share/$t/vr-server.tmp.$$" "$share/$t/vr-server"
    echo "install: helper $t -> $share/$t/vr-server"
  done
else
  # A helper left by an earlier install would not match this app and would block every connect.
  for t in "${triples[@]}"; do
    if [ -f "$share/$t/vr-server" ]; then
      rm -f -- "$share/$t/vr-server"
      rmdir -- "$share/$t" 2>/dev/null || true
      echo "install: removed the old helper $share/$t/vr-server"
    fi
  done
  version="$(awk '/^\[workspace\.package\]/ { p = 1; next } /^\[/ { p = 0 }
    p && /^version = / { v = $3; gsub(/"/, "", v); print v; exit }' "$repo/Cargo.toml")"
  release_version="$(awk '/^version = / { v = $3; gsub(/"/, "", v); print v; exit }' \
    "$repo/crates/vr-remote/server-release.toml")"
  if [ -n "$version" ] && [ "$release_version" = "$version" ]; then
    echo "install: the app downloads the remote helper for v$version on first connect" \
      "(setting remote.helper_download)."
  else
    cat <<EOF
install: this checkout has no published helper for v$version, so remote connections need a local
build of it. Install the tools at user level, then run scripts/install.sh again:

  cargo install --locked cargo-zigbuild
  # zig: unpack a release from https://ziglang.org/download/ into ~/.local and put zig on PATH
EOF
  fi
fi

echo "install: vr-ide installed to $root/bin/vr-ide"
