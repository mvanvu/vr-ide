#!/usr/bin/env bash
# Contents and control-field test for the vr-ide Debian package.
#
# Usage: bash tests/deb/run.sh <path/to/vr-ide_<version>-1_amd64.deb> [--build-log <file>]
#
# Build the package first, from this checkout (zig + cargo-zigbuild + cargo-deb 3.8.0):
#   scripts/build-server.sh                          # dist/server: helpers + their manifest
#   cargo deb -p vr-ide --locked --output <dir> 2>&1 | tee <dir>/cargo-deb.log
#   bash tests/deb/run.sh <dir>/vr-ide_<version>-1_amd64.deb --build-log <dir>/cargo-deb.log
#
# It needs no root and no network: it reads the .deb with dpkg-deb and runs the
# maintainer scripts against a temp copy of the unpacked tree (DPKG_ROOT), with
# stubs in place of every tool that could reach the system or the network.
#
# packaging/get/vr-ide-install.sh (/usr/bin/vr-ide-update) comes from task PK2.
# While it is missing in the repo, the comparison with it is skipped and the
# result reads "PASS (pending: ...)"; VR_IDE_DEB_STRICT=1 (CI) makes that a failure.
#
#   VR_SERVER_DIST       where scripts/build-server.sh wrote dist/ (default <repo>/dist)
#   VR_IDE_DEB_KEEP=1    keep the temp dir (path printed at the end)
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
STRICT=${VR_IDE_DEB_STRICT:-0}
DIST=${VR_SERVER_DIST:-$REPO/dist}

PKG=vr-ide
REVISION=1
MAINTAINER="vr-ide project <https://github.com/mvanvu/vr-ide>"
TRIPLES=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
# Only these maintainer scripts exist; the package has nothing to do before
# install or on prerm.
SCRIPTS=(postinst postrm)
# Asset sources that task PK2 writes; everything else must already exist.
PK2_SOURCES=(packaging/get/vr-ide-install.sh)
# Window libraries the binary dlopens (winit, softbuffer), invisible to dpkg-shlibdeps.
WINDOW_DEPS=(libx11-6 libx11-xcb1 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0)
RECOMMENDS=(git openssh-client fonts-dejavu-core xdg-utils)

FAILS=0
PENDING=()

ok() { printf 'ok    %s\n' "$*"; }
bad() {
  printf 'FAIL  %s\n' "$*"
  FAILS=$((FAILS + 1))
}
check() { # check <description> <command...>
  local what=$1
  shift
  if "$@"; then ok "$what"; else bad "$what"; fi
}
die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}
usage() {
  sed -n '4,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

DEB=
BUILD_LOG=
while [ $# -gt 0 ]; do
  case $1 in
  --build-log)
    [ $# -ge 2 ] || usage
    BUILD_LOG=$2
    shift 2
    ;;
  -h | --help) usage ;;
  -*) usage ;;
  *)
    [ -z "$DEB" ] || usage
    DEB=$1
    shift
    ;;
  esac
done
[ -n "$DEB" ] || usage
[ -f "$DEB" ] || die "no such file: $DEB"
DEB=$(cd "$(dirname "$DEB")" && pwd -P)/$(basename "$DEB")
if [ -n "$BUILD_LOG" ]; then [ -f "$BUILD_LOG" ] || die "no such file: $BUILD_LOG"; fi

for tool in dpkg-deb cmp gpg od sha256sum; do
  command -v "$tool" >/dev/null || die "$tool not found"
done

TMP=$(mktemp -d "${TMPDIR:-/tmp}/vr-ide-deb-test.XXXXXX")
TMP=$(cd "$TMP" && pwd -P)
cleanup() {
  if [ "${VR_IDE_DEB_KEEP:-0}" = 1 ]; then
    echo "kept: $TMP"
  else
    rm -rf -- "$TMP"
  fi
}
trap cleanup EXIT

VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"$/\1/p' "$REPO/Cargo.toml")
[ -n "$VERSION" ] || die "no [workspace.package] version in Cargo.toml"
DEB_VERSION=$VERSION-$REVISION

for src in "${PK2_SOURCES[@]}"; do
  [ -e "$REPO/$src" ] && continue
  [ "$STRICT" = 1 ] && die "VR_IDE_DEB_STRICT=1 and $src (task PK2) is missing in the repo"
  PENDING+=("$src")
done
if [ ${#PENDING[@]} -ne 0 ]; then
  echo "=================================================================="
  echo "PENDING: not in the repo yet (task PK2): ${PENDING[*]}"
  echo "PENDING: the packaged copy is not compared with it."
  echo "=================================================================="
fi
echo "package: $DEB"

# cargo-deb only warns about a missing description, a missing asset glob match or
# two assets with the same target path (the first one silently wins).
if [ -n "$BUILD_LOG" ]; then
  no_build_warnings() { ! grep -i '^warning' "$BUILD_LOG"; }
  check "cargo deb printed no warnings ($BUILD_LOG)" no_build_warnings
fi

# ---------------------------------------------------------- control fields --

field() { dpkg-deb -f "$DEB" "$1"; }

check "file name is ${PKG}_${DEB_VERSION}_amd64.deb" \
  test "$(basename "$DEB")" = "${PKG}_${DEB_VERSION}_amd64.deb"
check "Package: $PKG" test "$(field Package)" = "$PKG"
check "Version: $DEB_VERSION (workspace version $VERSION)" test "$(field Version)" = "$DEB_VERSION"
check "Architecture: amd64" test "$(field Architecture)" = amd64
check "Maintainer is the project URL" test "$(field Maintainer)" = "$MAINTAINER"
# Output is captured before it is matched: with pipefail, `cmd | grep -q` can
# fail (or, negated, pass) at random when grep exits before cmd has written
# everything (SIGPIPE).
no_at_maintainer() {
  local m
  m=$(field Maintainer) && [[ $m != *@* ]]
}
check "Maintainer has no e-mail address" no_at_maintainer
check "Section: editors" test "$(field Section)" = editors
check "Priority: optional" test "$(field Priority)" = optional

names_of() { printf '%s\n' "$1" | tr ',|' '\n' | sed 's/^ *//; s/[ (].*//' | grep -v '^$' || true; }
DEPENDS=$(field Depends)
echo "      Depends: $DEPENDS"
DEP_NAMES=$(names_of "$DEPENDS")
has_dep() { grep -qx "$1" <<<"$DEP_NAMES"; }
for dep in libc6 "${WINDOW_DEPS[@]}"; do
  check "Depends lists $dep" has_dep "$dep"
done
RECOMMENDS_FIELD=$(field Recommends || true)
REC_NAMES=$(names_of "$RECOMMENDS_FIELD")
has_rec() { grep -qx "$1" <<<"$REC_NAMES"; }
for rec in "${RECOMMENDS[@]}"; do
  check "Recommends lists $rec" has_rec "$rec"
done

DESCRIPTION=$(field Description)
summary_ok() { [[ ${DESCRIPTION%%$'\n'*} == *IDE* ]]; }
extended_ok() {
  [ "$(printf "%s\n" "$DESCRIPTION" | wc -l)" -gt 1 ] &&
    grep -q "apt upgrade" <<<"$DESCRIPTION"
}
check "Description summary names the IDE" summary_ok
check "Description has an extended part naming apt upgrade" extended_ok

# ---------------------------------------------------------------- contents --

DOCS=()
for f in "$REPO"/docs/*.md; do DOCS+=("$(basename "$f")"); done
EXPECTED="$TMP/expected"
{
  echo "-rwxr-xr-x 0/0 ./usr/bin/vr-ide"
  echo "-rwxr-xr-x 0/0 ./usr/bin/vr-ide-update"
  for t in "${TRIPLES[@]}"; do echo "-rw-r--r-- 0/0 ./usr/share/vr-ide/server/$t/vr-server"; done
  echo "-rw-r--r-- 0/0 ./usr/share/applications/vr-ide.desktop"
  echo "-rw-r--r-- 0/0 ./usr/share/icons/hicolor/scalable/apps/vr-ide.svg"
  echo "-rw-r--r-- 0/0 ./usr/share/vr-ide/vr-ide.sources"
  echo "-rw-r--r-- 0/0 ./usr/share/keyrings/vr-ide.gpg"
  for f in README.md copyright; do echo "-rw-r--r-- 0/0 ./usr/share/doc/vr-ide/$f"; done
  for f in "${DOCS[@]}"; do echo "-rw-r--r-- 0/0 ./usr/share/doc/vr-ide/docs/$f"; done
} | sort >"$EXPECTED"
# cargo-deb writes numeric owners (0/0); a tar with names says root/root. Same owner.
CONTENTS=$(dpkg-deb -c "$DEB" | awk '{ if ($2 == "root/root") $2 = "0/0"; print }')
awk '$1 !~ /^d/ { print $1, $2, $6 }' <<<"$CONTENTS" | sort >"$TMP/actual"
if diff -u "$EXPECTED" "$TMP/actual" >"$TMP/contents.diff"; then
  ok "dpkg-deb -c: exactly the expected files, modes and owners (0/0 = root)"
else
  bad "dpkg-deb -c differs from the expected file list:"
  sed 's/^/      /' "$TMP/contents.diff"
fi
dirs_root_owned() { [ -z "$(awk '$1 ~ /^d/ && $2 != "0/0"' <<<"$CONTENTS")" ]; }
check "dpkg-deb -c: every directory is owned by 0/0 (root)" dirs_root_owned
no_etc() { [ -z "$(awk '$6 ~ /^\.\/etc\// { print $6 }' <<<"$CONTENTS")" ]; }
check "package ships nothing under /etc (the apt source is written by postinst)" no_etc
no_service() {
  [ -z "$(awk '$6 ~ /systemd|init\.d|init\/|xdg\/autostart|cron/ { print $6 }' <<<"$CONTENTS")" ]
}
check "package installs no service (no systemd unit, init script, autostart or cron file)" no_service

X="$TMP/x"
dpkg-deb -x "$DEB" "$X"

same() { # same <packaged path> <repo-relative source>
  local p
  for p in "${PENDING[@]}"; do
    if [ "$p" = "$2" ]; then
      printf 'skip  %s matches %s (PENDING: task PK2 has not written it yet)\n' "$1" "$2"
      return 0
    fi
  done
  check "$1 matches $2" cmp -s -- "$X/$1" "$REPO/$2"
}

elf_machine() { # elf_machine <file>: e_machine of a 64-bit little-endian ELF, else nothing
  [ "$(od -An -tx1 -N6 "$1" | tr -d " ")" = 7f454c460201 ] || return 0
  od -An -tx1 -j18 -N2 "$1" | tr -d " "
}
check "usr/bin/vr-ide is an x86-64 ELF executable" test "$(elf_machine "$X/usr/bin/vr-ide")" = 3e00
same usr/bin/vr-ide-update packaging/get/vr-ide-install.sh
same usr/share/applications/vr-ide.desktop packaging/deb/vr-ide.desktop
same usr/share/icons/hicolor/scalable/apps/vr-ide.svg assets/vr-ide.svg
same usr/share/vr-ide/vr-ide.sources packaging/deb/vr-ide.sources
same usr/share/keyrings/vr-ide.gpg packaging/deb/vr-ide.gpg
same usr/share/doc/vr-ide/README.md README.md
same usr/share/doc/vr-ide/copyright packaging/deb/copyright
for f in "${DOCS[@]}"; do same "usr/share/doc/vr-ide/docs/$f" "docs/$f"; done

# ---------------------------------------------------------- remote helpers --

# The binary accepts a packaged helper only when its bytes match the sha256
# compiled in from dist/server/manifest.toml (crates/vr-remote/build.rs); any
# other helper refuses every remote connect. So each packaged helper's sha256
# must appear, as raw bytes, in /usr/bin/vr-ide.
od -An -v -tx1 "$X/usr/bin/vr-ide" | tr -d ' \n' >"$TMP/vr-ide.hex"
hash_compiled_in() { # hash_compiled_in <helper>
  local h
  h=$(sha256sum -- "$1" | cut -d' ' -f1)
  # Byte-aligned match only: an odd offset in the hex text is half a byte.
  grep -ob -- "$h" "$TMP/vr-ide.hex" | cut -d: -f1 | awk '$1 % 2 == 0 { f = 1 } END { exit !f }'
}
static_stripped() { "$REPO/scripts/build-server.sh" --check-binary "$1" >/dev/null 2>&1; }
for t in "${TRIPLES[@]}"; do
  helper="$X/usr/share/vr-ide/server/$t/vr-server"
  case $t in
  x86_64-*) machine=3e00 ;;
  aarch64-*) machine=b700 ;;
  esac
  check "helper $t is a 64-bit ELF for its architecture" test "$(elf_machine "$helper")" = "$machine"
  check "helper $t is static and stripped (scripts/build-server.sh --check-binary)" \
    static_stripped "$helper"
  check "helper $t: its sha256 is compiled into usr/bin/vr-ide" hash_compiled_in "$helper"
  if [ -f "$DIST/server/manifest.toml" ]; then
    check "helper $t matches $DIST/server/$t/vr-server" cmp -s -- "$helper" "$DIST/server/$t/vr-server"
  else
    printf 'skip  helper %s matches dist/ (no %s/server/manifest.toml here)\n' "$t" "$DIST"
  fi
done

# ----------------------------------------------------------- desktop entry --

DESKTOP="$X/usr/share/applications/vr-ide.desktop"
if command -v desktop-file-validate >/dev/null; then
  check "desktop-file-validate accepts the menu entry" desktop-file-validate "$DESKTOP"
fi
check "menu entry starts /usr/bin/vr-ide --session in its own window" \
  grep -qx 'Exec="/usr/bin/vr-ide" --session' "$DESKTOP"
check "menu entry: Terminal=false" grep -qx 'Terminal=false' "$DESKTOP"
no_marker() { ! grep -q '^X-VrIde-Generated=' "$DESKTOP"; }
check "menu entry has no per-user marker (vr-ide --uninstall-desktop never touches it)" no_marker
# The packaged entry must not drift from what the packaged binary writes itself:
# `vr-ide --install-desktop`, run on the unpacked copy, with its path and the
# marker line taken out. Runs only where the x86-64 binary can run.
if [ "$(uname -m)" = x86_64 ]; then
  mkdir -p "$TMP/desk-home" "$TMP/desk-data" "$TMP/desk-path"
  entry_matches_binary() {
    local gen="$TMP/desk-data/applications/vr-ide.desktop"
    env -i HOME="$TMP/desk-home" XDG_DATA_HOME="$TMP/desk-data" PATH="$TMP/desk-path" \
      "$X/usr/bin/vr-ide" --install-desktop >"$TMP/desk.out" 2>&1 || return 1
    sed "s|$X/usr/bin/vr-ide|/usr/bin/vr-ide|g; /^X-VrIde-Generated=true\$/d" "$gen" |
      cmp -s - "$DESKTOP" &&
      cmp -s "$TMP/desk-data/icons/hicolor/scalable/apps/vr-ide.svg" \
        "$X/usr/share/icons/hicolor/scalable/apps/vr-ide.svg"
  }
  check "menu entry and icon equal what 'vr-ide --install-desktop' writes (path, marker aside)" \
    entry_matches_binary
else
  echo "skip  menu entry equals what 'vr-ide --install-desktop' writes (needs an x86-64 host)"
fi

# ------------------------------------------------- apt source and keyring --

RELEASE_FPR=2C30E91F97E5A566BEFF373736C30B9165329B85
KEYRING="$X/usr/share/keyrings/vr-ide.gpg"
mkdir -m 700 "$TMP/gnupg"
gpg_() { gpg --homedir "$TMP/gnupg" --batch "$@" 2>/dev/null; }
keyring_is_asc() { gpg_ --dearmor <"$REPO/packaging/apt/vr-ide.asc" | cmp -s - "$KEYRING"; }
check "keyring is packaging/apt/vr-ide.asc dearmored (to refresh it: gpg --dearmor <packaging/apt/vr-ide.asc >packaging/deb/vr-ide.gpg)" \
  keyring_is_asc
keyring_fprs() { gpg_ --show-keys --with-colons "$KEYRING" | awk -F: '/^pub/ { p = 1; next } p && /^fpr/ { print $10; p = 0 }'; }
check "keyring holds one key, the release key $RELEASE_FPR" test "$(keyring_fprs)" = "$RELEASE_FPR"
keyring_binary() {
  local packets
  packets=$(gpg_ --list-packets "$KEYRING") || return 1
  ! grep -q -- '-----BEGIN' "$KEYRING" && grep -q 'public key packet' <<<"$packets" &&
    ! grep -q 'secret key packet' <<<"$packets"
}
check "keyring is binary (not armored) and holds no secret key" keyring_binary
SOURCES_FILE="$X/usr/share/vr-ide/vr-ide.sources"
sources_fields() { grep -v '^#' "$SOURCES_FILE"; }
EXPECTED_SOURCES='Types: deb
URIs: https://github.com/mvanvu/vr-ide/releases/latest/download/
Suites: ./
Architectures: amd64
Signed-By: /usr/share/keyrings/vr-ide.gpg'
check "apt source: deb822, flat repo at releases/latest/download, Signed-By the packaged keyring only" \
  test "$(sources_fields)" = "$EXPECTED_SOURCES"

COPYRIGHT="$X/usr/share/doc/vr-ide/copyright"
check "copyright is machine-readable (DEP-5)" \
  grep -qx 'Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/' "$COPYRIGHT"
check "copyright states License: MIT for Files: *" \
  grep -qzP 'Files: \*\nCopyright: [^\n]+\nLicense: MIT\n' "$COPYRIGHT"
check "copyright carries the MIT permission text" grep -q '^ Permission is hereby granted, free of charge' "$COPYRIGHT"
# Every grammar vendored into the binary needs its own stanza.
for d in "$REPO"/crates/vr-syntax/vendor/*/; do
  d=$(basename "$d")
  check "copyright has a stanza for the vendored grammar $d" \
    grep -qx "Files: crates/vr-syntax/vendor/$d/\*" "$COPYRIGHT"
done
no_at_copyright() { ! grep -q @ "$COPYRIGHT"; }
check "copyright has no e-mail address" no_at_copyright

# -------------------------------------------------------- maintainer scripts --

CTL="$TMP/control"
dpkg-deb -e "$DEB" "$CTL"
for s in "${SCRIPTS[@]}"; do
  check "control has executable $s" test -x "$CTL/$s"
  same_script() { cmp -s -- "$CTL/$s" "$REPO/packaging/deb/$s"; }
  check "$s matches packaging/deb/$s" same_script
  check "$s parses with sh -n" sh -n "$CTL/$s"
  check "$s stops on the first error (set -e)" grep -qx 'set -e' "$CTL/$s"
done
for s in preinst prerm config templates triggers; do
  check "control has no $s" test ! -e "$CTL/$s"
done
# The PATH stubs below see only tools looked up through PATH; this also catches
# an absolute path (/usr/bin/curl) or a command in a branch the runs never take.
# Quoted text (the messages) and comments are taken out first.
NET_RE='(^|[^a-z-])(curl|wget|apt(-get|-key)?|gpg|gpgv|systemctl|service|invoke-rc\.d|update-rc\.d|deb-systemd-(helper|invoke)|ssh|nc)([^a-z-]|$)'
code_of() { sed -e 's/"[^"]*"//g' -e "s/'[^']*'//g" -e 's/^[[:space:]]*#.*//' -e 's/[[:space:]]#.*//' "$1"; }
for s in "${SCRIPTS[@]}"; do
  no_net_words() {
    local hits
    hits=$(code_of "$CTL/$s" | grep -nE "$NET_RE" || true)
    [ -z "$hits" ] || {
      printf '      %s\n' "$hits"
      return 1
    }
  }
  check "$s names no network, service or package tool outside comments and messages" no_net_words
done
# The apt source is replaced on upgrade only while it equals a template this
# package shipped, so the packaged template must be in postinst's list.
SOURCES_SUM=$(sha256sum <"$X/usr/share/vr-ide/vr-ide.sources" | cut -d' ' -f1)
check "postinst lists the packaged apt source's sha256 as shipped" grep -qx "$SOURCES_SUM" "$CTL/postinst"
if command -v shellcheck >/dev/null; then
  check "shellcheck maintainer scripts" shellcheck "${SCRIPTS[@]/#/$CTL/}"
fi
no_conffiles() { [ ! -s "$CTL/conffiles" ]; }
check "control has no conffiles" no_conffiles

# Run every script with every dpkg action under env -i, an empty HOME and stubs
# that log any call to a tool that could reach the network, a service manager,
# a user session or the package manager.
STUBS="$TMP/stubs"
CALLS="$TMP/calls.log"
mkdir -p "$STUBS" "$TMP/home"
: >"$CALLS"
for t in curl wget gpg gpgv apt apt-get apt-key apt-config dpkg ssh git nc systemctl service \
  invoke-rc.d update-rc.d deb-systemd-helper deb-systemd-invoke loginctl su runuser sudo \
  pkill killall update-desktop-database gtk-update-icon-cache vr-ide vr-ide-update; do
  printf '#!/bin/sh\necho "%s $*" >>"%s"\nexit 1\n' "$t" "$CALLS" >"$STUBS/$t"
  chmod 755 "$STUBS/$t"
done
# DPKG_ROOT is a copy of the unpacked package, so the scripts' system files land
# there and never in this machine's /etc.
ROOT="$TMP/root"
new_root() { rm -rf -- "$ROOT" && cp -a "$X" "$ROOT" && mkdir -p "$ROOT/etc/apt/sources.list.d"; }
new_root
run_script() { # run_script <script> <args...>; output in $TMP/script.out
  env -i HOME="$TMP/home" PATH="$STUBS:/usr/bin:/bin" DPKG_MAINTSCRIPT_PACKAGE=$PKG DPKG_ROOT="$ROOT" \
    sh "$CTL/$1" "${@:2}" >"$TMP/script.out" 2>&1
}
for action in "postinst configure" "postinst configure $DEB_VERSION" \
  "postinst abort-upgrade $DEB_VERSION" "postinst abort-remove" "postrm remove" "postrm purge" \
  "postrm upgrade $DEB_VERSION" "postrm failed-upgrade $DEB_VERSION" "postrm abort-install" \
  "postrm abort-upgrade $DEB_VERSION" "postrm disappear"; do
  # shellcheck disable=SC2086 # the action string is split on purpose
  check "$action exits 0" run_script $action
  case $action in
  "postrm purge")
    # shellcheck disable=SC2088 # a literal ~ in the message, not a path
    for left in "~/.config/vr-ide" "~/.local/state/vr-ide" "~/.cache/vr-ide" "--install-desktop"; do
      check "$action names the kept per-user files: $left" grep -qF -- "$left" "$TMP/script.out"
    done
    ;;
  "postrm upgrade"* | "postrm remove" | "postinst abort-"*)
    check "$action prints nothing" test ! -s "$TMP/script.out"
    ;;
  esac
done
check "maintainer scripts call no network, service, session or package tool" test ! -s "$CALLS"
[ -s "$CALLS" ] && sed 's/^/      /' "$CALLS"
check "maintainer scripts leave HOME untouched" test -z "$(ls -A "$TMP/home")"

# The apt source over the package's life (postinst writes, postrm removes).
APT_SOURCE="$ROOT/etc/apt/sources.list.d/vr-ide.sources"
source_is_packaged() {
  cmp -s "$APT_SOURCE" "$SOURCES_FILE" && [ "$(stat -c '%a %u' "$APT_SOURCE")" = "644 $(id -u)" ] &&
    [ ! -e "$APT_SOURCE.dpkg-new" ]
}
etc_files() { find "$ROOT/etc" -type f -o -type l | sort; }
new_root
check "install: postinst configure exits 0" run_script postinst configure
check "install: postinst writes /etc/apt/sources.list.d/vr-ide.sources (packaged copy, 0644)" source_is_packaged
check "install: postinst says apt upgrade installs new releases" \
  grep -qF "'sudo apt update && sudo apt upgrade' installs new releases" "$TMP/script.out"
check "install: postinst points users with an old menu entry to --uninstall-desktop" \
  grep -qF "'vr-ide --uninstall-desktop'" "$TMP/script.out"
nothing_else_in_etc() { [ "$(etc_files)" = "$APT_SOURCE" ]; }
check "install: postinst writes nothing else under /etc" nothing_else_in_etc
etc_snapshot() { find "$ROOT/etc" -printf '%p %m %s\n' | sort; }
etc_snapshot >"$TMP/etc.before"
cp "$APT_SOURCE" "$TMP/source.before"
idempotent() {
  run_script postinst configure && etc_snapshot | cmp -s - "$TMP/etc.before" &&
    cmp -s "$APT_SOURCE" "$TMP/source.before"
}
check "idempotent: postinst configure again exits 0 and changes nothing under /etc" idempotent
upgrade_runs() {
  run_script postrm upgrade "$DEB_VERSION" && run_script postinst configure "$DEB_VERSION"
}
check "upgrade: postrm upgrade, postinst configure exit 0" upgrade_runs
check "upgrade: the source is still the packaged one" source_is_packaged
check "upgrade: postinst asks to restart open vr-ide windows" \
  grep -qF "Restart vr-ide windows that are open" "$TMP/script.out"
no_install_note() { ! grep -qF -- "--uninstall-desktop" "$TMP/script.out"; }
check "upgrade: postinst does not repeat the first-install note" no_install_note
printf 'Enabled: no\n' >>"$APT_SOURCE"
cp "$APT_SOURCE" "$TMP/edited.sources"
check "upgrade over an edited source: postinst configure exits 0" run_script postinst configure "$DEB_VERSION"
check "upgrade over an edited source: the edit is kept" cmp -s "$APT_SOURCE" "$TMP/edited.sources"
check "upgrade over an edited source: postinst says so" grep -q "kept your /etc/apt/sources.list.d/vr-ide.sources" "$TMP/script.out"
# An unedited source from an older release is replaced by the new template. The
# list holds one sum today, so a copy of postinst gets the sum of a made-up
# older template added to it; everything else is the packaged script.
new_root
STALE="$TMP/stale.sources"
sed 's|releases/latest/download/|releases/download/v0.0.1/|' "$SOURCES_FILE" >"$STALE"
STALE_SUM=$(sha256sum <"$STALE" | cut -d' ' -f1)
sed "/^SHIPPED_SHA256=\"\$/a $STALE_SUM" "$CTL/postinst" >"$CTL/postinst-stale"
stale_listed() { grep -qx "$STALE_SUM" "$CTL/postinst-stale" && ! cmp -s "$STALE" "$SOURCES_FILE"; }
check "stale template: test copy of postinst lists the older template" stale_listed
cp "$STALE" "$APT_SOURCE"
check "upgrade over a stale shipped template: postinst configure exits 0" \
  run_script postinst-stale configure "$DEB_VERSION"
check "upgrade over a stale shipped template: replaced by the packaged one (0644, no .dpkg-new left)" \
  source_is_packaged
check "upgrade over a stale shipped template: postinst says so" \
  grep -qF "updated /etc/apt/sources.list.d/vr-ide.sources" "$TMP/script.out"
cp "$STALE" "$APT_SOURCE"
printf 'Enabled: no\n' >>"$APT_SOURCE"
cp "$APT_SOURCE" "$TMP/edited-stale.sources"
check "upgrade over an edited older template: postinst configure exits 0" \
  run_script postinst-stale configure "$DEB_VERSION"
check "upgrade over an edited older template: the edit is kept" cmp -s "$APT_SOURCE" "$TMP/edited-stale.sources"
rm -f "$APT_SOURCE"
ln -s "$STALE" "$APT_SOURCE"
stale_link_kept() {
  run_script postinst-stale configure "$DEB_VERSION" && [ "$(readlink "$APT_SOURCE")" = "$STALE" ]
}
check "upgrade over a symlink to a shipped template: the symlink is left in place" stale_link_kept
rm -f "$CTL/postinst-stale"
new_root
check "install again: postinst configure exits 0" run_script postinst configure
printf 'Enabled: no\n' >>"$APT_SOURCE"
runs_then() { # runs_then <test expression...> -- <script> <args...>: script exits 0, then test holds
  local t=()
  while [ "$1" != -- ]; do
    t+=("$1")
    shift
  done
  shift
  run_script "$@" && test "${t[@]}"
}
check "remove: postrm remove deletes the source, even an edited one" runs_then ! -e "$APT_SOURCE" -- postrm remove
check "remove again: postrm remove exits 0" run_script postrm remove
check "purge after remove: postrm purge exits 0" run_script postrm purge
new_root
check "purge: postinst configure exits 0" run_script postinst configure
check "purge: postrm purge deletes the source" runs_then ! -e "$APT_SOURCE" -- postrm purge
new_root
check "leftover .dpkg-new: postinst configure exits 0" run_script postinst configure
printf 'partial\n' >"$APT_SOURCE.dpkg-new"
check "remove: postrm remove also deletes a leftover .dpkg-new" \
  runs_then ! -e "$APT_SOURCE.dpkg-new" -- postrm remove
new_root
ln -s /nonexistent "$APT_SOURCE"
symlink_kept() { run_script postinst configure && [ "$(readlink "$APT_SOURCE")" = /nonexistent ]; }
check "postinst leaves an existing symlink in place" symlink_kept
# A planted vr-ide.sources.dpkg-new symlink must not make postinst write through
# it (CWE-59).
new_root
printf 'victim\n' >"$TMP/victim"
ln -s "$TMP/victim" "$APT_SOURCE.dpkg-new"
check "postinst over a planted .dpkg-new symlink exits 0" run_script postinst configure
check "  ... writes nothing through the symlink" test "$(cat "$TMP/victim")" = victim
check "  ... and still writes the packaged source" source_is_packaged

# ------------------------------------------------------------------ result --

echo
if [ "$FAILS" -ne 0 ]; then
  echo "FAIL: $FAILS check(s) failed"
  exit 1
fi
if [ ${#PENDING[@]} -ne 0 ]; then
  echo "PASS (pending: ${PENDING[*]} from task PK2 not compared)"
else
  echo "PASS"
fi
