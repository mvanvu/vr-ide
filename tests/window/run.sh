#!/usr/bin/env bash
# Real-window test of the integrated terminal: vr-ide's own window runs on a private Xvfb
# display and is driven with xdotool (mouse, keys, wheel); copies are read back with xclip.
# Opt-in: it is not part of `cargo test`.
#
# Usage: bash tests/window/run.sh [path/to/vr-ide]
#
#   VR_IDE_BIN=path     the binary when no argument gives it (default: build `-p vr-ide`, debug)
#   VR_IDE_WINDOW_ART=dir          where failure screenshots go (default: a folder in the temp dir,
#                       kept and printed when it holds files)
#   VR_IDE_WINDOW_CELL_W / VR_IDE_WINDOW_ROW_PITCH / VR_IDE_WINDOW_ORIGIN_X / VR_IDE_WINDOW_ORIGIN_Y
#                       skip the calibration and give the terminal grid by hand (pixels:
#                       cell width, row pitch, left edge, top edge of terminal row 0)
#   VR_IDE_WINDOW_KEEP=1  keep the temp dir
#
# Needs Xvfb, xdotool, xclip and ImageMagick (import, convert). When one is missing the one
# install line is printed and the exit status is 2 (the run is pending, not failed).
#
# One result line per check ("ok" / "FAIL"); exit 1 when any check failed.
#
# Checks (D-UX4-3: plain drag goes to a program that reports the mouse; Shift+drag always
# selects; no reporting: plain drag selects; U1: copy-on-select to CLIPBOARD and PRIMARY):
#   a1  drag across two lines            -> CLIPBOARD and PRIMARY hold both lines exactly
#   a2  drag across a wrapped long line  -> one line, no newline inside the wrap
#   a3  drag over wide CJK characters    -> the characters exactly
#   b   selection made in scrollback, more output arrives -> ctrl+shift+c gives the same text
#   c1  mouse reporting on, plain drag   -> the program receives mouse bytes
#   c2  mouse reporting on, Shift+drag   -> text is selected, the program receives nothing
#   c3  full-screen app (alternate screen) with mouse reporting on, Shift+drag -> selects
#   d   ctrl+shift+c                     -> the selection reaches CLIPBOARD again
#   e   wheel up / down                  -> the view scrolls away and back
#   f   ctrl+click on a URL              -> the opener (a stub xdg-open on PATH) gets the URL
set -uo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
REPO=$(cd "$HERE/../.." && pwd -P)

missing=()
for tool in Xvfb xdotool xclip import convert xdpyinfo; do
    command -v "$tool" >/dev/null || missing+=("$tool")
done
if [ ${#missing[@]} -gt 0 ]; then
    printf 'missing: %s\n' "${missing[*]}" >&2
    printf 'install with: sudo apt install xvfb xdotool xclip imagemagick x11-utils\n' >&2
    exit 2
fi

TMP=$(mktemp -d "${TMPDIR:-/tmp}/vr-ide-win.XXXXXX")
ART=${VR_IDE_WINDOW_ART:-$TMP/shots}
mkdir -p "$ART" "$TMP/home" "$TMP/work" "$TMP/bin" "$TMP/run"
chmod 700 "$TMP/run"
XVFB_PID=
IDE_PID=
FAILS=0
DISPLAY_NUM=
CURRENT=setup
LAST_GOT=

stop_proc() { # stop_proc <pid>: TERM, check for up to 3 s, then KILL (vr-ide may ignore TERM while idle)
    local pid=$1 i
    kill "$pid" 2>/dev/null || return 0
    for i in $(seq 30); do
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
    done
    if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid" 2>/dev/null; fi
    wait "$pid" 2>/dev/null
    return 0
}

cleanup() {
    if [ -n "$IDE_PID" ]; then stop_proc "$IDE_PID"; fi
    if [ -n "$XVFB_PID" ]; then stop_proc "$XVFB_PID"; fi
    if [ -n "${VR_IDE_WINDOW_KEEP:-}" ]; then
        printf 'kept %s\n' "$TMP"
    elif [ -n "$(ls -A "$ART" 2>/dev/null)" ]; then
        printf 'screenshots in %s\n' "$ART"
        [ "$ART" = "$TMP/shots" ] || rm -rf "$TMP"
        # the temp dir holding the shots stays; everything else in it is small
    else
        rm -rf "$TMP"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

ok() { printf 'ok    %s\n' "$*"; }
shot() { [ -n "$DISPLAY_NUM" ] && import -display "$DISPLAY_NUM" -window root "$ART/fail-$1.png" 2>/dev/null; true; }
fail() {
    printf 'FAIL  %s\n' "$*"
    FAILS=$((FAILS + 1))
    shot "$CURRENT"
}
die() {
    printf 'error: %s\n' "$*" >&2
    shot setup
    [ -f "$TMP/ide.log" ] && tail -n 5 "$TMP/ide.log" >&2
    exit 1
}

# ---- binary -----------------------------------------------------------------------------
BIN=${1:-${VR_IDE_BIN:-}}
if [ -z "$BIN" ]; then
    (cd "$REPO" && cargo build -p vr-ide) >&2 || die "cargo build failed"
    BIN=${CARGO_TARGET_DIR:-$REPO/target}/debug/vr-ide
fi
[ -x "$BIN" ] || die "no vr-ide binary at $BIN"

# ---- display ----------------------------------------------------------------------------
for n in $(seq 90 199); do
    if [ -e "/tmp/.X$n-lock" ] || [ -e "/tmp/.X11-unix/X$n" ]; then continue; fi
    Xvfb ":$n" -screen 0 1280x800x24 -nolisten tcp >"$TMP/xvfb.log" 2>&1 &
    XVFB_PID=$!
    for _ in $(seq 50); do
        if xdpyinfo -display ":$n" >/dev/null 2>&1; then DISPLAY_NUM=":$n"; break; fi
        kill -0 "$XVFB_PID" 2>/dev/null || break
        sleep 0.1
    done
    [ -n "$DISPLAY_NUM" ] && break
    kill "$XVFB_PID" 2>/dev/null
    wait "$XVFB_PID" 2>/dev/null
    XVFB_PID=
done
[ -n "$DISPLAY_NUM" ] || die "no Xvfb display came up"
export DISPLAY="$DISPLAY_NUM"

# ---- sandboxed home, stub opener ----------------------------------------------------------
printf "PS1='\$ '\n" >"$TMP/home/.bashrc"
cat >"$TMP/bin/xdg-open" <<STUB
#!/bin/sh
printf '%s\n' "\$1" >> "$TMP/opened"
STUB
chmod +x "$TMP/bin/xdg-open"

env -i HOME="$TMP/home" PATH="$TMP/bin:/usr/local/bin:/usr/bin:/bin" DISPLAY="$DISPLAY_NUM" \
    SHELL=/bin/bash LANG=C.UTF-8 TERM=xterm-256color XDG_RUNTIME_DIR="$TMP/run" \
    WINIT_UNIX_BACKEND=x11 \
    "$BIN" --foreground "$TMP/work" >"$TMP/ide.log" 2>&1 &
IDE_PID=$!
WIN=$(timeout 40 xdotool search --sync --onlyvisible --pid "$IDE_PID" 2>/dev/null | head -n1)
[ -n "$WIN" ] || die "the vr-ide window did not appear"
xdotool windowmove "$WIN" 0 0 windowsize "$WIN" 1200 760 windowfocus "$WIN" 2>/dev/null
sleep 1.5
xdotool mousemove 600 400
kill -0 "$IDE_PID" 2>/dev/null || die "vr-ide exited at start"

# ---- helpers ------------------------------------------------------------------------------
# Command lines are typed as ". <script file>" so only short plain ASCII goes through xdotool.
type_line() {
    xdotool type --delay 15 -- "$1"
    xdotool key Return
}
run_script() { # run_script <name> (the body is on stdin)
    cat >"$TMP/$1.sh"
    type_line ". $TMP/$1.sh"
}
wait_file() { # wait_file <path> [seconds]
    local i
    for i in $(seq $((${2:-10} * 10))); do
        [ -e "$1" ] && return 0
        sleep 0.1
    done
    return 1
}
wait_size() { # wait_size <path> <bytes> [seconds]: the file holds at least that many bytes
    local i
    for i in $(seq $((${3:-8} * 10))); do
        [ "$(stat -c %s "$1" 2>/dev/null || echo 0)" -ge "$2" ] && return 0
        sleep 0.1
    done
    return 1
}
clip() { xclip -o -selection "$1" 2>/dev/null; }
set_sentinel() {
    printf SENTINEL | xclip -i -selection clipboard
    printf SENTINEL | xclip -i -selection primary
}
trimmed() { sed -e 's/[[:space:]]*$//'; }
wait_clip() { # wait_clip <selection> <expected> [seconds]: bounded wait, line-end blanks ignored
    local i
    for i in $(seq $((${3:-5} * 10))); do
        LAST_GOT=$(clip "$1" | trimmed)
        [ "$LAST_GOT" = "$2" ] && return 0
        sleep 0.1
    done
    return 1
}
snap_bbox() { # bounding box "WxH+X+Y" of the magenta marker on screen
    import -display "$DISPLAY_NUM" -window root "$TMP/cal.png" 2>/dev/null
    convert "$TMP/cal.png" -fill white -opaque '#ff00ff' -fill black +opaque white \
        -format '%@' info: 2>/dev/null
}
parse_bbox() { # parse_bbox <WxH+X+Y> -> BW BH BX BY
    local b=$1
    BW=${b%%x*}
    b=${b#*x}
    BH=${b%%+*}
    b=${b#*+}
    BX=${b%%+*}
    BY=${b#*+}
}
region_hash() { # region_hash <x> <y> <w> <h>
    import -display "$DISPLAY_NUM" -window root -crop "$3x$4+$1+$2" +repage rgb:- 2>/dev/null | md5sum
}

chord() { # chord <key> <modifier>...: the modifiers are held with pauses; a bare "ctrl+x" call is dropped by the window
    local key=$1 m
    shift
    for m in "$@"; do
        xdotool keydown "$m"
        sleep 0.1
    done
    xdotool key "$key"
    sleep 0.1
    for m in "$@"; do xdotool keyup "$m"; done
    sleep 0.3
}
toggle_terminal() { # ctrl+` shows or hides the terminal panel
    chord grave ctrl
    sleep 0.8
}

calibrate() {
    cat >"$TMP/cal0.sh" <<'CAL'
clear; printf '\033[38;2;255;0;255m'; printf '\342\226\210%.0s' $(seq 20); printf '\033[0m\n'
CAL
    cat >"$TMP/cal4.sh" <<'CAL'
clear; printf '\n\n\n\n\033[38;2;255;0;255m'; printf '\342\226\210%.0s' $(seq 20); printf '\033[0m\n'
CAL
    local b0 b4 h0
    type_line ". $TMP/cal0.sh"
    sleep 0.8
    b0=$(snap_bbox)
    if [ -z "$b0" ] || [ "$b0" = "0x0+0+0" ]; then return 1; fi
    parse_bbox "$b0"
    ORIGIN_X=$BX
    ORIGIN_Y=$BY
    CELL_W=$((BW / 20))
    h0=$BH
    type_line ". $TMP/cal4.sh"
    sleep 0.8
    b4=$(snap_bbox)
    if [ -z "$b4" ] || [ "$b4" = "0x0+0+0" ]; then return 1; fi
    parse_bbox "$b4"
    ROW_PITCH=$(((BY - ORIGIN_Y) / 4))
    [ "$ROW_PITCH" -ge "$h0" ] || ROW_PITCH=$h0
    [ "$CELL_W" -gt 2 ] && [ "$ROW_PITCH" -gt 4 ]
}

if [ -n "${VR_IDE_WINDOW_CELL_W:-}" ]; then
    CELL_W=$VR_IDE_WINDOW_CELL_W
    ROW_PITCH=${VR_IDE_WINDOW_ROW_PITCH:?}
    ORIGIN_X=${VR_IDE_WINDOW_ORIGIN_X:?}
    ORIGIN_Y=${VR_IDE_WINDOW_ORIGIN_Y:?}
else
    # ctrl+` opens the terminal panel; when it was already open that closed it,
    # so one more press is tried.
    CURRENT=open-terminal
    toggle_terminal
    if ! calibrate; then
        toggle_terminal
        calibrate || die "the terminal panel did not show the calibration marker"
    fi
    # The panel may still be settling during the first measurement: measure again.
    calibrate || die "the second calibration failed"
fi
printf 'grid: cell %spx wide, row pitch %spx, row 0 at %s,%s\n' \
    "$CELL_W" "$ROW_PITCH" "$ORIGIN_X" "$ORIGIN_Y"

px() { echo $((ORIGIN_X + $1 * CELL_W + CELL_W / 2)); }   # x of the middle of column $1
py() { echo $((ORIGIN_Y + $1 * ROW_PITCH + ROW_PITCH / 2)); } # y of the middle of row $1

drag() { # drag <col1> <row1> <col2> <row2>: press, move in steps, release
    local x1 y1 x2 y2 i
    x1=$(px "$1") y1=$(py "$2") x2=$(px "$3") y2=$(py "$4")
    xdotool mousemove "$x1" "$y1"
    sleep 0.1
    xdotool mousedown 1
    for i in 1 2 3 4; do
        xdotool mousemove $((x1 + (x2 - x1) * i / 4)) $((y1 + (y2 - y1) * i / 4))
        sleep 0.05
    done
    sleep 0.1
    xdotool mouseup 1
}
shift_drag() {
    xdotool keydown shift
    sleep 0.1
    drag "$@"
    xdotool keyup shift
}
fresh() { # fresh <name>: start a check with a known clipboard
    CURRENT=$1
    set_sentinel
}

# ---- a1: two lines ----------------------------------------------------------------------
fresh a1
run_script a1 <<'S'
clear; printf 'alpha bravo charlie\ndelta echo foxtrot\nnext line three\n'
S
sleep 0.6
want=$'alpha bravo charlie\ndelta echo foxtrot'
drag 0 0 60 1
if wait_clip clipboard "$want"; then
    got_c=1
else
    got_c=0
    msg_c=$LAST_GOT
fi
if wait_clip primary "$want" && [ "$got_c" = 1 ]; then
    ok "a1 drag across two lines copies both lines to CLIPBOARD and PRIMARY"
else
    fail "a1 drag across two lines: clipboard '${msg_c:-as expected}', primary '$LAST_GOT'"
fi

# ---- a2: wrapped long line ---------------------------------------------------------------
fresh a2
run_script a2 <<'S'
clear; i=1; while [ $i -le 120 ]; do printf 'w%03d ' $i; i=$((i+1)); done; printf '\n'
S
sleep 0.6
drag 0 0 60 1
sleep 0.5
got=$(clip clipboard | trimmed)
if [ ${#got} -gt 20 ] && [[ "$got" != *$'\n'* ]] && [[ "$got" == "w001 w002 "* ]]; then
    ok "a2 drag across a wrapped line copies it without a newline at the wrap"
else
    fail "a2 wrapped line: got '$got'"
fi

# ---- a3: wide characters -----------------------------------------------------------------
fresh a3
run_script a3 <<'S'
clear; printf '日本語のテキスト end\nsecond\n'
S
sleep 0.6
drag 0 0 60 0
if wait_clip clipboard '日本語のテキスト end'; then
    ok "a3 drag over wide CJK characters copies them exactly"
else
    fail "a3 CJK: got '$LAST_GOT'"
fi

# ---- b: selection in scrollback, then more output -----------------------------------------
fresh b
rm -f "$TMP/done_b"
run_script b <<S
clear; seq -f 'row %g' 1 120; sleep 6; seq -f 'new %g' 1 80; touch $TMP/done_b
S
sleep 1.2
xdotool mousemove "$(px 10)" "$(py 5)"
for _ in 1 2 3 4 5 6; do
    xdotool click 4
    sleep 0.05
done
sleep 0.3
drag 0 1 30 2
sleep 0.4
before=$(clip clipboard | trimmed)
if ! [[ "$before" =~ ^row\ [0-9]+$'\n'row\ [0-9]+$ ]]; then
    fail "b selection in scrollback: got '$before'"
elif ! wait_file "$TMP/done_b" 15; then
    fail "b the command that prints more output did not finish"
else
    sleep 0.5
    set_sentinel
    chord c ctrl shift
    if wait_clip clipboard "$before"; then
        ok "b selection in scrollback is unchanged after more output arrived"
    else
        fail "b after more output: wanted '$before', got '$LAST_GOT'"
    fi
fi
sleep 0.3

# ---- c1 / c2: a program that reports the mouse ---------------------------------------------
fresh c2
rm -f "$TMP/mouse.out"
run_script c <<S
clear; printf 'SHIFTLINE one\n'; printf '\033[?1000h\033[?1006h'; stty -icanon -echo min 1
head -c 4 > $TMP/mouse.out; stty sane; printf '\033[?1000l\033[?1006l'; touch $TMP/done_c
S
sleep 0.8
shift_drag 0 0 40 0
if wait_clip clipboard "SHIFTLINE one" && [ "$(stat -c %s "$TMP/mouse.out" 2>/dev/null || echo 0)" = 0 ]; then
    ok "c2 Shift+drag over a mouse-reporting program selects and sends it nothing"
else
    fail "c2 Shift+drag: clipboard '$LAST_GOT', program got $(stat -c %s "$TMP/mouse.out" 2>/dev/null || echo 0) bytes"
fi
CURRENT=c1
drag 0 3 20 4
if wait_size "$TMP/mouse.out" 4 8 && head -c 2 "$TMP/mouse.out" | grep -q $'^\033\\['; then
    ok "c1 plain drag over a mouse-reporting program sends it mouse bytes"
else
    fail "c1 plain drag: the program got $(stat -c %s "$TMP/mouse.out" 2>/dev/null || echo 0) bytes"
fi
wait_file "$TMP/done_c" 5
chord u ctrl
sleep 0.2

# ---- c3: full-screen app on the alternate screen, mouse reporting on ------------------------
fresh c3
rm -f "$TMP/tui.out" "$TMP/done_c3"
run_script c3 <<S
printf '\033[?1049h\033[2J\033[H'; printf 'TUILINE alpha\nTUILINE beta\n'
printf '\033[?1000h\033[?1002h\033[?1006h'; stty -icanon -echo min 1
head -c 4 > $TMP/tui.out
stty sane; printf '\033[?1006l\033[?1002l\033[?1000l\033[?1049l'; touch $TMP/done_c3
S
sleep 0.8
shift_drag 0 0 40 1
if wait_clip clipboard $'TUILINE alpha\nTUILINE beta' && [ "$(stat -c %s "$TMP/tui.out" 2>/dev/null || echo 0)" = 0 ]; then
    ok "c3 Shift+drag over a full-screen mouse app selects and copies its text"
else
    fail "c3 Shift+drag in a full-screen app: clipboard '$LAST_GOT', app got $(stat -c %s "$TMP/tui.out" 2>/dev/null || echo 0) bytes"
fi
drag 0 3 20 4 # release the program
wait_file "$TMP/done_c3" 5
chord u ctrl
sleep 0.2

# ---- d: ctrl+shift+c -------------------------------------------------------------------
fresh d
run_script d <<'S'
clear; printf 'copy me please\nsecond row\n'
S
sleep 0.6
drag 0 0 40 0
wait_clip clipboard 'copy me please' >/dev/null
set_sentinel
chord c ctrl shift
if wait_clip clipboard 'copy me please'; then
    ok "d ctrl+shift+c copies the selection to CLIPBOARD"
else
    fail "d ctrl+shift+c: got '$LAST_GOT'"
fi

# ---- e: wheel ----------------------------------------------------------------------------
CURRENT=e
run_script e <<'S'
clear; seq -f 'wheel %g' 1 150
S
sleep 1
rx=$ORIGIN_X ry=$ORIGIN_Y rw=$((CELL_W * 8)) rh=$((ROW_PITCH * 4))
h0=$(region_hash "$rx" "$ry" "$rw" "$rh")
xdotool mousemove "$(px 10)" "$(py 6)"
for _ in 1 2 3 4 5; do
    xdotool click 4
    sleep 0.05
done
sleep 0.4
h1=$(region_hash "$rx" "$ry" "$rw" "$rh")
for _ in $(seq 40); do
    xdotool click 5
    sleep 0.02
done
sleep 0.4
h2=$(region_hash "$rx" "$ry" "$rw" "$rh")
if [ "$h0" != "$h1" ] && [ "$h0" = "$h2" ]; then
    ok "e wheel up scrolls the view away and wheel down brings it back"
else
    fail "e wheel: up changed the view: $([ "$h0" != "$h1" ] && echo yes || echo no); back at the bottom: $([ "$h0" = "$h2" ] && echo yes || echo no)"
fi

# ---- f: ctrl+click on a URL --------------------------------------------------------------
CURRENT=f
rm -f "$TMP/opened"
run_script f <<'S'
clear; printf 'see https://example.test/vr-ide-window end\n'
S
sleep 0.6
xdotool mousemove "$(px 2)" "$(py 0)"
xdotool keydown ctrl
sleep 0.1
xdotool mousemove "$(px 10)" "$(py 0)"
sleep 0.2
xdotool mousemove "$(px 12)" "$(py 0)"
sleep 0.2
xdotool click 1
sleep 0.1
xdotool keyup ctrl
if wait_file "$TMP/opened" 5 && [ "$(cat "$TMP/opened")" = "https://example.test/vr-ide-window" ]; then
    ok "f ctrl+click on a URL hands it to the opener"
else
    fail "f link click: opener got '$(cat "$TMP/opened" 2>/dev/null)'"
fi

echo
if [ "$FAILS" -eq 0 ]; then
    echo "all checks passed"
else
    echo "$FAILS check(s) failed"
    exit 1
fi
