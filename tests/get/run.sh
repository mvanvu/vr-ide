#!/usr/bin/env bash
# Test of the release install/update script packaging/get/vr-ide-install.sh
# (installed by the package as /usr/bin/vr-ide-update). Needs no network, no
# root and no real apt.
#
# Usage: bash tests/get/run.sh
#
# Fake releases (a stand-in .deb built with dpkg-deb, SHA256SUMS signed with a
# throwaway key) are served from a temp dir over 127.0.0.1 by python3's
# http.server, which the trap stops. sudo, apt, dpkg-query, and for some cases
# dpkg and id, are stubs on PATH that log their calls, so nothing is
# installed. The script runs under /bin/sh (dash on Ubuntu) with env -i, a
# throwaway HOME and TMPDIR.
#
#   VR_IDE_GET_KEEP=1   keep the temp dir (path printed at the end)
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)
SCRIPT="$REPO/packaging/get/vr-ide-install.sh"
EMBED="$REPO/packaging/get/embed-key.sh"
PINNED_ASC="$REPO/packaging/apt/vr-ide.asc"
PINNED_FPR=2C30E91F97E5A566BEFF373736C30B9165329B85
OFFICIAL_URL=https://github.com/mvanvu/vr-ide/releases/latest/download
PKG=vr-ide
VER=0.9.0-1
DEB_NAME="${PKG}_${VER}_amd64.deb"

FAILS=0
ok() { printf 'ok    %s\n' "$*"; }
bad() {
  printf 'FAIL  %s\n' "$*"
  FAILS=$((FAILS + 1))
}
skip() { printf 'skip  %s\n' "$*"; }
check() { # check <description> <command...>
  local what=$1
  shift
  if "$@"; then ok "$what"; else bad "$what"; fi
}
die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

for tool in dpkg-deb gpg gpgconf gpgv sha256sum python3 wget curl cmp perl; do
  command -v "$tool" >/dev/null || die "$tool not found"
done
[ -f "$SCRIPT" ] || die "missing $SCRIPT"

# Short base path: gpg-agent socket paths have a length limit.
TMP=$(mktemp -d "${TMPDIR:-/tmp}/vr-ide-get.XXXXXX")
KEYS="$TMP/gnupg"
OTHER_KEYS="$TMP/gnupg-other"
HTTP_PID=
HTTP_FD=
stop_http() {
  if [ -n "$HTTP_PID" ]; then
    kill "$HTTP_PID" 2>/dev/null || true
    wait "$HTTP_PID" 2>/dev/null || true
    HTTP_PID=
    exec {HTTP_FD}<&-
  fi
}
cleanup() {
  stop_http
  GNUPGHOME="$KEYS" gpgconf --kill gpg-agent 2>/dev/null || true
  GNUPGHOME="$OTHER_KEYS" gpgconf --kill gpg-agent 2>/dev/null || true
  if [ "${VR_IDE_GET_KEEP:-0}" = 1 ]; then
    echo "kept: $TMP"
  else
    rm -rf -- "$TMP"
  fi
}
trap cleanup EXIT

# --- the embedded key -------------------------------------------------------
# packaging/apt/vr-ide.asc is the vr-telex release key (D227), also packaged
# as /usr/share/keyrings/vr-ide.gpg: the script must embed exactly that file.
embedded_key() { sed -n '/^-----BEGIN PGP PUBLIC KEY BLOCK-----$/,/^-----END PGP PUBLIC KEY BLOCK-----$/p' "$SCRIPT"; }
check "packaging/apt/vr-ide.asc exists" test -f "$PINNED_ASC"
check "the script embeds exactly packaging/apt/vr-ide.asc" cmp -s <(embedded_key) "$PINNED_ASC"
mkdir -m 700 "$TMP/show"
embedded_fpr=$(embedded_key | GNUPGHOME=$TMP/show gpg --batch --show-keys --with-colons 2>/dev/null | awk -F: '/^fpr/ { print $10 }') ||
  embedded_fpr=
check "the embedded key is one key, fingerprint $PINNED_FPR" test "$embedded_fpr" = "$PINNED_FPR"
asc_fpr=$(GNUPGHOME=$TMP/show gpg --batch --show-keys --with-colons "$PINNED_ASC" 2>/dev/null | awk -F: '/^fpr/ { print $10 }') ||
  asc_fpr=
check "packaging/apt/vr-ide.asc holds one key, fingerprint $PINNED_FPR" test "$asc_fpr" = "$PINNED_FPR"
# The script dearmors without gpg (sed + base64); on the real key that must
# give exactly what gpg --dearmor gives. Tests only reach the decode with the
# throwaway key, so the real one is checked here with the script's own line.
DEARMOR="sed -e '1,/^\$/d' -e '/^=/d' -e '/^-----END /d'"
check "the script dearmors with: $DEARMOR | base64 -d" grep -qF "$DEARMOR |" "$SCRIPT"
real_key_decodes() {
  embedded_key | GNUPGHOME=$TMP/show gpg --batch --dearmor >"$TMP/pinned.gpg" 2>/dev/null &&
    embedded_key | sed -e '1,/^$/d' -e '/^=/d' -e '/^-----END /d' | base64 -d | cmp -s - "$TMP/pinned.gpg"
}
check "the embedded key decodes to the same bytes as gpg --dearmor" real_key_decodes
GNUPGHOME="$TMP/show" gpgconf --kill gpg-agent 2>/dev/null || true
check "embed-key.sh --check passes on the committed script" bash "$EMBED" --check
cp "$SCRIPT" "$TMP/stale.sh"
embedded_key >"$TMP/embedded.asc"
perl -pi -e 's/^mQINB/mQINC/' "$TMP/stale.sh"
embed_check_fails_on_stale() { ! bash "$EMBED" --check "$TMP/stale.sh" "$TMP/embedded.asc" >/dev/null 2>&1; }
check "embed-key.sh --check fails on a script with a changed key" embed_check_fails_on_stale
embed_regenerates() { bash "$EMBED" "$TMP/stale.sh" "$TMP/embedded.asc" >/dev/null && cmp -s "$TMP/stale.sh" "$SCRIPT"; }
check "embed-key.sh writes the key back (result equals the committed script)" embed_regenerates
printf -- '-----BEGIN PGP PRIVATE KEY BLOCK-----\n-----BEGIN PGP PUBLIC KEY BLOCK-----\n-----END PGP PUBLIC KEY BLOCK-----\n' >"$TMP/private.asc"
embed_refuses_private() { ! bash "$EMBED" "$TMP/stale.sh" "$TMP/private.asc" >/dev/null 2>&1 && embed_regenerates; }
check "embed-key.sh refuses a key file holding a private key (script unchanged)" embed_refuses_private

# The README's Install section belongs to PK3; until it names the install
# script these checks are reported as skipped, after that they must pass.
readme_has() { grep -qxF -- "$1" "$REPO/README.md"; }
if grep -qF 'vr-ide-install.sh' "$REPO/README.md"; then
  check "README: install line" readme_has "wget -qO- $OFFICIAL_URL/vr-ide-install.sh | sh"
  check "README: update command" readme_has "vr-ide-update"
  check "README: remove command" readme_has "sudo apt remove vr-ide"
else
  skip "README install/update/remove lines (README has no Install section naming vr-ide-install.sh yet)"
fi

# --- throwaway keys (never the real release key) -----------------------------
new_key() { # new_key <gnupghome>; prints the fingerprint
  mkdir -p "$1"
  chmod 700 "$1"
  GNUPGHOME=$1 gpg --batch --pinentry-mode loopback --passphrase '' \
    --quick-gen-key "vr-ide get test key <test@example.invalid>" ed25519 sign 1d >/dev/null 2>&1
  GNUPGHOME=$1 gpg --batch --with-colons --list-secret-keys 2>/dev/null | awk -F: '/^fpr/ { print $10; exit }'
}
FPR=$(new_key "$KEYS")
OTHER_FPR=$(new_key "$OTHER_KEYS")
if [ -z "$FPR" ] || [ -z "$OTHER_FPR" ]; then die "could not generate throwaway keys"; fi
TEST_KEY="$TMP/test-key.asc"
GNUPGHOME=$KEYS gpg --batch --armor --export "$FPR" >"$TEST_KEY"

# --- fake releases ----------------------------------------------------------
fake_deb() { # fake_deb <version> <out-file> [package]
  local pkg=${3:-$PKG}
  local root="$TMP/pkgroot-$1-$pkg"
  mkdir -p "$root/DEBIAN" "$root/usr/share/doc/$pkg"
  printf 'Package: %s\nVersion: %s\nArchitecture: amd64\nMaintainer: test <https://example.invalid>\nDescription: install script test stand-in\n' \
    "$pkg" "$1" >"$root/DEBIAN/control"
  printf '%s %s\n' "$pkg" "$1" >"$root/usr/share/doc/$pkg/VERSION"
  dpkg-deb --root-owner-group -Zgzip -b "$root" "$2" >/dev/null
}
SRV="$TMP/srv"
mkdir -p "$SRV"
DEB="$TMP/$DEB_NAME"
fake_deb "$VER" "$DEB"
DEB_SHA=$(sha256sum "$DEB" | cut -d' ' -f1)
# A signed, correctly hashed .deb of another package under the vr-ide name.
WRONG_DEB="$TMP/wrong/$DEB_NAME"
mkdir -p "$TMP/wrong"
fake_deb "$VER" "$WRONG_DEB" not-vr-ide

sign() { # sign <gnupghome> <dir>: SHA256SUMS.asc as the release workflow makes it
  GNUPGHOME=$1 gpg --batch --yes --pinentry-mode loopback --passphrase '' \
    --armor --detach-sign --output "$2/SHA256SUMS.asc" "$2/SHA256SUMS" 2>/dev/null
}
release() { # release <name> <mode>
  local d="$SRV/$1"
  mkdir -p "$d"
  cp "$DEB" "$SCRIPT" "$d/"
  (cd "$d" && sha256sum "$DEB_NAME" vr-ide-install.sh >SHA256SUMS)
  case $2 in
  good) sign "$KEYS" "$d" ;;
  badsig) # changed after signing
    sign "$KEYS" "$d"
    printf '%s  extra.txt\n' "$DEB_SHA" >>"$d/SHA256SUMS"
    ;;
  otherkey) sign "$OTHER_KEYS" "$d" ;;
  badsum) # signed, but the listed hash is not the file's
    sed -i "s/^$DEB_SHA /$(printf '%064d' 0) /" "$d/SHA256SUMS"
    sign "$KEYS" "$d"
    ;;
  nodeb) # signed list without the .deb
    sed -i "/ $DEB_NAME\$/d" "$d/SHA256SUMS"
    sign "$KEYS" "$d"
    ;;
  twodebs) # signed list naming two packages
    printf '%s  %s\n' "$DEB_SHA" "${PKG}_9.9.9-1_amd64.deb" >>"$d/SHA256SUMS"
    sign "$KEYS" "$d"
    ;;
  pathdeb) # a .deb name with a path in it
    printf '%s  ../%s\n' "$DEB_SHA" "$DEB_NAME" >"$d/SHA256SUMS"
    sign "$KEYS" "$d"
    ;;
  wrongpkg) # signed and hashed, but the .deb inside is another package
    cp "$WRONG_DEB" "$d/$DEB_NAME"
    (cd "$d" && sha256sum "$DEB_NAME" vr-ide-install.sh >SHA256SUMS)
    sign "$KEYS" "$d"
    ;;
  nosig) ;;
  missingdeb) # listed and signed, but the file is not on the server
    sign "$KEYS" "$d"
    rm -f "$d/$DEB_NAME"
    ;;
  empty) rm -f "$d"/* ;;
  *) die "unknown release mode $2" ;;
  esac
}
for m in good badsig otherkey badsum nodeb twodebs pathdeb wrongpkg nosig missingdeb empty; do release "$m" "$m"; done

# Loopback-only static server on a free port; it prints the port once bound.
# Requests are logged (stderr) so the test can tell which files were fetched.
SERVE_PY='
import functools, http.server, sys
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1])
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
print(server.server_address[1], flush=True)
server.serve_forever()
'
HTTP_LOG="$TMP/http.log"
exec {HTTP_FD}< <(exec python3 -I -c "$SERVE_PY" "$SRV" 2>"$HTTP_LOG")
HTTP_PID=$!
HTTP_PORT=
read -r -t 20 -u "$HTTP_FD" HTTP_PORT || true
[[ $HTTP_PORT =~ ^[0-9]+$ ]] || die "the test HTTP server did not start ($(cat "$HTTP_LOG"))"
URL="http://127.0.0.1:$HTTP_PORT"

# --- stubs ------------------------------------------------------------------
STUBS="$TMP/stubs"
NONET="$TMP/stubs-nonet"
SPY="$TMP/stubs-spy"
CALLS="$TMP/calls.log"
mkdir -p "$STUBS" "$NONET" "$SPY" "$TMP/home"
: >"$CALLS"
cat >"$STUBS/sudo" <<EOF
#!/bin/sh
echo "sudo \$*" >>"$CALLS"
for last; do :; done
if [ -f "\$last" ]; then
  echo "deb-at-call \$(sha256sum "\$last" | cut -d' ' -f1) file=\$(stat -c %a "\$last") dir=\$(stat -c %a "\$(dirname "\$last")")" >>"$CALLS"
fi
exit "\${FAKE_SUDO_RC:-0}"
EOF
cat >"$STUBS/apt" <<EOF
#!/bin/sh
echo "apt \$*" >>"$CALLS"
exit 1
EOF
# What dpkg-query -W -f '\${Status} \${Version}' prints for vr-ide.
cat >"$STUBS/dpkg-query" <<EOF
#!/bin/sh
if [ -n "\${FAKE_INSTALLED:-}" ]; then
  printf 'install ok installed %s' "\$FAKE_INSTALLED"
  exit 0
fi
echo "dpkg-query: no packages found matching vr-ide" >&2
exit 1
EOF
cat >"$STUBS/dpkg" <<'EOF'
#!/bin/sh
if [ "${1:-}" = --print-architecture ] && [ -n "${FAKE_ARCH:-}" ]; then
  echo "$FAKE_ARCH"
  exit 0
fi
exec /usr/bin/dpkg "$@"
EOF
cat >"$STUBS/id" <<'EOF'
#!/bin/sh
if [ "${1:-}" = -u ] && [ -n "${FAKE_UID:-}" ]; then
  echo "$FAKE_UID"
  exit 0
fi
exec /usr/bin/id "$@"
EOF
for t in wget curl; do
  printf '#!/bin/sh\necho "%s $*" >>"%s"\nexit 1\n' "$t" "$CALLS" >"$NONET/$t"
done
# A wget that logs the mode of the directory each download lands in.
cat >"$SPY/wget" <<EOF
#!/bin/sh
out=
prev=
for a; do
  [ "\$prev" = -O ] && out=\$a
  prev=\$a
done
[ -n "\$out" ] && echo "download-dir \$(stat -c %a "\$(dirname "\$out")")" >>"$CALLS"
exec /usr/bin/wget "\$@"
EOF
chmod 755 "$STUBS"/* "$NONET"/* "$SPY"/*
# A PATH without wget, so the curl branch runs.
NOWGET="$TMP/bin-nowget"
mkdir -p "$NOWGET"
for f in /usr/bin/* /usr/sbin/*; do
  n=${f##*/}
  [ "$n" = wget ] || [ -e "$NOWGET/$n" ] || ln -s "$f" "$NOWGET/$n"
done
SYS_PATH=/usr/sbin:/usr/bin:/sbin:/bin

# A key the user's own GnuPG trusts must not count: plant the other key in
# the throwaway HOME's default gpgv keyring.
mkdir -p "$TMP/home/.gnupg"
chmod 700 "$TMP/home/.gnupg"
GNUPGHOME=$OTHER_KEYS gpg --batch --export "$OTHER_FPR" >"$TMP/home/.gnupg/trustedkeys.gpg"

RUN_TMP="$TMP/run-tmp"
OUT="$TMP/out"
mkdir -p "$OUT"
# run_get <log name> <path dirs> <env assignments...>; rc in $RC, output in $OUT/<name>.log
run_get() {
  local name=$1 path=$2
  shift 2
  : >"$CALLS"
  rm -rf -- "$RUN_TMP"
  mkdir -p "$RUN_TMP"
  REQ_BEFORE=$(wc -l <"$HTTP_LOG")
  RC=0
  env -i PATH="$path" HOME="$TMP/home" TMPDIR="$RUN_TMP" LANG=C.UTF-8 "$@" \
    sh "$SCRIPT" </dev/null >"$OUT/$name.log" 2>&1 || RC=$?
  LOG="$OUT/$name.log"
}
run_local() { # run_local <name> <release dir> <env...>: loopback release + test key
  local name=$1 rel=$2
  shift 2
  run_get "$name" "$STUBS:$SYS_PATH" VR_IDE_RELEASE_URL="$URL/$rel" VR_IDE_TEST_KEY="$TEST_KEY" "$@"
}
no_sudo() { ! grep -qE '^(sudo|apt) ' "$CALLS"; }
tmp_clean() { [ -z "$(ls -A "$RUN_TMP")" ]; }
failed() { [ "$RC" -ne 0 ]; }
said() { grep -qE -- "$1" "$LOG"; }
# tail's output is captured first: with pipefail, `tail | grep -q` can fail when
# grep exits before tail has written everything (SIGPIPE).
fetched() { grep -q "GET /$1 " <<<"$(tail -n +"$((REQ_BEFORE + 1))" "$HTTP_LOG")"; }
fetched_nothing() { [ "$(wc -l <"$HTTP_LOG")" -eq "$REQ_BEFORE" ]; }
refused() { # refused <case> <reason pattern>: failed, said why, no sudo, temp dir gone
  check "$1: exits non-zero" failed
  check "$1: says why ($2)" said "$2"
  check "$1: no sudo / apt call" no_sudo
  check "$1: temp dir removed" tmp_clean
  if failed && said "$2" && no_sudo && tmp_clean; then :; else sed 's/^/      | /' "$LOG"; fi
}

# --- happy path (wget) ----------------------------------------------------------
run_get happy "$SPY:$STUBS:$SYS_PATH" VR_IDE_RELEASE_URL="$URL/good" VR_IDE_TEST_KEY="$TEST_KEY"
check "happy (wget): exits 0" test "$RC" -eq 0
[ "$RC" -eq 0 ] || sed 's/^/      | /' "$LOG"
sudo_line=$(grep '^sudo ' "$CALLS" || true)
abs_deb_call() { [[ $sudo_line =~ ^sudo\ apt\ install\ -y\ $RUN_TMP/[^/\ ]+/$DEB_NAME$ ]]; }
check "happy: one call 'sudo apt install -y <abs temp path>/$DEB_NAME'" abs_deb_call
check "happy: exactly one sudo call" test "$(grep -c '^sudo ' "$CALLS")" = 1
check "happy: the .deb apt gets is the released one (sha256)" grep -q "^deb-at-call $DEB_SHA " "$CALLS"
check "happy: _apt can read it (file 644, dir 755)" grep -q "^deb-at-call $DEB_SHA file=644 dir=755\$" "$CALLS"
private_downloads() {
  [ "$(grep -c '^download-dir ' "$CALLS")" = 3 ] && ! grep '^download-dir ' "$CALLS" | grep -vqx 'download-dir 700'
}
check "happy: all three downloads land in a private temp dir (mode 700)" private_downloads
check "happy: temp dir removed" tmp_clean
check "happy: says what it installed" said "installed vr-ide $VER"
check "happy: names the update command" said "vr-ide-update"
check "happy: says sudo may ask for the password before apt runs" said "installing vr-ide $VER \(sudo apt install; sudo may ask for your password\)"
check "happy: fetched SHA256SUMS, SHA256SUMS.asc and the .deb" \
  eval 'fetched good/SHA256SUMS && fetched good/SHA256SUMS.asc && fetched good/'"$DEB_NAME"

# --- happy path (curl, no wget on PATH) ---------------------------------------
run_get happy-curl "$STUBS:$NOWGET" VR_IDE_RELEASE_URL="$URL/good" VR_IDE_TEST_KEY="$TEST_KEY"
check "happy (curl only): exits 0" test "$RC" -eq 0
[ "$RC" -eq 0 ] || sed 's/^/      | /' "$LOG"
check "happy (curl only): apt gets the released .deb" grep -q "^deb-at-call $DEB_SHA " "$CALLS"
check "happy (curl only): fetched the .deb" fetched "good/$DEB_NAME"
check "happy (curl only): temp dir removed" tmp_clean

# --- update paths -------------------------------------------------------------
run_local uptodate good FAKE_INSTALLED="$VER"
check "up to date: exits 0" test "$RC" -eq 0
check "up to date: says already up to date" said "vr-ide $VER is already up to date"
check "up to date: no sudo / apt call" no_sudo
not_fetched_deb() { ! fetched "good/$DEB_NAME"; }
check "up to date: the .deb is not downloaded" not_fetched_deb
check "up to date: temp dir removed" tmp_clean

run_local older good FAKE_INSTALLED=0.8.0-1
check "older installed: exits 0" test "$RC" -eq 0
abs_deb_call_now() { sudo_line=$(grep '^sudo ' "$CALLS" || true) && abs_deb_call; }
check "older installed: installs the latest (sudo apt install)" abs_deb_call_now
check "older installed: says it updates 0.8.0-1 to $VER" said "updating vr-ide 0.8.0-1 to $VER"

# Debian ordering, not string ordering: 0.10.0 is newer than 0.9.0.
run_local newer good FAKE_INSTALLED=0.10.0-1
check "newer installed (0.10.0-1 > $VER): exits 0" test "$RC" -eq 0
check "newer installed: says the installed one is newer" said "newer"
check "newer installed: no sudo / apt call" no_sudo
check "newer installed: the .deb is not downloaded" not_fetched_deb
check "newer installed: temp dir removed" tmp_clean

# --- refusals: nothing reaches sudo -------------------------------------------
run_local badsig badsig
refused "SHA256SUMS changed after signing" "signature"
run_local otherkey otherkey
refused "signed by another key (also in ~/.gnupg/trustedkeys.gpg)" "signature"
run_local nosig nosig
refused "no SHA256SUMS.asc" "download"
run_local badsum badsum
refused "wrong sha256 for the .deb" "sha256"
run_local nodeb nodeb
refused ".deb missing from SHA256SUMS" "no vr-ide .deb"
run_local twodebs twodebs
refused "two .deb files in SHA256SUMS" "more than one"
run_local pathdeb pathdeb
refused ".deb name with a path in SHA256SUMS" "no vr-ide .deb"
run_local wrongpkg wrongpkg
refused "signed .deb that holds another package" "is not vr-ide $VER for amd64"
run_local missingdeb missingdeb
refused ".deb download fails" "download"
run_local empty empty
refused "release without files (download fails)" "download"
run_local apt-fails good FAKE_SUDO_RC=100
check "apt fails: exits non-zero" failed
check "apt fails: says apt could not install" said "apt could not install"
check "apt fails: temp dir removed" tmp_clean

# Offline: every download fails; nothing is installed, the reason is printed.
run_get offline "$NONET:$STUBS:$SYS_PATH" VR_IDE_RELEASE_URL="$URL/good" VR_IDE_TEST_KEY="$TEST_KEY"
refused "offline (wget fails)" "download of .*SHA256SUMS failed \(network down"

run_local arm64 good FAKE_ARCH=arm64
refused "non-amd64 system" "amd64"
check "non-amd64 system: nothing downloaded" fetched_nothing

run_local root good FAKE_UID=0
refused "run as root" "root"
check "run as root: nothing downloaded" fetched_nothing

# --- seams ------------------------------------------------------------------
# The test key is honoured only for a loopback base URL: with the official URL
# (the default) it is refused before any download, so it can never replace the
# pinned key on a real run. The wget/curl stubs fail if anything is fetched.
run_get key-seam-official "$NONET:$STUBS:$SYS_PATH" VR_IDE_TEST_KEY="$TEST_KEY"
refused "test key with the official URL" "VR_IDE_TEST_KEY"
no_download() { ! grep -qE '^(wget|curl) ' "$CALLS"; }
check "test key with the official URL: no download attempted" no_download
run_get key-seam-official-explicit "$NONET:$STUBS:$SYS_PATH" \
  VR_IDE_RELEASE_URL="$OFFICIAL_URL" VR_IDE_TEST_KEY="$TEST_KEY"
refused "test key with the official URL given explicitly" "VR_IDE_TEST_KEY"
check "  ... no download attempted" no_download
run_get other-url "$NONET:$STUBS:$SYS_PATH" VR_IDE_RELEASE_URL=https://example.invalid/x
refused "base URL that is neither official nor loopback" "VR_IDE_RELEASE_URL"
check "  ... no download attempted" no_download
run_get other-url-key "$NONET:$STUBS:$SYS_PATH" \
  VR_IDE_RELEASE_URL=http://127.0.0.1.example.invalid/x VR_IDE_TEST_KEY="$TEST_KEY"
refused "look-alike loopback URL with a test key" "VR_IDE_RELEASE_URL"
check "  ... no download attempted" no_download
# The official URL with nothing else set: the default run downloads from it
# (the no-network stubs fail), so it is the address the script really uses.
run_get official-default "$NONET:$STUBS:$SYS_PATH"
check "default run downloads $OFFICIAL_URL/SHA256SUMS" grep -qF "$OFFICIAL_URL/SHA256SUMS" "$CALLS"
check "  ... and stops at the failed download without sudo" no_sudo
# Without the test key, the pinned (real) key is used even for a loopback URL:
# a release signed by the throwaway key is refused.
run_get pinned-default "$STUBS:$SYS_PATH" VR_IDE_RELEASE_URL="$URL/good"
refused "loopback release without the test key (pinned key used)" "signature"

stop_http

echo
if [ "$FAILS" -ne 0 ]; then
  echo "FAIL: $FAILS check(s) failed (rerun with VR_IDE_GET_KEEP=1 to keep logs)"
  exit 1
fi
echo "PASS"
