#!/usr/bin/env bash
# Installs vr-ide for the current user from this checkout, with the remote helpers it uploads to
# SSH servers. Never uses sudo and never installs system packages: when something is missing it
# prints the command for you to run.
#
#  1. gets the remote helpers (vr-server for x86_64 and aarch64), before the long app build:
#     - by default the prebuilt helpers of this version's GitHub release, pinned by
#       crates/vr-remote/server-release.toml (sha256 + size). A copy in dist/server/ that
#       matches the pins is used as is. Otherwise the release's .deb (named in its
#       SHA256SUMS, and checked against it) is downloaded over HTTPS into a private temp
#       folder and each helper is read out of it (dpkg-deb, or ar + tar: nothing is
#       installed); a helper the .deb does not carry is taken from the release asset
#       vr-server-<triple>. Each helper is kept only when its size and sha256 equal the pins;
#       any mismatch or failed download stops the script before anything is installed. A
#       triple the release carries nowhere is skipped with a warning. No zig, cargo-zigbuild
#       or musl target is needed (D34: those are for maintainers only);
#     - with --build-helpers, or when this version has no published helpers and zig and
#       cargo-zigbuild are on PATH (a maintainer), scripts/build-server.sh builds them;
#     - when this version has no published helpers, a dist/ that passes
#       scripts/build-server.sh --check is used as is;
#  2. cargo install --locked --path crates/vr-ide --root <root>, so the app carries the hashes
#     of exactly these helpers;
#  3. copies the helpers to <root>/share/vr-ide/server/<triple>/vr-server, where the app looks
#     for them first;
#  4. points the app menu at the new binary when another one shadows it: when the vr-ide.desktop
#     entry the menu uses (the user's in $XDG_DATA_HOME/applications, else the first one in
#     $XDG_DATA_DIRS, e.g. /usr/share/applications from the .deb) starts a different vr-ide, the
#     new binary's own --install-desktop writes the user entry, which wins over the system one.
#     It then names every running vr-ide of this user that is not the new build: those must be
#     quit and started again (IDE: Reload restarts the same old binary).
#
# Usage: scripts/install.sh [--root <dir>] [--build-helpers | --without-helpers] [--no-desktop]
#   --root <dir>        install prefix (default: $CARGO_INSTALL_ROOT, else $CARGO_HOME, else ~/.cargo)
#   --build-helpers     build the helpers with scripts/build-server.sh (needs zig, cargo-zigbuild
#                       and the musl targets: maintainers)
#   --without-helpers   install the app alone; it then downloads the helper on the first SSH
#                       connect (released versions only)
#   --no-desktop        leave the app menu entry as it is (step 4)
set -euo pipefail
export LC_ALL=C

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
triples=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
# The same base the app downloads from (crates/vr-remote/src/fetch.rs RELEASE_BASE).
release_base=https://github.com/mvanvu/vr-ide/releases/download

usage() {
  cat <<'EOF'
usage: scripts/install.sh [--root <dir>] [--build-helpers | --without-helpers] [--no-desktop]
  --root <dir>       install prefix (default: $CARGO_INSTALL_ROOT, else $CARGO_HOME, else ~/.cargo)
  --build-helpers    build the remote helpers locally (needs zig and cargo-zigbuild: maintainers)
  --without-helpers  install the app alone (no remote helpers beside it)
  --no-desktop       leave the app menu entry as it is, even when it starts another vr-ide
EOF
}

die() {
  printf 'install: %s\n' "$*" >&2
  exit 1
}

root="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}"
want=auto
desktop=1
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
    --build-helpers | --without-helpers)
      if [ "$want" != auto ] && [ "$want" != "${1#--}" ]; then
        usage >&2
        exit 2
      fi
      want="${1#--}"
      shift
      ;;
    --no-desktop)
      desktop=0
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

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -- "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -- "$1" | cut -d' ' -f1
  else
    die "neither sha256sum nor shasum found: cannot check the helpers"
  fi
}

size_of() {
  wc -c <"$1" | tr -d ' '
}

# Empty unless <file> is a regular file of exactly <size> bytes with sha256 <sha>; otherwise
# prints why.
mismatch() { # mismatch <file> <sha> <size>
  if [ ! -f "$1" ]; then
    echo "missing"
  elif [ "$(size_of "$1")" != "$3" ]; then
    echo "size $(size_of "$1"), pinned $3"
  elif [ "$(sha256_of "$1")" != "$2" ]; then
    echo "sha256 $(sha256_of "$1"), pinned $2"
  fi
}

version="$(awk '/^\[workspace\.package\]/ { p = 1; next } /^\[/ { p = 0 }
  p && /^version = / { v = $3; gsub(/"/, "", v); print v; exit }' "$repo/Cargo.toml")"
[ -n "$version" ] || die "no [workspace.package] version in $repo/Cargo.toml"
pins_file="$repo/crates/vr-remote/server-release.toml"
release_version=""
[ -f "$pins_file" ] &&
  release_version="$(awk '/^version = / { v = $3; gsub(/"/, "", v); print v; exit }' "$pins_file")"

# "<triple> <sha256> <size>" per [[build]] of server-release.toml, each checked: both triples
# exactly once, 64 lowercase hex digits, a positive size. Any doubt fails closed.
declare -A pin_sha=() pin_size=()
read_pins() {
  local entries t entry count h s
  entries="$(awk '
    /^\[\[build\]\]/ { if (n) print t, h, s; n = 1; t = h = s = "-"; next }
    n && /^triple = / { t = $3; gsub(/"/, "", t) }
    n && /^sha256 = / { h = $3; gsub(/"/, "", h) }
    n && /^size = / { s = $3 }
    END { if (n) print t, h, s }
  ' "$pins_file")"
  for t in "${triples[@]}"; do
    entry="$(printf '%s\n' "$entries" | awk -v t="$t" '$1 == t')"
    count="$(printf '%s' "$entry" | grep -c . || true)"
    [ "$count" = 1 ] || die "$pins_file lists $t $count times (want 1); not installing"
    read -r _ h s <<<"$entry"
    [[ $h =~ ^[0-9a-f]{64}$ ]] || die "$pins_file: $t has no valid sha256; not installing"
    [[ $s =~ ^[1-9][0-9]*$ ]] || die "$pins_file: $t has no valid size; not installing"
    pin_sha[$t]=$h
    pin_size[$t]=$s
  done
}

# curl: HTTPS only, also for every redirect, TLS 1.2+, a size cap and a time limit; --disable
# must stay first so ~/.curlrc cannot loosen the checks. wget cannot refuse a redirect to plain
# http (its --https-only covers recursive downloads only) and has no size cap: with wget the guard
# is the size + sha256 pin check every helper passes before it is used. $4 = quiet: no error text
# (a missing optional asset is not an error worth printing).
download() { # download <url> <dest> <max bytes> [quiet]
  local show=(--show-error)
  [ "${4:-}" != quiet ] || show=()
  if command -v curl >/dev/null 2>&1; then
    # ${a[@]+...}: an empty array is "unbound" under set -u before bash 4.4.
    curl --disable --proto =https --proto-redir =https --tlsv1.2 --fail --silent \
      ${show[@]+"${show[@]}"} --location --max-redirs 5 --max-filesize "$3" --max-time 300 \
      --output "$2" --url "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget --no-config -q --https-only --max-redirect=5 --tries=2 --timeout=60 -O "$2" -- "$1"
  else
    die "needs curl or wget to download the remote helpers (or run with --build-helpers or --without-helpers)"
  fi
}

fail_download() { # fail_download <url>
  die "download of $1 failed (network down, or the release is not published?); nothing was installed." \
    "Retry, or run with --without-helpers to install the app alone"
}

# The release's .deb carries both helpers (/usr/share/vr-ide/server/<triple>/vr-server). Sets
# $deb to the downloaded file, checked against the release's SHA256SUMS, or to "" when
# SHA256SUMS names no vr-ide .deb of this version. Only read here, never installed.
deb=""
get_release_deb() {
  local sums="$tmp/SHA256SUMS" names name want url
  url="$release_base/v$version/SHA256SUMS"
  echo "install: downloading $url"
  download "$url" "$sums" 65536 || fail_download "$url"
  names="$(awk -v p="vr-ide_${version}-" 'NF == 2 && $1 ~ /^[0-9a-f]+$/ && length($1) == 64 &&
    index($2, p) == 1 && $2 ~ /_amd64\.deb$/ && $2 !~ /\// { print $2 }' "$sums")"
  case "$names" in
    "")
      echo "install: the v$version release lists no .deb; looking for separate helper files"
      return 0
      ;;
    *$'\n'*) die "the v$version SHA256SUMS lists more than one vr-ide .deb; nothing was installed" ;;
  esac
  name=$names
  want="$(awk -v n="$name" 'NF == 2 && $2 == n { print $1; exit }' "$sums")"
  url="$release_base/v$version/$name"
  echo "install: downloading $url (the helpers are read out of it)"
  download "$url" "$tmp/$name" 268435456 || fail_download "$url"
  if [ "$(sha256_of "$tmp/$name")" != "$want" ]; then
    die "the sha256 of $name does not match the release's SHA256SUMS; nothing was installed"
  fi
  deb="$tmp/$name"
}

# Writes the helper of <triple> from the .deb to <dest> through tar's stdout, so tar creates no
# file or link of the archive's choosing. Fails when the .deb does not carry it.
deb_helper() { # deb_helper <deb> <triple> <dest>
  local member="./usr/share/vr-ide/server/$2/vr-server" data flag=()
  if command -v dpkg-deb >/dev/null 2>&1; then
    dpkg-deb --fsys-tarfile "$1" 2>/dev/null | tar -xO -f - -- "$member" >"$3" 2>/dev/null
  elif command -v ar >/dev/null 2>&1; then
    data="$(ar t "$1" 2>/dev/null | grep -m 1 '^data\.tar')" || return 1
    case "$data" in
      data.tar) ;;
      data.tar.xz) flag=(-J) ;;
      data.tar.gz) flag=(-z) ;;
      data.tar.zst) flag=(--zstd) ;;
      *) return 1 ;;
    esac
    ar p "$1" "$data" | tar -x ${flag[@]+"${flag[@]}"} -O -f - -- "$member" >"$3" 2>/dev/null
  else
    die "needs dpkg-deb or ar (binutils) to read the helpers out of the release .deb"
  fi
}

# Fills $staged/<triple>/vr-server with the release helpers of this version, each proven against
# its pin, and lists the triples in $staged_triples. A dist/ copy that already matches is used
# without a download.
tmp=""
cleanup() { [ -z "$tmp" ] || rm -rf -- "$tmp"; }
trap cleanup EXIT
staged_triples=()
fetch_prebuilt() {
  local t file why url deb_tried=0
  read_pins
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/vr-ide-helpers.XXXXXX")" || die "cannot create a temp folder"
  for t in "${triples[@]}"; do
    mkdir -p -- "$tmp/$t"
    file="$tmp/$t/vr-server"
    if [ -z "$(mismatch "$repo/dist/server/$t/vr-server" "${pin_sha[$t]}" "${pin_size[$t]}")" ]; then
      cp -f -- "$repo/dist/server/$t/vr-server" "$file"
      echo "install: helper $t: dist/server/$t/vr-server matches the v$version release"
    else
      if [ "$deb_tried" = 0 ]; then
        deb_tried=1
        get_release_deb
      fi
      url="$release_base/v$version/vr-server-$t"
      if [ -n "$deb" ] && deb_helper "$deb" "$t" "$file"; then
        echo "install: helper $t read from $(basename -- "$deb")"
      elif download "$url" "$file" "${pin_size[$t]}" quiet; then
        echo "install: helper $t downloaded from $url"
      else
        rm -f -- "$file"
        echo "install: warning: the v$version release carries no helper for $t (not in its .deb," \
          "no $url): SSH workspaces on $t servers will not connect" >&2
        continue
      fi
    fi
    why="$(mismatch "$file" "${pin_sha[$t]}" "${pin_size[$t]}")"
    if [ -n "$why" ]; then
      rm -f -- "$file"
      die "helper $t does not match crates/vr-remote/server-release.toml ($why); refusing it, nothing was installed"
    fi
    echo "install: helper $t verified (sha256 ${pin_sha[$t]}, ${pin_size[$t]} bytes)"
    staged_triples+=("$t")
  done
  [ "${#staged_triples[@]}" -gt 0 ] ||
    die "the v$version release carries no remote helper at all; nothing was installed." \
      "Run with --without-helpers to install the app alone"
  staged="$tmp"
}


have_zig() {
  command -v zig >/dev/null 2>&1 && command -v cargo-zigbuild >/dev/null 2>&1
}

# Prints the repo-relative folder of vr-server and of every workspace crate it depends on,
# transitively (dependencies of every kind, so the set errs on the large side), read from the
# Cargo.toml files: `name.workspace = true` / `name = { workspace = true, … }` through the
# workspace's `name = { path = "…" }` entries, and a crate's own `name = { path = "…" }`. Fails
# when a manifest is missing or uses a form this parse does not read ([dependencies.name] tables).
helper_crates() {
  local -A ws=() seen=()
  local line c m abs path root_real queue=(crates/vr-server)
  local re_name='^([A-Za-z0-9_-]+)'
  local re_path='[[:space:]]*=[[:space:]]*\{.*path[[:space:]]*=[[:space:]]*"([^"]+)"'
  local re_ws='(\.workspace[[:space:]]*=[[:space:]]*true|[[:space:]]*=[[:space:]]*\{.*workspace[[:space:]]*=[[:space:]]*true)'
  root_real="$(cd "$repo" && pwd -P)" || return 1
  while IFS= read -r line; do
    if [[ $line =~ $re_name$re_path ]]; then
      ws[${BASH_REMATCH[1]}]=${BASH_REMATCH[2]}
    fi
  done <"$repo/Cargo.toml"
  while [ "${#queue[@]}" -gt 0 ]; do
    c=${queue[0]}
    queue=("${queue[@]:1}")
    [ -z "${seen[$c]:-}" ] || continue
    seen[$c]=1
    m="$repo/$c/Cargo.toml"
    [ -f "$m" ] || return 1
    if grep -qE '^\[([^]]*\.)?(dev-|build-)?dependencies\.' "$m"; then
      return 1
    fi
    echo "$c"
    while IFS= read -r line; do
      path=""
      if [[ $line =~ $re_name$re_ws ]]; then
        path=${ws[${BASH_REMATCH[1]}]:-}
      elif [[ $line =~ $re_name$re_path ]]; then
        abs="$(cd "$repo/$c/${BASH_REMATCH[2]}" 2>/dev/null && pwd -P)" || return 1
        case "$abs" in
          "$root_real"/*) path=${abs#"$root_real"/} ;;
          *) return 1 ;;
        esac
      fi
      [ -z "$path" ] || queue+=("$path")
    done <"$m"
  done
}

# Whether the helper's sources in this checkout (working tree included) still equal the release
# tag v$version: vr-server and the workspace crates it uses, Cargo.lock, Cargo.toml and
# rust-toolchain.toml. Prints "same", "changed", or "may have changed" when that cannot be told
# (no git, not a git checkout, no such tag, crates not derivable).
helper_drift() {
  local crates rc=0 c spec=(Cargo.lock Cargo.toml rust-toolchain.toml) excludes=()
  if ! command -v git >/dev/null 2>&1 ||
    ! git -C "$repo" rev-parse --git-dir >/dev/null 2>&1 ||
    ! git -C "$repo" rev-parse -q --verify "refs/tags/v$version^{commit}" >/dev/null 2>&1 ||
    ! crates="$(helper_crates)" || [ -z "$crates" ]; then
    echo "may have changed"
    return 0
  fi
  # Integration tests, benches and examples are not part of the helper binary (D-WS2-22); src/
  # counts in full, since code cannot tell test-only cfg reliably.
  while IFS= read -r c; do
    spec+=("$c")
    excludes+=(":(exclude)$c/tests" ":(exclude)$c/benches" ":(exclude)$c/examples")
  done <<<"$crates"
  git -C "$repo" diff --quiet "v$version" -- "${spec[@]}" "${excludes[@]}" >/dev/null 2>&1 ||
    rc=$?
  case "$rc" in
    0) echo same ;;
    1) echo changed ;;
    *) echo "may have changed" ;;
  esac
}

# mode: prebuilt (release helpers, release hashes), dist (dist/ helpers and their hashes),
# none (app alone).
staged=""
mode=none
case "$want" in
  build-helpers)
    have_zig || die "--build-helpers needs zig and cargo-zigbuild on PATH (maintainers):" \
      "cargo install --locked cargo-zigbuild; zig from https://ziglang.org/download/ into ~/.local"
    "$repo/scripts/build-server.sh"
    mode=dist
    ;;
  without-helpers) ;;
  auto)
    drift=same
    [ "$release_version" != "$version" ] || drift="$(helper_drift)"
    if [ "$release_version" = "$version" ] && [ "$drift" != same ] && have_zig; then
      echo "install: the helper sources (vr-server and the workspace crates it uses) $drift since v$version:" \
        "building the helpers (zig and cargo-zigbuild found) instead of using the release ones."
      "$repo/scripts/build-server.sh"
      mode=dist
    elif [ "$release_version" = "$version" ]; then
      if [ "$drift" != same ]; then
        echo "install: warning: the helper sources (vr-server and the workspace crates it uses) $drift since" \
          "v$version, so the release helper may be older than this app. Installing it anyway;" \
          "to build matching helpers run scripts/install.sh --build-helpers (needs zig and" \
          "cargo-zigbuild)." >&2
      fi
      fetch_prebuilt
      mode=prebuilt
    elif [ -f "$repo/dist/server/manifest.toml" ] &&
      "$repo/scripts/build-server.sh" --check >/dev/null 2>&1; then
      echo "install: no published helpers for v$version: using the helpers already in dist/" \
        "(they pass scripts/build-server.sh --check)."
      mode=dist
    elif have_zig; then
      echo "install: no published helpers for v$version: building them (zig and cargo-zigbuild found)."
      "$repo/scripts/build-server.sh"
      mode=dist
    else
      cat >&2 <<EOF
install: v$version has no published remote helpers (crates/vr-remote/server-release.toml records
"${release_version:-none}"), so there is nothing prebuilt to install with it. Nothing was installed.
Choose one:
  - install the latest release package instead (README > Install > From the latest release);
  - scripts/install.sh --build-helpers   (maintainers: needs zig and cargo-zigbuild)
  - scripts/install.sh --without-helpers (the app alone; SSH workspaces cannot connect)
EOF
      exit 1
    fi
    ;;
esac

case "$mode" in
  dist)
    staged="$repo/dist/server"
    staged_triples=("${triples[@]}")
    ;;
  # The app must carry the release hashes of the helpers installed beside it, never the dev
  # hashes of a dist/ left in this checkout (VR_SERVER_IGNORE_DIST: crates/vr-remote/build.rs).
  *) export VR_SERVER_IGNORE_DIST=1 ;;
esac

cargo install --locked --path "$repo/crates/vr-ide" --root "$root"

share="$root/share/vr-ide/server"
for t in "${triples[@]}"; do
  if [ -n "$staged" ] && [[ " ${staged_triples[*]} " == *" $t "* ]]; then
    mkdir -p -- "$share/$t"
    cp -f -- "$staged/$t/vr-server" "$share/$t/vr-server.tmp.$$"
    chmod 0644 -- "$share/$t/vr-server.tmp.$$"
    mv -f -- "$share/$t/vr-server.tmp.$$" "$share/$t/vr-server"
    echo "install: helper $t -> $share/$t/vr-server"
  elif [ -f "$share/$t/vr-server" ]; then
    # A helper left by an earlier install would not match this app and would block every connect.
    rm -f -- "$share/$t/vr-server"
    rmdir -- "$share/$t" 2>/dev/null || true
    echo "install: removed the old helper $share/$t/vr-server"
  fi
done
if [ -z "$staged" ]; then
  if [ "$release_version" = "$version" ]; then
    echo "install: no helper installed: on the first SSH connect the app tries to download" \
      "vr-server-<triple> of the v$version release (setting remote.helper_download)."
  else
    echo "install: no helper installed and v$version has no published one: SSH workspaces" \
      "cannot connect until you install again with --build-helpers."
  fi
fi

echo "install: vr-ide installed to $root/bin/vr-ide"

# ---- step 4: the app menu and running instances must reach the new binary ----

new="$root/bin/vr-ide"

# The program an Exec value starts: the first token named vr-ide (the GNOME Terminal form wraps
# it), without its quotes; a bare name is looked up on PATH as the launcher does. Prints nothing
# when the value starts no vr-ide. Escapes are not undone: a path with a quote, backslash or %
# compares unequal, which only makes the user entry be written again.
exec_program() { # exec_program <Exec value>
  local rest="$1" tok
  while :; do
    rest="${rest#"${rest%%[! ]*}"}"
    [ -n "$rest" ] || return 0
    if [ "${rest:0:1}" = '"' ]; then
      rest="${rest:1}"
      tok="${rest%%\"*}"
      rest="${rest#"$tok"}"
      rest="${rest#\"}"
    else
      tok="${rest%% *}"
      rest="${rest#"$tok"}"
    fi
    if [ "${tok##*/}" = vr-ide ]; then
      case "$tok" in
        /*) printf '%s\n' "$tok" ;;
        *) type -P -- "$tok" || true ;;
      esac
      return 0
    fi
  done
}

# The vr-ide.desktop the app menu uses, by XDG precedence: the user's, else the first system one.
menu_entry() {
  local d dirs=()
  if [ -f "$data_home/applications/vr-ide.desktop" ]; then
    printf '%s\n' "$data_home/applications/vr-ide.desktop"
    return 0
  fi
  IFS=: read -r -a dirs <<<"${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
  for d in ${dirs[@]+"${dirs[@]}"}; do
    case "$d" in /*) ;; *) continue ;; esac
    if [ -f "$d/applications/vr-ide.desktop" ]; then
      printf '%s\n' "$d/applications/vr-ide.desktop"
      return 0
    fi
  done
}

data_home="${XDG_DATA_HOME:-}"
case "$data_home" in /*) ;; *) data_home="$HOME/.local/share" ;; esac

menu_new=0
if [ ! -x "$new" ]; then
  echo "install: warning: $new is missing after the build; the app menu was not checked" >&2
elif [ "$desktop" = 0 ]; then
  echo "install: --no-desktop: the app menu entry was left as it is"
else
  entry="$(menu_entry)"
  if [ -z "$entry" ]; then
    echo "install: no app menu entry for vr-ide; run '$new --install-desktop' to add one"
  else
    line="$(grep -m 1 '^Exec=' -- "$entry" || true)"
    prog="$(exec_program "${line#Exec=}")"
    if [ -n "$prog" ] && [ "$prog" -ef "$new" ]; then
      menu_new=1
      echo "install: the app menu entry $entry already starts $new"
    else
      echo "install: the app menu entry $entry starts ${prog:-another program}, not $new:" \
        "writing your own entry with '$new --install-desktop'"
      if out="$("$new" --install-desktop 2>&1)"; then
        menu_new=1
        printf '%s\n' "$out" | sed 's/^/install:   /'
      else
        printf '%s\n' "$out" | sed 's/^/install:   /' >&2
        echo "install: warning: the app menu still starts ${prog:-another program}; fix the" \
          "entry named above, then run '$new --install-desktop'" >&2
      fi
    fi
  fi
fi
if [ -x "$new" ]; then
  term="$(type -P vr-ide || true)"
  if [ -n "$term" ] && ! [ "$term" -ef "$new" ]; then
    echo "install: note: 'vr-ide' typed in a terminal runs $term, which comes before" \
      "$(dirname -- "$new") on your PATH; run $new or put its folder first" >&2
  fi
fi

# A running vr-ide of another binary (a packaged one, or this path before cargo replaced it)
# keeps running the old code until it is started again. Only this user's processes are read.
# VR_INSTALL_PROC stands in for /proc in tests.
proc="${VR_INSTALL_PROC:-/proc}"
if [ -x "$new" ]; then
  if [ "$menu_new" = 1 ]; then
    how="start it again from the app menu"
  else
    how="start $new"
  fi
  for d in "$proc"/[0-9]*; do
    [ -O "$d" ] || continue
    [ "$(cat -- "$d/comm" 2>/dev/null)" = vr-ide ] || continue
    exe="$(readlink -- "$d/exe" 2>/dev/null)" || continue
    case "$exe" in
      *" (deleted)")
        # The build this install replaced: its reload starts the file at its path again.
        if [ "${exe% (deleted)}" -ef "$new" ]; then
          echo "install: vr-ide (pid ${d##*/}) still runs the build this install replaced:" \
            "run IDE: Reload in it, or quit it and $how"
          continue
        fi
        ;;
      *) ! [ "$exe" -ef "$new" ] || continue ;;
    esac
    # A vr-ide with D-WS2-25 reloads into the newest install; an older one (0.1.0) restarts
    # its own file, so quitting and starting again is the advice that works for both.
    echo "install: vr-ide is running from $exe (pid ${d##*/}), not the new build: quit it and" \
      "$how (in an older vr-ide, IDE: Reload restarts $exe itself)"
  done
fi
