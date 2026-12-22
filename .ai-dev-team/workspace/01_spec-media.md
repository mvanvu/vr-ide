# Spec — image and video preview from the explorer

- has_ui: true (vr-ide's own window; --tui too)
- security_sensitive: true (untrusted media files are decoded, outside programs are started)
- USER-3: no design round

## Goal
Opening an image or a video from the explorer shows it in an editor tab instead of the "binary file" error.

## Behaviour
Formats: images png, jpg/jpeg, gif (animated), webp, bmp, ico, svg (drawn as a picture); videos mp4, m4v, mov, webm, mkv, avi (cover picture only). A .ts file stays TypeScript.

- AC-1 Given an image file, when it is opened (explorer Enter/click, file palette, link, command line, session restore), then a tab with its name shows the picture, fitted to the editor area without enlarging it past 100 %, aspect ratio kept.
- AC-2 In the window the picture is drawn with real pixels; popups, menus, dialogs, panel borders and gaps stay on top of it. With --tui it is drawn with half-block cells in the theme's colour depth.
- AC-3 One info line shows pixel size, format, file size and zoom; for a video its pixel size and length when known.
- AC-4 Image keys, active only while the media tab has the focus: + / - zoom, 0 fit, 1 100 %, arrows pan. Mouse: wheel zooms, drag pans.
- AC-5 Animated GIF plays in a loop. A hidden or inactive tab neither decodes nor wakes the event loop.
- AC-6 Given a video, when it is opened, then the tab shows its first frame as a still cover and a clickable link "Open in the player on this computer"; Enter, or a click on the link or the cover, opens the file in the desktop's default player through the existing opener (xdg-open). vr-ide itself never plays video. A failed opener shows a plain message.
- AC-7 The cover is made with ffmpeg only when it is already on the machine; without it (or when it fails) the tab shows the file name, size and the player link, not an error. The deb package does not depend on, recommend or suggest ffmpeg.
- AC-8 A broken, unsupported or too large file shows a plain message inside the tab; nothing hangs or crashes, and typing stays responsive while a file loads (no decoding on the UI thread).
- AC-9 A media tab can never change its file: typing, paste, cut, save, save all, format, replace, undo and recovery leave the bytes on disk identical; a media tab is never "modified", never in crash recovery, never blocks quitting. Save As from a media tab is refused with a message.
- AC-10 SSH workspace: images and videos up to the existing remote read limit (16 MiB) open from the server; a larger one says it is too large. A remote video is copied to a file private to the user for the cover and the player; the copy stays while the IDE runs (the player may still read it) and is removed when the IDE ends; leftovers of a crashed run are removed at a later start.
- AC-11 When the file changes on disk the tab shows the new content; when it is deleted the tab keeps the last picture and is marked as deleted like other tabs.
- AC-12 Closing the tab, switching workspace or quitting ends an ffmpeg process still making a cover; the user's own player is never ended by vr-ide.
- AC-13 All text is in both interface languages; README / docs list the feature in plain language (USER-25).
- AC-14 An SVG opens as a picture. "Open as text" (explorer right-click menu, command palette, clickable label on the info line of an SVG tab) opens the same file in the text editor; an SVG open as text has "Open as picture" in the palette. Session restore keeps which of the two it was. Search results and links that point to a line in an SVG open it as text at that line.

## Out of scope
Playing video inside vr-ide, sound, editing pictures, thumbnails in the tree, picture diffs in the changes review, kitty / sixel protocols.

## Decisions
- D-MP-1 (leader) A click opens the preview as a normal tab; no separate preview pane.
- D-MP-2 (user, 2026-12-22) A video shows only a first-frame cover and a link to the player on the computer; ffmpeg is not added to the package, only used when already present.
- D-MP-3 (user, 2026-12-22) SVG opens as a picture; text editing stays reachable through "Open as text" (AC-14, leader).
- D-MP-4 (leader) --tui uses half blocks only.
- D-MP-5 (leader) Fit never enlarges a small picture; zoom range 10 %–1600 %; from 200 % up pixels stay sharp (nearest), below that smooth.
