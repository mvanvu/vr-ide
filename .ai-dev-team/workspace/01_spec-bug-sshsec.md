# Bug spec — SSH section missing in the explorer after a connect (BUG-SSHSEC)

has_ui: true (tui) · security_sensitive: false (connect flow already threat-modelled: 02_threat-model-remote.md; no new trust boundary)

## Report (user, 2026-12-09)
The user connects to a server with SSH: Connect to Host… (ctrl+f1 / `/remote`). The login succeeds, but the
explorer shows no `SSH: <target>` section, so the place cannot be used or forgotten (SSH: Forget Target… needs the
section's right-click menu or an SSH place in the window). Running build: ~/.cargo/bin/vr-ide built 2026-12-09 09:41
from master 0712996, started as `vr-ide --reload`.

## Expected
- AC-1: after a successful login and folder pick, the window gains the place: an `SSH: <target>` section in the
  explorer with the picked folders, the status row shows `SSH: <target>` (docs/remote.md, README "Remote workspace
  over SSH").
- AC-2: every way a connect can end without adding a place (no folder opened, picker cancelled, open failed, place
  refused) tells the user why in one notice; none ends silently.
- AC-3: a regression test reproduces the reported path (red before the fix, green after).
- AC-4: SSH: Forget Target… is reachable for every target vr-ide keeps (section menu once the section shows).

## Known code facts (leader, not a diagnosis)
- remote/mod.rs poll_handover: `(None, None) => end_handover(app, false)` ends a connect with no opened folder and no
  notice.
- places.rs add_ssh → place_up; explorer sections come from commands/explorer.rs sync_places.

## Reproduction
Unknown yet: the developer reproduces first (real ssh to a local sshd, separate vr-ide instance — the installed copy
hosts this session).
