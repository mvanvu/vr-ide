# Window tests

A script opens the real vr-ide window on a hidden screen and drives it with a fake mouse and keyboard. It is not part of `cargo test`.

## Run it

    bash tests/window/run.sh [path/to/vr-ide]

Without a path it builds the debug binary first.

## What you need

Xvfb, xdotool, xclip, ImageMagick and x11-utils. If one is missing, the script prints the install line and exits with 2.

## What it checks

- Plain drag selects text in a shell.
- Shift+drag selects while a program reads the mouse.
- Selected text lands in both the clipboard and the primary selection.
- Copy with Ctrl+Shift+C works.
- The mouse wheel scrolls back and forth.
- Ctrl+click on a link opens it.

Each check prints one line, `ok` or `FAIL`. The exit status is 0 when all checks passed and 1 when any failed.

## Useful settings

- `VR_IDE_BIN`: the binary to run.
- `VR_IDE_WINDOW_ART`: where failure screenshots go.
- `VR_IDE_WINDOW_KEEP=1`: keep the temp folder.
- `VR_IDE_WINDOW_CELL_W`, `VR_IDE_WINDOW_ROW_PITCH`, `VR_IDE_WINDOW_ORIGIN_X`, `VR_IDE_WINDOW_ORIGIN_Y`: give the terminal grid in pixels and skip the measuring step.
