#!/usr/bin/env bash
# Builds the remote helper `vr-server` as static musl binaries for x86_64 and aarch64 and writes
# the manifest that crates/vr-remote/build.rs compiles into the app.
#
# Usage:
#   scripts/build-server.sh            build both triples into dist/server/<triple>/vr-server and
#                                      write dist/server/manifest.toml (sha256 + size)
#   scripts/build-server.sh --check    verify dist/ against its manifests; builds nothing
#   scripts/build-server.sh --check-binary <file>
#                                      refuse <file> unless it is a static, stripped ELF
#   scripts/build-server.sh --release  the same build, then dist/release/vr-server-<triple>,
#                                      dist/release/SHA256SUMS and a rewritten
#                                      crates/vr-remote/server-release.toml; publishes nothing
#                                      (.github/workflows/release.yml runs it to publish a
#                                      release: packaging/get/RELEASING.md)
#
# Needs zig and cargo-zigbuild: maintainers and the team only, never users (D34).
# Test overrides: VR_SERVER_DIST (default <repo>/dist), VR_SERVER_RELEASE_MANIFEST (default
# crates/vr-remote/server-release.toml).
set -euo pipefail
export LC_ALL=C

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="${VR_SERVER_DIST:-$repo/dist}"
release_manifest="${VR_SERVER_RELEASE_MANIFEST:-$repo/crates/vr-remote/server-release.toml}"
triples=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)

usage() {
  cat <<'EOF'
usage: scripts/build-server.sh [--check | --release | --check-binary <file>]
  (none)     build the helper for both musl triples into dist/server/ with its manifest
  --check    verify dist/ against its manifests (no build)
  --check-binary <file>  refuse <file> unless it is a static, stripped ELF
  --release  build, write dist/release/ and crates/vr-remote/server-release.toml (publishes nothing)
EOF
}

die() {
  printf 'build-server: %s\n' "$*" >&2
  exit 1
}

mode=build
if [ $# -gt 1 ] && [ "$1" != --check-binary ]; then
  usage >&2
  exit 2
fi
case "${1:-}" in
  "") ;;
  --check) mode=check ;;
  --release) mode=release ;;
  --check-binary)
    [ $# -eq 2 ] || {
      usage >&2
      exit 2
    }
    mode=check-binary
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

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -- "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -- "$1" | cut -d' ' -f1
  else
    die "neither sha256sum nor shasum found"
  fi
}

size_of() {
  wc -c <"$1" | tr -d ' '
}

workspace_version() {
  awk '/^\[workspace\.package\]/ { p = 1; next } /^\[/ { p = 0 }
       p && /^version = / { v = $3; gsub(/"/, "", v); print v; exit }' "$repo/Cargo.toml"
}

# Prints "<triple> <sha256> <size>" per [[build]] of a manifest in the layout this script writes.
manifest_entries() {
  awk '
    /^\[\[build\]\]/ { if (n) print t, h, s; n = 1; t = h = s = "-"; next }
    n && /^triple = / { t = $3; gsub(/"/, "", t) }
    n && /^sha256 = / { h = $3; gsub(/"/, "", h) }
    n && /^size = / { s = $3 }
    END { if (n) print t, h, s }
  ' "$1"
}

# Verifies each triple's file against one manifest. $2 = server | release (file layout).
check_manifest() {
  local manifest=$1 layout=$2 fail=0 entries t entry count h s file
  if [ ! -f "$manifest" ]; then
    printf 'FAIL %s not found\n' "$manifest" >&2
    return 1
  fi
  entries="$(manifest_entries "$manifest")"
  for t in "${triples[@]}"; do
    entry="$(printf '%s\n' "$entries" | awk -v t="$t" '$1 == t')"
    count="$(printf '%s' "$entry" | grep -c . || true)"
    if [ "$count" != 1 ]; then
      printf 'FAIL %s: %s entries in %s (want 1)\n' "$t" "$count" "$manifest" >&2
      fail=1
      continue
    fi
    read -r _ h s <<<"$entry"
    if [ "$layout" = server ]; then
      file="$dist/server/$t/vr-server"
    else
      file="$dist/release/vr-server-$t"
    fi
    if [ ! -f "$file" ]; then
      printf 'FAIL %s: %s missing\n' "$t" "$file" >&2
      fail=1
    elif [ "$(size_of "$file")" != "$s" ]; then
      printf 'FAIL %s: %s size %s, manifest %s\n' "$t" "$file" "$(size_of "$file")" "$s" >&2
      fail=1
    elif [ "$(sha256_of "$file")" != "$h" ]; then
      printf 'FAIL %s: %s sha256 differs from %s\n' "$t" "$file" "$manifest" >&2
      fail=1
    else
      printf 'ok   %s  %s  %s bytes\n' "$t" "$file" "$s"
    fi
  done
  return "$fail"
}

check_release() {
  local fail=0 version t line
  check_manifest "$release_manifest" release || fail=1
  version="$(awk '/^version = / { v = $3; gsub(/"/, "", v); print v; exit }' "$release_manifest")"
  if [ "$version" != "$(workspace_version)" ]; then
    printf 'FAIL %s is for version "%s", the workspace is %s\n' \
      "$release_manifest" "$version" "$(workspace_version)" >&2
    fail=1
  fi
  for t in "${triples[@]}"; do
    [ -f "$dist/release/vr-server-$t" ] || continue
    line="$(sha256_of "$dist/release/vr-server-$t")  vr-server-$t"
    if ! grep -qxF -- "$line" "$dist/release/SHA256SUMS" 2>/dev/null; then
      printf 'FAIL %s: dist/release/SHA256SUMS does not list "%s"\n' "$t" "$line" >&2
      fail=1
    fi
  done
  return "$fail"
}

run_check() {
  local fail=0
  check_manifest "$dist/server/manifest.toml" server || fail=1
  if [ -d "$dist/release" ]; then
    check_release || fail=1
  fi
  if [ "$fail" != 0 ]; then
    die "check failed; run scripts/build-server.sh again"
  fi
  echo "build-server: check passed"
}

# Writes stdin to $1 through a temporary file in the same folder, so readers never see half a file.
write_atomic() {
  local tmp="$1.tmp.$$"
  cat >"$tmp"
  mv -f -- "$tmp" "$1"
}

# Refuses a helper that is not a static, stripped ELF, so --release can never record the hash of
# a dynamic or debug build. Never skipped: without `file` it uses `readelf`, without both it stops.
check_binary() {
  local bin=$1 info out
  [ -f "$bin" ] || die "$bin: not a file"
  if command -v file >/dev/null 2>&1; then
    info="$(file -bL -- "$bin")"
    case "$info" in
      ELF*) ;;
      *) die "$bin: not an ELF file: $info" ;;
    esac
    case "$info" in
      *"statically linked"* | *"static-pie linked"*) ;;
      *) die "$bin: not statically linked: $info" ;;
    esac
    case "$info" in
      *"not stripped"*) die "$bin: not stripped: $info" ;;
    esac
  elif command -v readelf >/dev/null 2>&1; then
    # Output goes through variables: `readelf | grep -q` can die of SIGPIPE under pipefail and
    # turn a match into a miss.
    out="$(readelf -lW -- "$bin" 2>&1)" || die "$bin: not an ELF file: $out"
    if grep -q 'INTERP' <<<"$out"; then
      die "$bin: not statically linked (it asks for a program interpreter)"
    fi
    # A static-pie binary has a dynamic section but needs no shared library.
    out="$(readelf -dW -- "$bin" 2>&1)" || die "$bin: readelf -d failed: $out"
    if grep -q '(NEEDED)' <<<"$out"; then
      die "$bin: not statically linked (it needs shared libraries)"
    fi
    out="$(readelf -SW -- "$bin" 2>&1)" || die "$bin: readelf -S failed: $out"
    if grep -qE '[[:space:]]\.symtab[[:space:]]' <<<"$out"; then
      die "$bin: not stripped (it has a .symtab section)"
    fi
  else
    die "neither file nor readelf found: cannot prove $bin is static and stripped"
  fi
  echo "ok   $bin: static, stripped"
}

need() {
  command -v "$1" >/dev/null 2>&1 || die "$1 not found: $2"
}

build() {
  local target_dir t bin manifest_body
  need cargo "install Rust with rustup (https://rustup.rs)"
  need zig "install zig at user level (https://ziglang.org/download/, e.g. into ~/.local)"
  need cargo-zigbuild "cargo install --locked cargo-zigbuild"

  # rust-toolchain.toml pins the channel, so the musl targets must be installed for that
  # toolchain; say so up front instead of surfacing cargo's raw "target may not be installed".
  if command -v rustup >/dev/null 2>&1 && [ -f "$repo/rust-toolchain.toml" ]; then
    local channel installed missing=()
    channel="$(sed -n 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$repo/rust-toolchain.toml" | head -n 1)"
    if [ -n "$channel" ]; then
      installed="$(rustup target list --installed --toolchain "$channel" 2>/dev/null)" || installed=""
      for t in "${triples[@]}"; do
        grep -qx -- "$t" <<<"$installed" || missing+=("$t")
      done
      if [ "${#missing[@]}" -gt 0 ]; then
        die "missing Rust target(s) for toolchain $channel; run: rustup target add --toolchain $channel ${missing[*]}"
      fi
    fi
  fi

  local targets=()
  for t in "${triples[@]}"; do
    targets+=(--target "$t")
  done
  (cd "$repo" && cargo zigbuild --release --locked -p vr-server "${targets[@]}")

  # Honours CARGO_TARGET_DIR and build.target-dir from cargo config.
  target_dir="$(cd "$repo" && cargo metadata --format-version 1 --no-deps --locked |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
  [ -n "$target_dir" ] || die "could not read the target directory from cargo metadata"

  manifest_body="# Written by scripts/build-server.sh; read by crates/vr-remote/build.rs. Do not edit."
  for t in "${triples[@]}"; do
    bin="$target_dir/$t/release/vr-server"
    [ -f "$bin" ] || die "$bin was not built"
    check_binary "$bin"
    mkdir -p -- "$dist/server/$t"
    cp -f -- "$bin" "$dist/server/$t/vr-server.tmp.$$"
    chmod 0755 -- "$dist/server/$t/vr-server.tmp.$$"
    mv -f -- "$dist/server/$t/vr-server.tmp.$$" "$dist/server/$t/vr-server"
    sha["$t"]="$(sha256_of "$dist/server/$t/vr-server")"
    size["$t"]="$(size_of "$dist/server/$t/vr-server")"
    manifest_body+=$'\n\n'"[[build]]"$'\n'"triple = \"$t\""$'\n'"sha256 = \"${sha[$t]}\""$'\n'"size = ${size[$t]}"
  done
  printf '%s\n' "$manifest_body" | write_atomic "$dist/server/manifest.toml"

  # build.rs watches server-release.toml; a new mtime makes cargo pick up a first dist/ too.
  touch -- "$repo/crates/vr-remote/server-release.toml"
}

release() {
  local version t body
  version="$(workspace_version)"
  [ -n "$version" ] || die "no [workspace.package] version in Cargo.toml"
  mkdir -p -- "$dist/release"
  body="# Committed. Written by scripts/build-server.sh --release; read by crates/vr-remote/build.rs."
  body+=$'\n'"# An app of this version downloads vr-server-<triple> from the v$version release and keeps it"
  body+=$'\n'"# only when its sha256 and size match these values."
  body+=$'\n'"version = \"$version\""
  : >"$dist/release/SHA256SUMS.tmp.$$"
  for t in "${triples[@]}"; do
    cp -f -- "$dist/server/$t/vr-server" "$dist/release/vr-server-$t.tmp.$$"
    chmod 0755 -- "$dist/release/vr-server-$t.tmp.$$"
    mv -f -- "$dist/release/vr-server-$t.tmp.$$" "$dist/release/vr-server-$t"
    printf '%s  vr-server-%s\n' "${sha[$t]}" "$t" >>"$dist/release/SHA256SUMS.tmp.$$"
    body+=$'\n\n'"[[build]]"$'\n'"triple = \"$t\""$'\n'"sha256 = \"${sha[$t]}\""$'\n'"size = ${size[$t]}"
  done
  mv -f -- "$dist/release/SHA256SUMS.tmp.$$" "$dist/release/SHA256SUMS"
  printf '%s\n' "$body" | write_atomic "$release_manifest"

  cat <<EOF

Release files for v$version (all from this one build):
  $dist/release/vr-server-${triples[0]}
  $dist/release/vr-server-${triples[1]}
  $dist/release/SHA256SUMS
  $release_manifest (rewritten)

An app built in this checkout while dist/ still holds this build carries these hashes as release
hashes. Releases are published by .github/workflows/release.yml, which runs this same build,
uploads the helpers and commits the manifest to master itself: see packaging/get/RELEASING.md.
Do not commit this manifest or upload these files by hand.
EOF
}

declare -A sha=() size=()
case "$mode" in
  check) run_check ;;
  check-binary) check_binary "$2" ;;
  build)
    build
    run_check
    ;;
  release)
    build
    release
    run_check
    ;;
esac
