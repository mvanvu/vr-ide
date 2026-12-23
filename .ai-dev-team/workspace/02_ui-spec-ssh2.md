# UI Spec: REQ-SSH2 — SSH as an explorer tool

Status: v2, fix round 1 for approval (D-SSH2-2: an opus reviewer approves in the user's place; D-SSH2-4 records the
SEC-S2-17 keyboard reading and the v1 rulings). Nothing is built before approval (DESIGN-3, DESIGN-5).
Inputs: 01_spec-ssh2.md (AC-1..14), 02_threat-model-ssh2.md (SEC-S2-1..30), review_SSH2-DESIGN.md (v1 findings),
00_research-ssh2.md §1-§2, 00_research/ux-ssh2.md, decisions D-SSH2-1..4, docs/keymap.md.
Skills: ai-dev-team:ui-ux-design (design-gate.md, authentic-design.md, ease-of-use.md).
platforms: vr-ide's own native window and `--tui` (ratatui cells; same layout in both).

> **Amended 2026-12-23 (FIX5).** Where the text below differs, this holds: after a drop nothing reconnects by itself, vr-ide asks "Reconnect" / "Not now" (D-FIX5-4, replaces F8); a place that is down or reconnecting shows only its row, not the remembered folder rows (D-FIX5-5, replaces S1-e); "Reconnect" goes to the server that dropped, an edit counts from the next Connect (D-FIX5-6, D-FIX5-12).

## Rules applied

- USER-5 (rewritten, user 2026-11-28 12:04, full text): "vr-ide's own window is the reference for keys. One key per
  command, no alternative/fallback keys. No key the desktop itself takes before the app sees it (super and super+
  chords, alt+tab, alt+f4, ctrl+alt+arrows, and the other GNOME desktop shortcuts listed in docs/keymap.md). The old
  exclusions that came from GNOME Terminal / VTE or legacy terminals (ctrl+shift+<letter>, ctrl+PageUp/PageDown, F10,
  F11, alt chords, ctrl+plus/minus/0, NUL-sharing keys, …) no longer apply. `--tui` is a secondary mode: a key its
  terminal cannot send is reached through f1 (command palette), never through an extra key. Never ask the user to pick
  keys; propose the set, apply it, show the table."
  Here: no new key at all. SSH tabs reuse the `[terminal]` keys with their meaning on the tab's connection (S6-d).
  The way out of an SSH tab is f1 or a click, never an added key. The keymap.md edits are listed in §K for the build.
- USER-13: every choice below that code can make is made by code (list in §U); the model is never asked.
- USER-21: neutral content only (`host.example`, `192.0.2.10`, `project-a`, `id_example`, `user@example.com`).
- USER-22: n-a for this round (the Removed UI list from v1 stays, unchanged).
- Every new state has en and vi i18n keys (§I). Every text is checked at 80×24 (explorer 20 cells: 19 + `│`) and
  160×48 (40 cells: 39 + `│`) in en and vi (§F). No secret is shown or logged anywhere (S3 mask, SEC-S2-8/20).

## 0. Inventory

Product type: a terminal-cell IDE. This feature adds saved SSH connections to the explorer, a connection form, a
host-key dialog and SSH terminal tabs in the editor tab strip. No new key, command, slash entry or palette row.

Measured sizes (from code): `ui/layout.rs::explorer_width` = `(width/4).clamp(16,40)`. The explorer is **20 cells at
80×24** (19 for rows + the `│` separator) and **40 cells at 160×48** (39 + `│`). Dialogs: `ui/dialog.rs`, centred,
inner text at most 60 cells, `theme.popup` / `popup_border`.

Reused as they are (no new widget where one exists):

| Need | Existing piece | Change |
|---|---|---|
| SSH rows in the tree | `commands/explorer.rs` rows + `ui/explorer.rs` (`fit`, `status_line` 3-tier text, `close_x` column, `reading…` row) | new row kinds (§S1) replace the per-place `SSH: <target>` header |
| Row menu | `commands/explorer_menu.rs` + `ui/explorer_menu.rs` (bordered box, dimmed items) | items carry an internal explorer action, not a registry command (no palette entry, no key) |
| Host-key, remove, details, discard, disconnect | `ConfirmDialog` (`[Accept]` style buttons, `note`, scroll) | start button index; input guard and timeout for S4 |
| Ask-once secret | `PromptDialog` | `secret: bool` draws the fixed mask (S3 "Secret fields") |
| Add / edit form | none (only single-field dialogs exist) | new `FormDialog` in `ui/dialog.rs`, same frame, colours, `LineInput`, `button_rows` |
| SSH terminal tab | `TermTab` + `ui/terminal_view.rs::render_grid`, `ui/ssh_view.rs` full screen, `remote_term.*` lost banners | drawn in the editor tab strip (`ui/tabs.rs`, D1) |
| Notices | `app.info / warn` bottom notice lines | new texts only |

Content set (USER-21 neutral; used in every wireframe and as test seed):

| Name | User@host | Port | Sign in | Start folder | Note |
|---|---|---|---|---|---|
| `web-prod` | `deploy@host.example` | 22 | Password | `/srv/project-a` | main example |
| `db-backup` | `admin@db.host.example` | 2222 | Key file `~/.ssh/id_example` (stored as `/home/user/.ssh/id_example`) + passphrase | home | port ≠ 22 |
| `lab` | `192.0.2.10` (no user: ssh config) | 22 | Default | home | short, no user |
| `customer-portal-staging-eu-west` | `ci-runner@build-cluster-01.region.host.example` | 22 | Default | `/home/ci-runner/apps/customer-portal` | worst-case length |

Local workspace folder: `project-a` (`src/`, `Cargo.toml`, `README.md`). Remote tree of `web-prod`: `app/`, `logs/`,
`.env`, `docker-compose.yml`. Fingerprint: `ED25519 SHA256:Xk3fV0mQ0c3m5kq1Y7m3Gq6S2V0d8b1Y5H4kR9wQe2A` (43 chars).
Test secrets are canaries only (`CANARY-PW-…`, SEC-S2-27). `~/.ssh/id_ed25519` appears only as the field placeholder.

### Visible assumptions (each a default the reviewer may change)
- A1 The SSH section sits **below** the local folders, as today's SSH sections do (local work stays first; `End`
  reaches it).
- A2 **Keyboard path without a new key**: Enter on a connection row opens its menu with the main action highlighted
  (Enter, Enter = connect). On a **connected** row Enter highlights `New Terminal`, never `Disconnect` (Q2 ruling).
  A click on the row runs the main action at once. Enter on the SSH header or on `+ Add connection` opens the add
  form. Arrows/Home/End/PageUp/PageDown/Esc stay the explorer's own.
- A3 Every new SSH terminal tab opens **full screen**, including one opened with `ctrl+n` inside an SSH tab (Q3
  ruling). `f11` (existing `terminal.full_screen`) gives the IDE layout back, where the tab sits in the editor strip.
- A4 A terminal tab in the strip is marked `>_` (ASCII, renders in every font) before its name.
- A5 Name is optional: empty takes the host. If that name is already taken, code appends ` (2)`, ` (3)`, … (the
  smallest free one; a host longer than the room is cut so name + suffix stay ≤ 64 characters). Never an error.
- A6 Save stores only; it does not connect. The new row gets the cursor so Enter, Enter connects.
- A7 The unknown-host-key dialog starts on **[Cancel]**; Enter never accepts there (S4, D-SSH2-4).
- A8 A remote file tab **always** carries `<connection name>:` (AC-7), name cut at 16 cells as SEC-S8 does today.
- A9 User `root` gets a warning line in the form (shown when the User field is left, and on Save) and in a Test
  connection success; no extra dialog at connect (the old root question popup goes).
- A10 A disconnected connection row shows no children (its expanded folders are remembered and come back on connect).
- A11 Explorer at start (Q1 ruling): with **no folder open and at least one saved connection**, code shows the
  explorer at start, focused, with the cursor on the SSH header. Otherwise visibility is unchanged: a window with no
  folder and no saved connection keeps the explorer hidden until `ctrl+e`; the welcome screen keeps its `ctrl+e
  Explorer` hint and has no SSH entry (AC-1, USER-22).
- A12 The terminal **panel** holds local terminals only; every server shell is an SSH tab in the editor strip. A panel
  terminal started while an SSH tab or a remote file is the active tab starts in the first local workspace folder,
  else the home folder, never on the connection (S6-d `` ctrl+` ``; AC-13 / SEC-S2-25 sweep checks it).

## Main tasks

| Task | Start point | Steps (mouse) | Steps (keys) |
|---|---|---|---|
| Add a connection (password) | SSH header `+` | click `+` · type Host, User, Password (3 fields) · click [Save] = **5** | cursor to header · Enter · type fields with Tab · Enter = 3 + typing |
| Open a saved connection | its row | click row = **1** (tree fills, terminal tab opens full screen) | Enter · Enter = 2 |
| Another terminal on it | connected row | right-click · New Terminal = **2** | Enter · Enter = 2 (New Terminal is highlighted) |
| Recover from a failure | status line under the row | click the line (main fix: Retry, Edit or Connect) = **1** | cursor to line · Enter = 1 |
| Disconnect | connected row | right-click · Disconnect = **2** (+ S8 when files are unsaved or a program runs) | Enter · Up · Enter = 3 (+ S8) |

Common practice (PhpStorm Remote Host, WinSCP, Zed): add 4-6 steps, open 1-2; these match.

## Flows

Every flow starts in the explorer (REQ-SSH2: no command, no key). `→` = what the user sees next. "User-started"
attempt = Connect, Retry or Test connection; "automatic" = a reconnect after a drop (SEC-S2-17/19).

| # | Flow | Steps and screens | AC |
|---|---|---|---|
| F1 | Add | click `+` on the SSH header (or Enter on it / on `+ Add connection`) → S3 form (Add) → fill → [Save] → form closes, row `○ name` appears sorted by name, cursor on it, notice `Saved web-prod` | AC-1, AC-2 |
| F2 | Edit | row menu → Edit… (or the `Edit` action of a status line) → S3 form (Edit) prefilled; a saved secret shows `•••••••• saved (type to replace)` → [Save]. Host, port, user, sign-in method or key file changed → the secret field empties with the note `Host, port, user or sign-in changed: enter the password again.`; putting the fields back brings `saved` back; the stored secret is deleted on **Save** only; Cancel keeps it (S3-b). Connected now → note "changes apply at the next connect" | AC-11, SEC-S2-9 |
| F3 | Test connection | in S3 → [Test connection] → result line `Testing…` → `✓ Connected as deploy to host.example.` or `✗ <fixed class text>`; unknown key → S4 over the form; changed key → `✗ host key changed: ssh-keygen -R host.example`. Nothing is saved by a test except an accepted host key (through ssh) | AC-4, AC-5 |
| F4 | Connect | click row (or Enter → Connect) → row `◌ connecting…` → (unknown key: S4) → secret read silently (keyring: up to 30 s `◌ waiting for the keyring…`) → `◌ starting helper…` → terminal tab opens full screen (S6-a) titled with the name; the tree root lists the start folder lazily (`reading…`) → row `●` | AC-3, AC-7, AC-8 |
| F5 | Host key unknown | user-started attempt → S4 dialog: name, host and port from the store, key type and fingerprint from the prompt, [Accept] [Cancel] (starts on Cancel). Accept → ssh writes known_hosts, connect goes on. Cancel, Esc or 120 s → row `○`, notice `hk_cancelled` / `hk_timeout`. Automatic attempt → no dialog: row `! host key unknown · Connect` | AC-4, SEC-S2-17 |
| F6 | Host key changed | row `! host key changed · Details`, warning notice with the full text; Details → S5 (explanation + `ssh-keygen -R` hint, [Copy Command] [Close]); menu item 1 reads `Connect`; no accept anywhere | AC-5, SEC-S2-18 |
| F7 | Auth failed | one attempt only → row `! password rejected · Edit · Retry` (or `key not accepted`, `wrong passphrase`); warning notice `web-prod: password rejected by host.example; nothing is tried again until you Retry or Edit` | AC-6 |
| F8 | Drop / reconnect / offline | row `◌ reconnecting (1/3)`, `(2/3)`, `(3/3)`; open SSH tabs show the lost banner and `[connection lost]` in the strip; back → `●`, tabs offer Enter to restart; gave up → `! offline · Retry`. An automatic attempt that meets an auth failure, a locked keyring or a host-key prompt stops at once in that state (SEC-S2-19) | AC-10 |
| F9 | New terminal | menu → New Terminal (or `ctrl+n` in one of its SSH tabs) → tab `>_ web-prod (2)` opens full screen. 17th tab of a connection → notice `too_many_tabs`, nothing opens | AC-8, SEC-S2-30 |
| F10 | Close a tab | tab `x`, or `ctrl+w` in the tab → the tab closes (asks first only when a program other than the shell runs: existing "Close terminal?" with `A program is running…`, never the server's process name). Connection stays `●`. Closing its **last** tab → notice `web-prod stays connected; Disconnect is in its explorer menu` | AC-9 |
| F11 | Disconnect | menu → Disconnect → when a file of it is unsaved **or** one of its tabs runs a program other than the shell: S8 (one dialog listing both, starts on [Cancel]); otherwise no dialog → its tabs close, then helper, then master → row `○`, notice `Disconnected from web-prod` | AC-9, EASE-4 |
| F12 | Remove | menu → Remove… → S7 (one dialog: entry, secret, clean-up; connected → also its unsaved files and running programs, starts on [Cancel]) → [Remove] → row gone, notice `Removed web-prod` | AC-11, SEC-S2-10 |
| F13 | Restart / restore | rows that were connected show `○` (expanded folders remembered); no SSH tab is replayed; zero ssh spawns and keyring reads until a click (F4). No folder open + saved connections → explorer shown with the cursor on the SSH header (A11) | AC-12, SEC-S2-23 |
| F14 | Secret stores | Save with a secret: Secret Service → `Kept in the system keyring.`; no Secret Service but a login-session keyring → `kept until you log out, then asked once`; no session keyring either → `kept until vr-ide closes, then asked once`; no store at all → Save refused at the field (Default still works). After the secret is gone (reboot, new run), a user-started connect → S9 ask once (fixed mask) → connect. Keyring locked: up to 30 s `waiting for the keyring…`; then user-started → S9 (`The keyring did not open…`, kept in memory for this connection in this run only), Esc → `! keyring locked · Retry`; automatic → `! keyring locked · Retry` with no prompt | AC-3, SEC-S2-6/7 |
| F15 | Store and binding errors | store file refused at load → the SSH section shows one row `! connection list not read · Details` and Add is off (S1-k); an entry that fails validation at load → `! invalid entry · Edit` (S1-j); stored secret whose binding no longer matches → secret deleted, `! saved password does not match · Edit` | SEC-S2-1/3/9 |
| F16 | Refusals | ssh < 8.4 → `! ssh older than 8.4 · Details`; same connection being connected by another vr-ide window → `! connecting in another window · Retry`; server or jump host asks for input vr-ide does not answer (one-time code, unknown prompt, jump-host password) → `! server asked for input · Details` ("use a terminal") | SEC-S2-13/16/19 |
| F17 | Limits and other errors | 17th open connection → notice `16 connections are open; disconnect one first`, row stays `○`. Server without a helper build → tab shows `starting`, then the existing `remote_term.start_failed` text; row `! server not supported · Details`. Folder read error → error row under that folder only (S1-f) | SEC-S2-30, AC-7 |
| F18 | Reload and quit | `ide.reload` or quit with live connections → guard dialog naming connections and terminals (S10); Reload disconnects every connection in SEC-S2-21 order before the exec; after the reload the rows show `○` | SEC-S2-22/23 |

## Screens

### S1 Explorer — SSH section (AC-1, AC-2, AC-6, AC-7, AC-10, AC-12)

Purpose: list saved connections beside the local folders; every SSH action starts here.

Row kinds (new; all `Row.header`-like: never a file):

| Row | Text | Style | Enter | Left click | Right click |
|---|---|---|---|---|---|
| SSH header | `SSH` left, `+` at `close_x` (two cells left of `│`, where today's section `x` is) | bold + `theme.dim` text, `+` in `theme.text` (`theme.dim` while the store is refused) | add form (store refused: notice `store_refused_add`) | `+` (±1 cell) or anywhere on the row: add form | menu: Add Connection… |
| Add row (only when the list is empty) | `  + Add connection` | `theme.dim` | add form | add form | menu: Add Connection… |
| Store error row (only when the store file was refused) | `  ! connection list not read · Details` | `theme.error` | Details (S5-style) | Details | none |
| Connection row (depth 0) | `▸ ○ name  user@host` | name bold `theme.text`; `user@host` `theme.dim`; glyph colour per state | its menu, main menu item highlighted (table below) | main action (table below) | its menu |
| Status line (under a connection, only in busy/error states) | `  <state>` / `  <state> · <Action>` | `theme.warning` (busy) / `theme.error` (error) | main action | a click on an action word runs it; elsewhere = main action | the connection's menu |
| Folder error row (under a remote folder) | `  ! cannot read: permission denied` at child indent | `theme.warning` | read the folder again | same | none |
| Remote folders / files | as local rows, lazy, `reading…` while listing | as local | as local | as local | the existing file menu |

Connection states (glyph shape + words, never colour alone; glyph colour is dropped on the cursor row as today).
Status line text: long · mid · short; the first that fits is drawn (existing `status_line` rule, then `fit`). Room:
19 − 2 (indent) = **17 cells** at 80×24, 39 − 2 = **37 cells** at 160×48.

| State | Glyph (colour) | Status line (long · mid · short) | Click / Enter-highlight | Menu item 1 | SEC |
|---|---|---|---|---|---|
| not connected | `○` (dim) | none | Connect / Connect | Connect | |
| connecting | `◌` (warning) | `connecting…` | none / Stop Connecting | Stop Connecting | |
| checking host key (dialog up) | `◌` (warning) | `checking host key…` · `host key…` | none / Stop Connecting | Stop Connecting | 17 |
| waiting for keyring (≤ 30 s) | `◌` (warning) | `waiting for the keyring…` · `keyring…` | none / Stop Connecting | Stop Connecting | 6 |
| installing / starting helper | `◌` (warning) | `copying helper 40 %` · `starting helper…` · `starting…` | none / Stop Connecting | Stop Connecting | |
| connected | `●` (ok) | none | expand / collapse (like a folder) / **New Terminal** | Disconnect | |
| reconnecting n/3 | `◌` (warning) | `reconnecting (2/3)` · `retry 2/3` | none / Stop Connecting | Stop Connecting | 19 |
| offline (gave up) | `!` (error) | `offline · Retry` · `offline` | Retry / Retry | Retry | |
| password / key / passphrase rejected | `!` (error) | `password rejected · Edit · Retry` · `password rejected · Edit` · `auth failed` | Edit / Edit… | Retry | 19 |
| host key unknown (automatic attempt met a new key) | `!` (error) | `host key unknown · Connect` · `host key unknown` | Connect / Connect | Connect | 17, 19 |
| host key changed | `!` (error) | `host key changed · Details` · `key changed` | Details (S5) / Details… | Connect | 18 |
| keyring locked | `!` (error) | `keyring locked · Retry` · `keyring locked` | Retry / Retry | Retry | 6, 19 |
| saved secret does not match | `!` (error) | `saved password does not match · Edit` · `no longer matches · Edit` · `no longer matches` (`passphrase` variant) | Edit / Edit… | Connect | 9 |
| invalid entry (failed validation at load) | `!` (error) | `invalid entry · Edit` · `invalid entry` | Edit / Edit… (form opens with the bad fields marked, S3-c) | Connect (dimmed) | 1, 3 |
| ssh too old | `!` (error) | `ssh older than 8.4 · Details` · `ssh too old` | Details / Details… | Connect | 13 |
| connecting in another window | `!` (error) | `connecting in another window · Retry` · `in another window · Retry` · `other window` | Retry / Retry | Retry | 19 |
| server asked for input (OTP, unknown prompt, jump-host password) | `!` (error) | `server asked for input · Details` · `needs a terminal · Details` · `needs a terminal` | Details / Details… | Connect | 16 |
| connection edited after the connect, reconnect stopped (D-FIX5-12) | `!` (error) | `connection edited · Connect` · `edited · Connect` | Connect | Connect | 16 |
| reconnect stopped, stored secret missing (D-FIX5-12) | `!` (error) | `no saved password · Connect` or `no saved passphrase · Connect` · `needs password` or `needs passphrase` | Connect | Connect | 16 |
| unreachable / refused / timed out / not found | `!` (error) | `cannot reach host · Retry` · `unreachable` | Retry / Retry | Retry | 20 |
| no keyring / server not supported / helper failed | `!` (error) | `<reason> · Details` · `<reason>` | Details / Details… | Retry | 20 |

Chevron: `▾`/`▸` on a connected row (and while reconnecting: the tree stays listed, file actions refused with the
existing offline rule); `▸` in every other state (no children, A10).

Truncation rule (connection row):
1. `chevron(2) + glyph(2)` always drawn.
2. `name` gets the rest; cut with `…` (existing `fit`) when it does not fit; never fewer than 6 cells of name.
3. `user@host` (dim) is drawn only when the cells left after the name are **at least 10 = the 2-space gap + 8**;
   it is cut at the end with `…` to what is left. The gap counts. No user → host alone. Port ≠ 22 is not shown in
   the row (it is in the form and the full-screen status row).
   At 19 cells this leaves room only after names of 5 cells or fewer: `lab` (3) → 19 − 4 − 3 = 12 ≥ 10 → `▸ ○ lab
   192.0.2.10` is exactly 19 cells and is drawn.
4. Names and hosts are made visible (`safe_text::sanitize`) as every drawn name is.

Menu of a connection row (fixed order; disabled items dimmed and skipped, as the file menu does; no key column):

| Item | en | Enabled when |
|---|---|---|
| 1 | `Connect` (not connected, host key unknown / changed, mismatch, invalid entry, too old, needs input) / `Retry` (offline, auth failed, keyring locked, other window, unreachable, Details-class errors) / `Stop Connecting` (busy) / `Disconnect` (connected) | always; `Connect` dimmed for an invalid entry |
| 1b | `Disconnect` | a failed row that keeps its place and tabs (offline gave up, server not supported, too old); not shown elsewhere |
| 2 | `New Terminal` | connected |
| 3 | `Edit…` | always |
| 4 | `Details…` | shown only in an error state |
| 5 | `Remove…` | always |

The highlighted item when the menu opens with Enter is the "Enter-highlight" column above (code picks it from the
state; USER-13).

File keys on SSH rows: on the header, add row, store error row, status line and a disconnected connection row, file
commands (`ctrl+n`, `f2`, `delete`, `ctrl+v`, …) do nothing but the existing notice (`explorer.on_header` /
`place_offline`, reworded to name the connection: `ssh_conn.not_connected_row`). A connected connection row is its
start folder's root: New / Paste / Search work in it, Rename / Move / Delete are refused with the existing root notice.

#### S1-a 80×24, workspace with folders, connections in several states (explorer 20 = 19 + `│`)
```
▾ project-a        │ main.rs x  web-prod: .env x  >_ web-prod x
  ▸ src            │  1 services:
    Cargo.toml     │  2   app:
    README.md      │  3     image: project-a:latest
SSH              + │  4     env_file: .env
▾ ● web-prod       │  5     ports:
  ▸ app            │  6       - "8080:80"
  ▸ logs           │
    .env           │
    docker-compose…│
▸ ! db-backup      │
  auth failed      │
▸ ◌ lab  192.0.2.10│
  connecting…      │
▸ ○ customer-porta…│
                   │
                   │
                   │
                   │
                   │
                   │
                   │
 READ  web-prod: /srv/project-a/docker-compose.yml   (status bar path carries the connection name, AC-7)
```
Notes: `lab` (3 cells) leaves 12 ≥ 10, so `  192.0.2.10` is drawn and the row is exactly 19 cells (rule 3); every
other name is ≥ 6 cells and leaves < 10. The auth-failed line takes its short form: `password rejected · Edit` (24)
does not fit 17, `auth failed` does.

#### S1-b 160×48, same data (explorer 40 = 39 + `│`; right side abridged)
```
▾ project-a                            │ main.rs x  web-prod: .env x  >_ web-prod x  >_ web-prod (2) x
  ▸ src                                │  1 services:
    Cargo.toml                         │  …
    README.md                          │
SSH                                  + │
▾ ● web-prod  deploy@host.example      │
  ▸ app                                │
  ▸ logs                               │
    .env                               │
    docker-compose.yml                 │
▸ ! db-backup  admin@db.host.example   │
  password rejected · Edit · Retry     │
▸ ◌ lab  192.0.2.10                    │
  connecting…                          │
▸ ○ customer-portal-staging-eu-west    │
```
`customer-portal-staging-eu-west` (31) + 4 leaves 4 cells < 10: `user@host` is left out (rule 3).

#### S1-c Empty: no saved connection (AC-1) — 80×24 and 160×48
```
▾ project-a        │      ▾ project-a                            │
  ▸ src            │        ▸ src                                │
    Cargo.toml     │          Cargo.toml                         │
SSH              + │      SSH                                  + │
  + Add connection │        + Add connection                     │
```
vi: `SSH` / `  + Thêm kết nối` (16 cells, fits 19).

#### S1-d No folder open (A11, Q1 ruling)
With ≥ 1 saved connection: shown at start, explorer focused, cursor (`list_selected`) on the SSH header; the editor
area shows today's welcome screen.
```
 No folder open    │  (welcome screen, unchanged; keeps its ctrl+e Explorer hint)
 shift+f1: add one │
                   │
SSH              + │  ← cursor
▸ ○ web-prod       │
▸ ○ db-backup      │
▸ ○ lab  192.0.2.10│
```
With no saved connection: the explorer stays hidden at start; `ctrl+e` shows it as below, cursor on the SSH header.
```
 No folder open    │
 shift+f1: add one │
                   │
SSH              + │
  + Add connection │
```
The two hint lines are today's (`welcome.no_folder`, `explorer.add_one`); the SSH rows follow them instead of the
early return. 160×48: the same rows at 39 cells.

#### S1-e Reconnecting and offline (AC-10), 80×24
```
SSH              + │      SSH              + │
▾ ◌ web-prod       │      ▸ ! web-prod       │
  retry 2/3        │        offline · Retry  │
  ▸ app            │
  ▸ logs           │
```
`reconnecting (2/3)` is 18 > 17, so 80×24 draws the short form `retry 2/3`; 160×48 the long one. The tree stays
listed with the remembered rows; file commands there are refused with the existing offline notice.

#### S1-f Loading and folder error (AC-7)
```
▾ ● web-prod       │      ▾ ● web-prod  deploy@host.example      │
  reading…         │        ▸ app                                │
                   │        ▾ logs                               │
                   │          ! cannot read: permission denied   │
```
`reading…` is the existing italic dim row. The error row (`theme.warning`, `!` + words) replaces the folder's
children; Enter or a click reads it again. Narrow form: `! permission denied` → `! cannot read`.

#### S1-g Restored after restart (AC-12)
```
SSH              + │
▸ ○ web-prod       │
▸ ○ db-backup      │
```
No status line, no children; a click connects and brings back the remembered expanded folders.

#### S1-h Row menu (right click at the row, or Enter: box placed under the row by `Menu::place`)
```
▾ ● web-prod       │       ▸ ! db-backup      │       ▸ ! web-prod       │
 ┌────────────────┐│        ┌────────────────┐│        ┌────────────────┐│
 │ Disconnect     ││        │ Retry          ││        │ Connect        ││
 │›New Terminal   ││        │ New Terminal   ││ (dim)  │ New Terminal   ││ (dim)
 │ Edit…          ││        │›Edit…          ││        │ Edit…          ││
 │ Remove…        ││        │ Details…       ││        │›Details…       ││
 └────────────────┘│        │ Remove…        ││        │ Remove…        ││
                   │        └────────────────┘│        └────────────────┘│
 connected          auth failed                host key changed
```
`›` here marks the item Enter highlights (drawn as `list_selected`, as the file menu does). Connected: `New
Terminal`, so Enter, Enter opens a terminal and never disconnects. The box may cross the `│` into the editor (it
already does for the file menu).

#### S1-i New error states, 80×24 (short forms, 17 cells) and 160×48 (long or mid forms, 37 cells)
```
SSH              + │      SSH                                  + │
▸ ! web-prod       │      ▸ ! web-prod  deploy@host.example      │
  no longer matches│        saved password does not match · Edit │
▸ ! db-backup      │      ▸ ! db-backup  admin@db.host.example   │
  keyring locked   │        keyring locked · Retry               │
▸ ! lab  192.0.2.10│      ▸ ! lab  192.0.2.10                    │
  host key unknown │        host key unknown · Connect           │
▸ ! customer-porta…│      ▸ ! customer-portal-staging-eu-west    │
  invalid entry    │        invalid entry · Edit                 │
```
And the refusals (same rows, other states):
```
  ssh too old      │        ssh older than 8.4 · Details         │
  other window     │        connecting in another window · Retry │
  needs a terminal │        server asked for input · Details     │
```
`db-backup` (passphrase) mismatch would read `saved passphrase does not match · Edit` (38 > 37) → mid form
`no longer matches · Edit` at 160×48.

#### S1-j Invalid entry opened with Edit
The form opens prefilled with the loaded values (made visible with `safe_text::sanitize`), every failing field marked
`!` with its S3-c message, the first one focused. Save rewrites the entry; Remove (menu) deletes it.

#### S1-k Store file refused (SEC-S2-1)
```
SSH              + │      SSH                                  + │   (+ drawn dim)
  ! list not read  │        ! connection list not read · Details │
```
No connection rows. Enter or a click → Details: title `Saved Connections Not Read`, body `store_refused_body` with one
fixed reason (link, not a regular file, another owner, writable by others, larger than 256 KiB, more than 128
entries, not a valid list). The file is never rewritten: `+` and Add show the notice `store_refused_add` until the file
is fixed and vr-ide restarted.

### S2 Explorer focus and keyboard path
- Rows of the SSH section are ordinary rows for Up/Down/Home/End/PageUp/PageDown; shift-selection is refused on them
  (a selection never spans the header or a connection row).
- Left on a connected row collapses it; Right expands (connected only). Left from a remote child steps to its parent,
  then to the connection row.
- Enter: header / add row → add form; connection row → its menu (highlight per state, S1); status line → main
  action; store error row → Details.
- Focused row: `theme.list_selected` (keeps the selected-row foreground; glyph colour dropped, shape stays).
- Esc in the explorer gives the editor the keys (unchanged). Esc in a menu closes it.

### S3 Add / edit connection form (AC-2, AC-11; new `FormDialog`)

Modal, centred on the whole window, opened from the explorer. Frame as `ConfirmDialog`: title in the top border,
`theme.popup` / `popup_border`, inner width `min(screen−4, 60)`. Label column 14 cells; input column the rest (46 at
60). Inputs `theme.input`; the focused row has `›` in column 0 and the text cursor (radio / buttons: `list_selected`
on the focused option or `button_selected` on the button), so focus shows without colour.

#### S3-a Add, default (80×24, password chosen)
```
 ┌ Add SSH Connection ──────────────────────────────────────────┐
 │                                                              │
 │›Name          [same as host                                ] │
 │ Host          [                                            ] │
 │ Port          [22    ]                                       │
 │ User          [from ssh config                             ] │
 │ Sign in       ( ) Default  (•) Password  ( ) Key file        │
 │ Password      [                                            ] │
 │ Start folder  [home folder                                 ] │
 │                                                              │
 │ Kept in the system keyring.                                  │
 │                                                              │
 │ [Test connection]                          [Save] [Cancel]   │
 │ Tab: next field · Enter: Save · Esc: Cancel                  │
 └──────────────────────────────────────────────────────────────┘
```
Placeholders (dim, gone on the first typed char): `same as host`, `from ssh config`, `home folder`, `none`,
`~/.ssh/id_ed25519`. New form defaults: Port 22, Sign in = Default (drawn above with Password chosen to show the
secret row).

Fields by sign-in method:

| Sign in | Extra rows | Store line |
|---|---|---|
| Default | none | `Uses your ssh agent and ~/.ssh/config; nothing is stored.` (dim) |
| Password | Password (secret field) | store line (below) |
| Key file | Key file (path on this computer; `~/` allowed while typing, expanded to an absolute path on Save), Passphrase (secret field, placeholder `none`) | store line |

Store line (says which store holds the secret, SEC-S2-6/7; code picks it from the store probe, USER-13):

| Store found | Line | Style |
|---|---|---|
| Secret Service | `Kept in the system keyring.` | dim |
| keyutils, login-session keyring present | `No keyring service: kept until you log out, then asked once.` | warning |
| keyutils, no session keyring (a per-process one) | `No keyring service: kept until vr-ide closes, then asked once.` | warning |
| none | `No secure store on this system: choose Default, or start a keyring service.` | error; Save refused for Password / passphrase |

**Secret fields** (Password, Passphrase, and S9; SEC-S2-8):
- Empty: placeholder (dim) or nothing; cursor at the first cell.
- Non-empty: always exactly **8 `•`** whatever the length (1 or 400 characters), and the cursor stays still after the
  mask. A 3-char and a 40-char secret draw identical cells.
- Typing and paste append to the value. Backspace (and Delete) **clears the whole value**. Left / Right / Home / End
  do nothing. No undo history. Copy and cut (`ctrl+c`, `ctrl+x`, the editor's copy commands) are refused with the
  notice `secret_no_copy`; the clipboard is not touched.
- Saved value (Edit form): `•••••••• saved (type to replace)` with the suffix `theme.dim`. The first typed or pasted
  character starts a new value; Backspace clears it to empty (Password: Save then asks `Enter the password.`;
  Passphrase: empty on Save = the key has none, the stored passphrase is deleted).
- The buffer is zeroized on Save, Cancel and close.

Keys (built into the widget like the dialog's, not in the keymap): Tab / Shift+Tab next / previous field, wrapping
over Name → Host → Port → User → Sign in → secret rows → Start folder → [Test connection] → [Save] → [Cancel];
Left / Right change the sign-in choice when it is focused (else move the text cursor, except in secret fields); Enter
on a button runs it, Enter elsewhere = Save; Esc = Cancel. Mouse: click a field to focus it, an option to choose it, a
button to run it. Esc or [Cancel] on a changed form asks S3-f first.

#### S3-b Edit, connected, secret saved, host changed (secret dropped)
```
 ┌ Edit web-prod ───────────────────────────────────────────────┐
 │ Connected now: changes apply at the next connect.            │
 │                                                              │
 │ Name          [web-prod                                    ] │
 │ Host          [host2.example                               ] │
 │ Port          [22    ]                                       │
 │ User          [deploy                                      ] │
 │ Sign in       ( ) Default  (•) Password  ( ) Key file        │
 │›Password      [                                            ] │
 │               Host, port, user or sign-in changed: enter the │
 │               password again.                                │
 │ Start folder  [/srv/project-a                              ] │
 │                                                              │
 │ Kept in the system keyring.                                  │
 │                                                              │
 │ [Test connection]                          [Save] [Cancel]   │
 │ Tab: next field · Enter: Save · Esc: Cancel                  │
 └──────────────────────────────────────────────────────────────┘
```
Binding (SEC-S2-9): host, port, user, sign-in method, and for a passphrase the key file. When any of them differs
from the saved entry, the secret field shows empty with the note above (`theme.warning`); when all are put back to the
saved values, the field shows `•••••••• saved (type to replace)` again and the note goes. Nothing is deleted while the
form is open: on **Save** code deletes the stored secret first, then rewrites the entry, then stores the newly typed
secret (if any). **Cancel** keeps the stored secret. Unchanged binding and untouched field = secret kept.

#### S3-c Validation (on Save; the first invalid field gets the focus and its message; others get `!` after the label)
```
 │ Name          [web-prod                                    ] │
 │›Host !        [-oProxyCommand=x                            ] │
 │               Host: ASCII without spaces or @ % $ ' " ` ; /  │
 │               \, not starting with -.                        │
 │ Port !        [99999 ]                                       │
```
Messages (`theme.error`, wrapped under the input, kept until that field is edited). Rules are SEC-S2-3's (`Target`
rules), checked at Save **and** at store load (S1-j):

| Field | Rule | Message (en) |
|---|---|---|
| Name | empty allowed (A5); else 1-64 printable characters, no control, BIDI or zero-width characters | ``Name: up to 64 characters, no control or invisible characters.`` |
| Name | unique (case-insensitive) when typed | ``A connection named web-prod already exists.`` |
| Host | required | ``Enter a host.`` |
| Host | ASCII, ≤ 253, no whitespace or control, none of `@ % $ ' " \` ; / \`, no leading `-` | ``Host: ASCII without spaces or @ % $ ' " ` ; / \, not starting with -.`` |
| Host | IPv6 in brackets with hex digits, `:` and `.` only | ``An IPv6 address is written in brackets, like [2001:db8::1].`` |
| Port | 1-65535 digits | ``Port is a number from 1 to 65535.`` |
| User | optional; ASCII, ≤ 64, no whitespace or control, none of `@ : % $ ' " \` ; / \`, no leading `-` | ``User: up to 64 ASCII characters without spaces or @ : % $ ' " ` ; / \, not starting with -.`` |
| User | `root` (warning, Save allowed; shown when the field is left and on Save) | ``The helper runs as root on this server.`` (`theme.warning`) |
| Password | required for Password sign-in (new value, or a saved one kept) | ``Enter the password.`` |
| Key file | required for Key sign-in; absolute or `~/…` (expanded to absolute on Save), ≤ 4096 bytes, no control characters | ``Key file is an absolute path or starts with ~/.`` |
| Key file | exists, regular, readable on this computer | ``No such file on this computer: /home/user/.ssh/id_rsa`` |
| Key file | not `*.pub` | ``/home/user/.ssh/id_example.pub is a public key; choose the private key file.`` |
| Start folder | empty (= home folder) or absolute; no `~`, no control characters, ≤ 4096 bytes | ``Start folder is an absolute path, or empty for the home folder.`` |
| (store) | no secure store and a secret is needed | ``No secure store on this system: choose Default, or start a keyring service.`` |

#### S3-d Test connection result line (replaces the blank row above the buttons; up to 2 rows)
```
 │ Testing…                                                     │   dim; [Test connection] dimmed while running
 │ ✓ Connected as deploy to host.example.                       │   theme.ok
 │ ✓ Connected as root to host.example.                         │   theme.ok
 │   The helper runs as root on this server.                    │   theme.warning (user from ssh config is root)
 │ ✗ password rejected                                          │   theme.error
 │ ✗ host key changed: ssh-keygen -R host.example               │   theme.error, wrapped, no accept
```
`✗` is followed only by the state's fixed class text (S1 long form without its action: `keyring locked`, `ssh older
than 8.4`, `connecting in another window`, `server asked for input`, `host key not accepted`, …) and, for a changed
key, the S5 hint built from validated fields. Never ssh's own text (SEC-S2-20). The user shown is the one `ssh -G`
reports when the User field is empty. The test runs with the form's current values (typed secret in memory only),
validates first (S3-c), is a user-started attempt (S4 drawn over the form), and is cancelled when the form closes.

#### S3-e 160×48: the same box (inner 60), centred; nothing else changes.

#### S3-f Discard changes? (`ConfirmDialog`)
```
 ┌ Discard Changes? ──────────────────────────┐
 │ The connection form has changes that are   │
 │ not saved.                                 │
 │                                            │
 │ [Discard] [Keep editing]                   │
 └────────────────────────────────────────────┘
```

### S4 Unknown host key dialog (AC-4; B1; SEC-S2-17; D-SSH2-4; `ConfirmDialog`, starts on [Cancel])
```
 ┌ Unknown Host Key ────────────────────────────────────────────┐
 │ First connection to web-prod: host.example, port 22. Check   │
 │ that the server's fingerprint is:                            │
 │                                                              │
 │ ED25519 SHA256:Xk3fV0mQ0c3m5kq1Y7m3Gq6S2V0d8b1Y5H4kR9wQe2A   │
 │                                                              │
 │ Accept saves it in ~/.ssh/known_hosts; later connections     │
 │ check it silently. No answer in 2 minutes counts as Cancel.  │
 │                                                              │
 │ [Accept] [Cancel]                                            │
 │ Left, then Enter: Accept · Enter or Esc: Cancel              │
 └──────────────────────────────────────────────────────────────┘
```
- Sources: name, host and port come from the **saved entry** (validated store fields), never from ssh's prompt. From
  the prompt code takes only the key type (`[A-Z0-9-]{1,16}`, e.g. `ED25519`, `ECDSA`, `RSA`) and the fingerprint
  matching `SHA256:[A-Za-z0-9+/]{43}`. A prompt that does not parse → no dialog, the attempt fails with
  `host key check failed (see Details)`. Raw prompt text is never shown.
- Shown only for a user-started attempt (Connect, Retry, Test connection) and only before any secret grant in it. An
  automatic attempt gets a refusal and the row state `host key unknown · Connect` (S1).
- Input guard: every key and click is ignored for **500 ms** after the dialog opens; [Accept] is drawn `theme.dim`
  while a guard runs (redrawn when it ends).
- Accepting by keyboard: the only way is Left (or Tab / Shift+Tab) to move the focus to [Accept], then Enter. Each
  focus move starts the 500 ms guard again, so Left + an early Enter does nothing. Enter on the default [Cancel]
  cancels; Enter never accepts while [Cancel] is focused. A held (repeating) Enter never confirms (existing rule).
- Mouse: a click on [Accept] accepts when no guard runs.
- Timeout: after **120 s** with no answer the dialog closes as Cancel and the notice `hk_timeout` shows.
- Accept → askpass prints exactly `yes`; ssh writes known_hosts. Cancel / Esc / timeout → askpass exit 1, known_hosts
  untouched, row back to `○` (Test: result line `✗ host key not accepted`).
- Fingerprint line: type + space + `SHA256:` + 43 = 58 cells, fits 60; on a narrower screen it wraps by characters,
  never cut with `…` (a cut fingerprint cannot be checked).
- Shown over the explorer (connect) or over the form (test). One pending dialog per connection (SEC-S2-30).

### S5 Details dialog — host key changed (AC-5) and other errors
```
 ┌ Host Key Changed ────────────────────────────────────────────┐
 │ The host key of host.example is not the one saved in         │
 │ ~/.ssh/known_hosts. The server may have been reinstalled, or │
 │ someone may be intercepting the connection. vr-ide does not  │
 │ connect.                                                     │
 │                                                              │
 │ If you know why it changed, remove the old key in a          │
 │ terminal, then connect again:                                │
 │   ssh-keygen -R host.example                                 │
 │                                                              │
 │ ssh said: @@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@  │
 │ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! …           │
 │                                                              │
 │ [Copy Command] [Close]                                       │
 └──────────────────────────────────────────────────────────────┘
```
- Hint host: the name the key is stored under. Code runs `ssh -G` for the entry (already done at connect) and uses
  its `hostkeyalias` when set, else its `hostname`, and its `port`; each is validated with the same `Target` rules
  as the form (a value that fails → the saved host and port are used). Port 22 → `ssh-keygen -R host.example`;
  other ports → `ssh-keygen -R '[db.host.example]:2222'`. Text only; vr-ide never runs `ssh-keygen`.
  Amended 2026-12-23 (D-FIX5-13, 15): the name is the one ssh itself uses (HostKeyAlias, HostName, port; IPv6 on port 22 without
  brackets), never the saved host as a guess. No known name, or a key kept in another file: `hkc_body_plain`, no command, only [Close].
- No accept, replace or continue button anywhere (SEC-S2-18). The menu's item 1 reads `Connect` (a new attempt
  after the user fixed known_hosts); it is the same blocking check again.
- `ssh said:` line (SEC-S2-20): `theme.dim`, label `ssh said:` + the last ≤ 512 bytes of ssh's stderr for that
  attempt, passed through `safe_text::sanitize`, newlines and tabs turned into spaces, as **one** logical line that
  the dialog wraps (and scrolls). Left out when ssh wrote nothing. Never logged, never in a notice.
- Other errors use the same box with title `web-prod: <reason>`, a fixed body per class, the `ssh said:` line, and
  [Close] only:

| Class | Body (en) |
|---|---|
| server not supported / helper failed | existing `rconnect.err_*` text |
| no keyring | `store_none` text |
| ssh too old | `vr-ide needs OpenSSH 8.4 or newer for saved connections; this system has OpenSSH_8.2p1.` (version from `ssh -V`, pattern `OpenSSH_[0-9.]+p?[0-9]*`, else `an older OpenSSH`) |
| server asked for input | `host.example asked for a one-time code or other input that vr-ide does not answer. Sign in once from a terminal (ssh deploy@host.example) to see what it asks; saved connections support password, key file and agent sign-in.` |
| jump host asked for input (D-SSH2-64) | `A jump host set in ~/.ssh/config asked for input (a password, a host key confirmation or other input). vr-ide answers only the saved host's own prompts: sign in once from a terminal to trust the jump host's key, and use a key or agent for it.` |
| store refused (S1-k) | `vr-ide did not read the saved connections in ~/.local/state/vr-ide/ssh-connections: other users can write to it. The file is left as it is: fix or move it, then restart vr-ide.` |

### S6 SSH terminal tab (AC-8, AC-9, AC-10, AC-13)

#### S6-a Full screen on open (80×24; `ui/ssh_view.rs`)
```
deploy@app-01:/srv/project-a$ ls
app  docker-compose.yml  logs
deploy@app-01:/srv/project-a$ █




 (rows 4-22: the remote shell)




 SSH  web-prod  deploy@host.example                                 f11 exit
```
Status row from the saved fields only (name, `user@host`, `:port` when ≠ 22), never from the remote; it cannot be
imitated. `f11 exit` is the existing `terminal.full_exit` hint. Width rule: the name is kept, `user@host` is cut first
(existing `shorten_left`), then the notice count. 160×48: same row, more room.

Starting (helper install on a new server): the grid shows one dim line `Starting the shell on web-prod…` until the
shell's first output; the tab title carries ` [starting]`.
Lost: the existing banner `remote_term.lost_long` (` [ended: connection lost] — Enter to restart, ctrl+w to close`),
status row ` SSH  web-prod · reconnecting (2/3)` then ` · offline`; Enter restarts the shell once the row is `●`.

#### S6-b IDE layout after `f11`: terminal tab in the editor tab strip (80×24)
```
▾ project-a        │ main.rs x  web-prod: .env x  >_ web-prod x  >_ web-prod (2) x
  ▸ src            │deploy@app-01:/srv/project-a$ █
    Cargo.toml     │
SSH              + │
▾ ● web-prod       │
  ▸ app            │
 …                 │
 (status bar: today's focused-terminal status, unchanged)
```
Tab label: ` >_ <name> x `; the 2nd and later tabs of a connection ` >_ <name> (2) x `; ` [starting]` or the
existing ` [connection lost]` (`tab_warning`) after the name. Name cut to 16 cells with `…` (existing `TAG_WIDTH`),
markers kept. `>_` is `theme.dim`; active / inactive tab styles as file tabs. The strip's overflow rule is today's
(`positions` keeps the active tab on screen). Clicking a terminal tab shows its grid in the editor area (not full
screen) and gives it the keys; `f11` makes it full screen again. Remote file tabs: ` web-prod: .env x ` always (A8),
tag dim. 160×48: same, all four tabs fit.

#### S6-c Long name in the strip (80×24)
```
│ main.rs x  >_ customer-portal… x  >_ customer-portal… (2) x
```

#### S6-d Keys in an SSH tab (strip with the keys, and full screen; AC-13, SEC-S2-25, USER-5)
An SSH tab that has the keys is a focused terminal: every key goes to the remote program except the `[terminal]`
keys and the built-in terminal keys, which mean the following there. No key is added.

| Key | Command | In an SSH tab |
|---|---|---|
| `ctrl+n` | `terminal.new` | opens `>_ web-prod (n)` on **the same connection**, full screen (A3), never a local shell. Connection not `●` → notice `nt_not_connected`, nothing opens; 17th tab → notice `too_many_tabs` |
| `ctrl+w` | `terminal.close` | closes **this tab only** (existing "Close terminal?" first while a program other than the shell runs, text `A program is running…`, [Cancel] default). The connection stays `●`; last tab → notice `last_tab_closed`; full screen of the last tab ends with it |
| `` ctrl+` `` | `terminal.toggle` | acts on the local terminal panel as from the editor: hidden → leaves full screen if on, shows the panel and focuses it (a local terminal starts if none runs, A12); shown → hides the panel, the SSH tab keeps the keys |
| `f1` | `app.palette` | the palette; a command run from it takes this tab's connection as the active place (SEC-S2-25: never local) |
| `f11` | `terminal.full_screen` | full screen on / off for this tab |
| `ctrl+f7` / `ctrl+f8` / `ctrl+f9` | panel position / grow / shrink | act on the local panel as from a panel terminal; in full screen the existing notice `terminal.full_screen` says the change shows in the IDE layout |
| `f8` / `shift+f8` | `terminal.next` / `prev` | go to the remote program (as in any focused terminal; programs such as mc use them). From the editor or explorer they still cycle the panel's terminals only |
| `f9` / `shift+f9` | `tab.next` / `prev` | go to the remote program (as in any focused terminal). From the editor or explorer they step through the editor strip, SSH tabs included (landing on one gives it the keys) |
| `ctrl+e`, `ctrl+b`, `f3`, `ctrl+p`, `ctrl+s`, … | global | go to the remote program, as in any focused terminal |
| `shift+pageup` / `shift+pagedown`, `ctrl+shift+c` / `ctrl+shift+v`, mouse, `ctrl+click` | built in | as in any terminal; links open URLs only, never a local path (SEC-S2-24) |
| `enter` after the shell ended | built in | starts a new shell on the connection when it is `●`; otherwise notice `nt_not_connected` |

The way out with no new key (USER-5): `f11` leaves full screen (the tab keeps the keys in the strip), then `f1` →
`Explorer: Focus`, `Next Tab` or `Focus Editor`, or a click on the explorer, another tab or the panel. In `--tui` the
same; nothing here needs a key a terminal cannot send.

### S7 Remove confirm (AC-11; SEC-S2-10; `ConfirmDialog`, starts on [Cancel])
Not connected:
```
 ┌ Remove web-prod ─────────────────────────────────────────────┐
 │ vr-ide deletes this connection and its saved password from   │
 │ the system keyring.                                          │
 │ The helper vr-ide installed on the server stays there (it is │
 │ removed at a disconnect only).                               │
 │ 1 recovery copy of its unsaved server files is deleted:      │
 │ .env.                                                        │
 │ ~/.ssh (keys, known_hosts, config) is not touched.           │
 │                                                              │
 │ [Remove] [Cancel]                                            │
 └──────────────────────────────────────────────────────────────┘
```
Connected, with an unsaved file and a running program (one dialog, F11 rule):
```
 ┌ Remove web-prod ─────────────────────────────────────────────┐
 │ vr-ide deletes this connection and its saved password from   │
 │ the system keyring.                                          │
 │ It is connected: Remove disconnects it first, which ends:    │
 │ - 1 unsaved file (.env)                                      │
 │ - a program running in >_ web-prod (2)                       │
 │ - 2 terminals                                                │
 │ The helper vr-ide installed on the server is removed after   │
 │ the disconnect, unless another vr-ide still runs it.         │
 │ ~/.ssh (keys, known_hosts, config) is not touched.           │
 │ Save All saves the files on the server, then removes.        │
 │                                                              │
 │ [Save All] [Cancel]                                          │
 └──────────────────────────────────────────────────────────────┘
```
- Lines are shown only when they apply. Buttons: unsaved files → `[Save All] [Cancel]` (no Discard: Remove also
  deletes the recovery copies, so a discard would lose the text; to drop the changes, Disconnect → Discard first);
  otherwise `[Remove] [Cancel]`. Always starts on [Cancel].
- A save that fails → nothing is removed, notice `rm_not_saved`.
- Tab names in the list are the saved names (`>_ web-prod (2)`), never the server's process name.
- A secret that cannot be deleted → code removes the entry anyway (USER-13), records the id in `pending_delete`
  (ids only), and the warning notice `rm_secret_failed` says it is deleted at the next start.

### S8 Disconnect dialog (AC-9; EASE-4; `ConfirmDialog`, starts on [Cancel])
Shown when a file of the connection is unsaved **or** one of its tabs runs a program other than the shell; otherwise
Disconnect runs with no dialog. The same rule covers Remove while connected (S7).
```
 ┌ Disconnect from web-prod ────────────────────────────────────┐
 │ Disconnecting web-prod ends:                                 │
 │ - 1 unsaved file (.env)                                      │
 │ - a program running in >_ web-prod (2)                       │
 │ - 2 terminals                                                │
 │ Discard keeps a copy in the recovery folder.                 │
 │                                                              │
 │ [Save All] [Discard] [Cancel]                                │
 └──────────────────────────────────────────────────────────────┘
```
Buttons: unsaved files → `[Save All] [Discard] [Cancel]`; only running programs → `[Disconnect] [Cancel]` (no
recovery line). Starts on [Cancel], so Enter after an accidental menu pick changes nothing. Programs are counted per
tab (`a program running in {tabs}` / `programs running in {tabs}`, tab names cut at 16 cells, at most 3 then `…`).

### S9 Ask once (secret gone after a reboot or a new run, or keyring locked) — `PromptDialog` with `secret`
Only for a user-started attempt (Connect, Retry, Test). An automatic attempt never opens it: it goes to `keyring
locked · Retry` (locked) or `auth failed`-class states.
```
 ┌ Password for web-prod ───────────────────────────────┐
 │ Password for deploy@host.example.                    │
 │ No keyring service: it is kept until you log out.    │
 │ [••••••••                                          ] │
 │ Enter: OK · Esc: Cancel                              │
 └──────────────────────────────────────────────────────┘
```
Second line by case: `ask_kept_session` (above), `ask_kept_run` (`…kept until vr-ide closes.`), `ask_locked` (`The
keyring did not open: the password is used for this connection until vr-ide closes.`). Passphrase variant: title
`Passphrase for db-backup`, first line `Passphrase for /home/user/.ssh/id_example.`. The field follows the secret
field rules (fixed 8 `•`, Backspace clears, no copy). Esc → row back to `○` (locked: `keyring locked · Retry`),
nothing stored. A wrong value → F7 (one attempt).

### S10 Notices and guards (bottom notice lines; full text, the row keeps the short form)
Notices: `Saved web-prod` · `Removed web-prod` · `Disconnected from web-prod` · `web-prod: host key not accepted;
nothing was saved` · `web-prod: no answer about the host key in 2 minutes; nothing was saved` · `web-prod: the
server's host key is not known yet; Connect to check it` · `web-prod: password rejected by host.example; nothing is
tried again until you Retry or Edit` · `web-prod: the host key of host.example changed; not connected (Details in its
explorer menu)` · `web-prod: the keyring stayed locked; nothing was read or stored elsewhere. Unlock it, then Retry` ·
`web-prod: the saved password no longer matches this connection and was deleted; Edit to enter it again` ·
`web-prod stays connected; Disconnect is in its explorer menu` · `16 connections are open; disconnect one first` ·
`web-prod has 16 terminals open; close one first` · `web-prod is not connected; open it from the explorer first` ·
`Passwords and passphrases cannot be copied from the form.` · `The saved connections were not read; Add is off until
the file is fixed (Details on the SSH section)` · `web-prod not removed: a file is still unsaved` · `web-prod
removed; its saved password could not be deleted from the keyring (<error>) and is deleted at the next start`.

Guards (`ConfirmDialog`, start on [Cancel]; code counts, USER-13):
- Quit with live connections: `1 SSH connection is open (2 terminals); quitting disconnects it.` /
  `2 SSH connections are open (3 terminals); quitting disconnects them.` (SEC-S2-23: names connections and tabs.)
- Reload (`ide.reload`) with live connections (SEC-S2-22): title `Reload vr-ide`, `1 SSH connection is open (2
  terminals); reloading disconnects it and does not reopen its terminals.` / the `{n}` form; [Reload] [Cancel].
  Reload then disconnects every connection in SEC-S2-21 order before the exec; SSH tabs are never handed over.

## §U Code decides (USER-13)
Main action and Enter-highlight per state (S1 table); status text form by width; name from host plus ` (n)` (A5);
`~/` expansion of the key file; store line from the store probe; secret drop from the binding comparison (S3-b);
explorer shown at start (A11); host-key dialog only for user-started attempts, its guard and timeout (S4); hint host
from `ssh -G` (S5); dialog vs no dialog for Disconnect / Remove (S8, S7); remove-anyway with `pending_delete` (S7);
Add off while the store is refused (S1-k); reload guard and disconnect order (S10); panel terminal folder (A12).
The model is asked nothing at run time.

## Tokens (new or changed)
None new. Used: `text`, `dim` (`○`, `user@host`, placeholders, `>_`, `saved` suffix, guarded [Accept], `ssh said:`),
`ok` (`●`, test success), `warning` (`◌`, busy status lines, folder error rows, keyutils lines, root warning, binding
note), `error` (`!`, error status lines, store error row, validation, test failure, no store), `list_selected`,
`selection`, `popup`, `popup_border`, `input`, `button`, `button_selected`, `tab_*`, `status`, `mode_term`. Glyphs:
`○ ● ◌` (Geometric Shapes, the block of the existing `●` / `▸`), `!`, `✓ ✗` (already used), `›` focus mark, `>_`
ASCII, `•` mask. `ok` on the explorer background: add `ok` to the existing explorer contrast test (`theme.rs`
explorer-kind tests) for dark, light and synthwave.

## Components

| Component | Base | Props / variants | Behavior |
|---|---|---|---|
| `SshRow` kinds | `commands/explorer.rs::Row` (+ `ssh: Option<SshRowKind>`: Header, AddRow, StoreError, Connection(id), Status(id), FolderError) | state from the connection model | rebuilt like sections today; replaces `Section.header_row/status_row` |
| Row menu items | `explorer_menu::Item` | `action: MenuAction` (`Command(&str)` or `Ssh(SshAction, ConnId)`); `highlight` index from the state | SSH actions never go through the command registry; the remote_guard sweep (SEC-S2-25) and the spawn allow-list (SEC-S2-26) list every `SshAction` |
| `SecretInput` | `LineInput` | value (zeroized), `saved: bool` | fixed 8-`•` mask, still cursor, Backspace/Delete clear all, no cursor moves, no undo, copy/cut refused with notice; shared by `FormDialog` and `PromptDialog` |
| `FormDialog` | `ui/dialog.rs` (`LineInput`, `button_rows`, `wrap`) | fields: Text, Number, Secret, Radio; mode Add / Edit; result line (≤ 2 rows); per-field error / warning; binding note | Tab order, `›` focus, scroll on a short screen keeping the focused field visible |
| `PromptDialog.secret` | `PromptDialog` | bool | uses `SecretInput` |
| `ConfirmDialog.default` | `ConfirmDialog` | start button index | S4, S7, S8, quit / reload guards start on Cancel |
| `ConfirmDialog.guard` | `ConfirmDialog` | `Option<(accept_index, Duration)>` | input ignored for the duration after open and after each focus move; guarded button dim; Enter never accepts from the default button (S4) |
| `ConfirmDialog.timeout` | `ConfirmDialog` | `Option<(Duration, result)>` | closes with `result` (Cancel) and a notice (S4: 120 s) |
| Editor strip terminal tab | `ui/tabs.rs::label` | `TabKind::Term(id)` (D1) | label rule S6-b; `x` and `ctrl+w` close the shell only; keys S6-d |
| Full-screen status | `ui/ssh_view.rs::render_status` | from `SavedConnection` | ` SSH  name  user@host[:port] · state     f11 exit ` |

## §I i18n keys (new section `[ssh_conn]`; en / vi)

| Key | en | vi |
|---|---|---|
| section | `SSH` | `SSH` |
| add_row | `+ Add connection` | `+ Thêm kết nối` |
| menu_add | `Add Connection…` | `Thêm kết nối…` |
| menu_connect | `Connect` | `Kết nối` |
| menu_disconnect | `Disconnect` | `Ngắt kết nối` |
| menu_stop | `Stop Connecting` | `Dừng kết nối` |
| menu_retry | `Retry` | `Thử lại` |
| menu_new_terminal | `New Terminal` | `Cửa sổ dòng lệnh mới` |
| menu_edit | `Edit…` | `Sửa…` |
| menu_details | `Details…` | `Chi tiết…` |
| menu_remove | `Remove…` | `Xóa…` |
| st_connecting | `connecting…` | `đang kết nối…` |
| st_host_key / _short | `checking host key…` / `host key…` | `đang kiểm tra khóa máy chủ…` / `khóa máy chủ…` |
| st_keyring / _short | `waiting for the keyring…` / `keyring…` | `đang chờ kho khóa…` / `kho khóa…` |
| st_copying / _short | `copying helper {pct} %` / `{pct} %` | `đang chép trình trợ giúp {pct} %` / `{pct} %` |
| st_starting / _short | `starting helper…` / `starting…` | `đang khởi động trình trợ giúp…` / `đang khởi động…` |
| st_reconnecting / _short | `reconnecting ({n}/{max})` / `retry {n}/{max}` | `đang kết nối lại ({n}/{max})` / `thử lại {n}/{max}` |
| st_offline | `offline` | `mất kết nối` |
| st_password_rejected | `password rejected` | `sai mật khẩu` |
| st_key_rejected | `key not accepted` | `khóa bị từ chối` |
| st_passphrase_wrong | `wrong passphrase` | `sai cụm mật khẩu` |
| st_auth_failed | `auth failed` | `đăng nhập lỗi` |
| st_hk_unknown | `host key unknown` | `khóa máy chủ lạ` |
| st_host_key_changed / _short | `host key changed` / `key changed` | `khóa máy chủ đã đổi` / `khóa đã đổi` |
| st_keyring_locked | `keyring locked` | `kho khóa bị khóa` |
| st_mismatch / _short | `saved {secret} does not match` / `no longer matches` | `{secret} đã lưu không khớp` / `không còn khớp` |
| st_invalid | `invalid entry` | `mục không hợp lệ` |
| st_ssh_old / _short | `ssh older than 8.4` / `ssh too old` | `ssh cũ hơn 8.4` / `ssh quá cũ` |
| st_other_window / _mid / _short | `connecting in another window` / `in another window` / `other window` | `đang kết nối ở cửa sổ khác` / `ở cửa sổ khác` / `ở cửa sổ khác` |
| st_needs_input / _short | `server asked for input` / `needs a terminal` | `máy chủ hỏi thêm` / `cần dòng lệnh` |
| st_unreachable / _short | `cannot reach host` / `unreachable` | `không tới được máy chủ` / `không tới được` |
| st_refused | `connection refused` | `bị từ chối kết nối` |
| st_timeout | `timed out` | `hết thời gian chờ` |
| st_not_found | `host not found` | `không thấy máy chủ` |
| st_unsupported | `server not supported` | `máy chủ không hỗ trợ` |
| st_helper_failed | `helper failed` | `trình trợ giúp lỗi` |
| st_no_keyring | `no keyring` | `không có kho khóa` |
| act_retry / act_edit / act_details / act_connect | `Retry` / `Edit` / `Details` / `Connect` | `Thử lại` / `Sửa` / `Chi tiết` / `Kết nối` |
| store_err_row / _mid / _short | `! connection list not read` / `! list not read` / `! list not read` | `! không đọc được danh sách` / `! lỗi danh sách` / `! lỗi danh sách` |
| store_refused_title | `Saved Connections Not Read` | `Chưa đọc được các kết nối đã lưu` |
| store_refused_body | `vr-ide did not read the saved connections in {path}: {reason}. The file is left as it is: fix or move it, then restart vr-ide.` | `vr-ide không đọc các kết nối đã lưu trong {path}: {reason}. Tệp được giữ nguyên: hãy sửa hoặc dời nó, rồi khởi động lại vr-ide.` |
| store_r_link / _not_file / _owner / _mode / _big / _many / _parse | `it is a symbolic link` / `it is not a regular file` / `another user owns it` / `other users can write to it` / `it is larger than 256 KiB` / `it holds more than 128 connections` / `it is not a valid connection list` | `nó là liên kết tượng trưng` / `nó không phải tệp thường` / `nó thuộc người dùng khác` / `người dùng khác ghi được vào nó` / `nó lớn hơn 256 KiB` / `nó chứa hơn 128 kết nối` / `nó không phải danh sách kết nối hợp lệ` |
| store_refused_add | `The saved connections were not read; Add is off until the file is fixed (Details on the SSH section)` | `Chưa đọc được các kết nối đã lưu; Thêm bị tắt tới khi tệp được sửa (xem Chi tiết ở mục SSH)` |
| folder_error / _short | `cannot read: {error}` / `cannot read` | `không đọc được: {error}` / `không đọc được` |
| form_add_title | `Add SSH Connection` | `Thêm kết nối SSH` |
| form_edit_title | `Edit {name}` | `Sửa {name}` |
| f_name / f_host / f_port / f_user | `Name` / `Host` / `Port` / `User` | `Tên` / `Máy chủ` / `Cổng` / `Người dùng` |
| f_auth | `Sign in` | `Đăng nhập` |
| auth_default / auth_password / auth_key | `Default` / `Password` / `Key file` | `Mặc định` / `Mật khẩu` / `Tệp khóa` |
| f_password / f_key_file / f_passphrase / f_start | `Password` / `Key file` / `Passphrase` / `Start folder` | `Mật khẩu` / `Tệp khóa` / `Cụm mật khẩu` / `Thư mục đầu` |
| ph_name / ph_user / ph_start / ph_passphrase / ph_key | `same as host` / `from ssh config` / `home folder` / `none` / `~/.ssh/id_ed25519` | `giống máy chủ` / `theo ssh config` / `thư mục nhà` / `không có` / `~/.ssh/id_ed25519` |
| ph_saved | `saved (type to replace)` | `đã lưu (gõ để thay)` |
| secret_no_copy | `Passwords and passphrases cannot be copied from the form.` | `Không chép được mật khẩu hay cụm mật khẩu từ biểu mẫu.` |
| store_default | `Uses your ssh agent and ~/.ssh/config; nothing is stored.` | `Dùng ssh agent và ~/.ssh/config; không lưu gì.` |
| store_keyring | `Kept in the system keyring.` | `Được giữ trong kho khóa của hệ thống.` |
| store_session | `No keyring service: kept until you log out, then asked once.` | `Không có dịch vụ kho khóa: giữ tới khi bạn đăng xuất, sau đó hỏi lại một lần.` |
| store_run | `No keyring service: kept until vr-ide closes, then asked once.` | `Không có dịch vụ kho khóa: giữ tới khi vr-ide đóng, sau đó hỏi lại một lần.` |
| store_none | `No secure store on this system: choose Default, or start a keyring service.` | `Hệ thống không có kho lưu an toàn: hãy chọn Mặc định, hoặc bật một dịch vụ kho khóa.` |
| note_connected | `Connected now: changes apply at the next connect.` | `Đang kết nối: thay đổi áp dụng ở lần kết nối sau.` |
| note_secret_dropped | `Host, port, user or sign-in changed: enter the {secret} again.` | `Đã đổi máy chủ, cổng, người dùng hoặc cách đăng nhập: hãy nhập lại {secret}.` |
| secret_password / secret_passphrase | `password` / `passphrase` | `mật khẩu` / `cụm mật khẩu` |
| btn_test | `Test connection` | `Thử kết nối` |
| form_keys | `Tab: next field · Enter: Save · Esc: Cancel` | `Tab: ô kế · Enter: Lưu · Esc: Hủy` |
| test_running | `Testing…` | `Đang thử…` |
| test_ok | `Connected as {user} to {host}.` | `Đã kết nối tới {host} với tên {user}.` |
| test_failed | `{reason}` (after `✗ `; a fixed `st_*` text) | `{reason}` |
| test_hk_cancelled | `host key not accepted` | `chưa chấp nhận khóa máy chủ` |
| v_name_bad | `Name: up to 64 characters, no control or invisible characters.` | `Tên: tối đa 64 ký tự, không có ký tự điều khiển hay ký tự ẩn.` |
| v_name_taken | `A connection named {name} already exists.` | `Đã có kết nối tên {name}.` |
| v_host_empty | `Enter a host.` | `Hãy nhập máy chủ.` |
| v_host_bad | ``Host: ASCII without spaces or @ % $ ' " ` ; / \, not starting with -.`` | ``Máy chủ: chỉ ký tự ASCII, không có khoảng trắng hay @ % $ ' " ` ; / \, không bắt đầu bằng -.`` |
| v_host_ipv6 | `An IPv6 address is written in brackets, like [2001:db8::1].` | `Địa chỉ IPv6 được viết trong ngoặc vuông, như [2001:db8::1].` |
| v_port | `Port is a number from 1 to 65535.` | `Cổng là số từ 1 đến 65535.` |
| v_user_bad | ``User: up to 64 ASCII characters without spaces or @ : % $ ' " ` ; / \, not starting with -.`` | ``Người dùng: tối đa 64 ký tự ASCII, không có khoảng trắng hay @ : % $ ' " ` ; / \, không bắt đầu bằng -.`` |
| v_user_root | `The helper runs as root on this server.` | `Trình trợ giúp sẽ chạy với quyền root trên máy chủ này.` |
| v_password_empty | `Enter the password.` | `Hãy nhập mật khẩu.` |
| v_key_path | `Key file is an absolute path or starts with ~/.` | `Tệp khóa là đường dẫn tuyệt đối hoặc bắt đầu bằng ~/.` |
| v_key_missing | `No such file on this computer: {path}` | `Không có tệp này trên máy: {path}` |
| v_key_public | `{path} is a public key; choose the private key file.` | `{path} là khóa công khai; hãy chọn tệp khóa riêng.` |
| v_start_bad | `Start folder is an absolute path, or empty for the home folder.` | `Thư mục đầu là đường dẫn tuyệt đối, hoặc để trống để dùng thư mục nhà.` |
| discard_title / discard_ask | `Discard Changes?` / `The connection form has changes that are not saved.` | `Bỏ thay đổi?` / `Biểu mẫu kết nối có thay đổi chưa lưu.` |
| keep_editing | `Keep editing` | `Sửa tiếp` |
| hk_title | `Unknown Host Key` | `Khóa máy chủ lạ` |
| hk_first | `First connection to {name}: {host}, port {port}. Check that the server's fingerprint is:` | `Lần đầu kết nối tới {name}: {host}, cổng {port}. Hãy kiểm tra dấu vân tay của máy chủ là:` |
| hk_note | `Accept saves it in ~/.ssh/known_hosts; later connections check it silently.` | `Chấp nhận sẽ lưu vào ~/.ssh/known_hosts; các lần sau được kiểm tra tự động.` |
| hk_timeout_note | `No answer in 2 minutes counts as Cancel.` | `Không trả lời trong 2 phút được tính là Hủy.` |
| hk_keys | `Left, then Enter: Accept · Enter or Esc: Cancel` | `Left rồi Enter: Chấp nhận · Enter hoặc Esc: Hủy` |
| hk_accept | `Accept` | `Chấp nhận` |
| hk_cancelled | `{name}: host key not accepted; nothing was saved` | `{name}: chưa chấp nhận khóa máy chủ; không lưu gì` |
| hk_timeout | `{name}: no answer about the host key in 2 minutes; nothing was saved` | `{name}: không có trả lời về khóa máy chủ trong 2 phút; không lưu gì` |
| hk_unknown_notice | `{name}: the server's host key is not known yet; Connect to check it` | `{name}: chưa biết khóa của máy chủ; chọn Kết nối để kiểm tra` |
| hk_unparsed | `host key check failed (see Details)` | `kiểm tra khóa máy chủ thất bại (xem Chi tiết)` |
| hkc_title | `Host Key Changed` | `Khóa máy chủ đã đổi` |
| hkc_body | `The host key of {host} is not the one saved in ~/.ssh/known_hosts. The server may have been reinstalled, or someone may be intercepting the connection. vr-ide does not connect.` | `Khóa của máy chủ {host} khác khóa đã lưu trong ~/.ssh/known_hosts. Máy chủ có thể vừa được cài lại, hoặc có người đang chặn kết nối. vr-ide không kết nối.` |
| hkc_body_plain | `The host key of {host} is not the one saved for it. The server may have been reinstalled, or someone may be intercepting the connection. vr-ide does not connect.` | as in `vi_dialogs.toml` |
| hkc_fix | `If you know why it changed, remove the old key in a terminal, then connect again:` | `Nếu bạn biết vì sao khóa đổi, hãy xóa khóa cũ trong cửa sổ dòng lệnh rồi kết nối lại:` |
| hkc_copy | `Copy Command` | `Chép lệnh` |
| hkc_notice | `{name}: the host key of {host} changed; not connected (Details in its explorer menu)` | `{name}: khóa của {host} đã đổi; chưa kết nối (xem Chi tiết trong menu của nó ở thanh khám phá)` |
| ssh_said | `ssh said: {text}` | `ssh báo: {text}` |
| details_title | `{name}: {reason}` | `{name}: {reason}` |
| old_body | `vr-ide needs OpenSSH 8.4 or newer for saved connections; this system has {version}.` | `vr-ide cần OpenSSH 8.4 trở lên cho các kết nối đã lưu; máy này có {version}.` |
| old_unknown | `an older OpenSSH` | `một bản OpenSSH cũ hơn` |
| input_body | `{host} asked for a one-time code or other input that vr-ide does not answer. Sign in once from a terminal (ssh {target}) to see what it asks; saved connections support password, key file and agent sign-in.` | `{host} hỏi mã dùng một lần hoặc thông tin khác mà vr-ide không trả lời. Hãy đăng nhập một lần từ cửa sổ dòng lệnh (ssh {target}) để xem nó hỏi gì; kết nối đã lưu hỗ trợ đăng nhập bằng mật khẩu, tệp khóa và agent.` |
| jump_body (D-SSH2-64) | `A jump host set in ~/.ssh/config asked for input (a password, a host key confirmation or other input). vr-ide answers only the saved host's own prompts: sign in once from a terminal to trust the jump host's key, and use a key or agent for it.` | `Một máy trung gian đặt trong ~/.ssh/config đã hỏi thông tin (mật khẩu, xác nhận khóa của máy hoặc thông tin khác). vr-ide chỉ trả lời câu hỏi của chính máy chủ đã lưu: hãy đăng nhập một lần từ cửa sổ dòng lệnh để tin khóa của máy trung gian, và dùng khóa hoặc agent cho nó.` |
| locked_notice | `{name}: the keyring stayed locked; nothing was read or stored elsewhere. Unlock it, then Retry` | `{name}: kho khóa vẫn bị khóa; không đọc hay lưu ở nơi khác. Hãy mở khóa rồi chọn Thử lại` |
| mismatch_notice | `{name}: the saved {secret} no longer matches this connection and was deleted; Edit to enter it again` | `{name}: {secret} đã lưu không còn khớp với kết nối này và đã bị xóa; chọn Sửa để nhập lại` |
| close | `Close` | `Đóng` |
| ask_title | `Password for {name}` | `Mật khẩu cho {name}` |
| ask_title_passphrase | `Passphrase for {name}` | `Cụm mật khẩu cho {name}` |
| ask_for | `Password for {target}.` | `Mật khẩu của {target}.` |
| ask_for_passphrase | `Passphrase for {key}.` | `Cụm mật khẩu của {key}.` |
| ask_kept_session | `No keyring service: it is kept until you log out.` | `Không có dịch vụ kho khóa: được giữ tới khi bạn đăng xuất.` |
| ask_kept_run | `No keyring service: it is kept until vr-ide closes.` | `Không có dịch vụ kho khóa: được giữ tới khi vr-ide đóng.` |
| ask_locked | `The keyring did not open: the {secret} is used for this connection until vr-ide closes.` | `Kho khóa không mở được: {secret} được dùng cho kết nối này tới khi vr-ide đóng.` |
| d_title | `Disconnect from {name}` | `Ngắt kết nối khỏi {name}` |
| d_ask | `Disconnecting {name} ends:` | `Ngắt kết nối {name} sẽ kết thúc:` |
| d_unsaved_one / d_unsaved_many | `- {n} unsaved file ({files})` / `- {n} unsaved files ({files})` | `- {n} tệp chưa lưu ({files})` / `- {n} tệp chưa lưu ({files})` |
| d_running_one / d_running_many | `- a program running in {tabs}` / `- programs running in {tabs}` | `- một chương trình đang chạy trong {tabs}` / `- các chương trình đang chạy trong {tabs}` |
| d_terms_one / d_terms_many | `- 1 terminal` / `- {n} terminals` | `- 1 cửa sổ dòng lệnh` / `- {n} cửa sổ dòng lệnh` |
| d_discard_note | `Discard keeps a copy in the recovery folder.` | `Không lưu sẽ giữ một bản sao trong thư mục khôi phục.` |
| btn_save_all / btn_discard | `Save All` / `Discard` | `Lưu hết` / `Không lưu` |
| rm_title | `Remove {name}` | `Xóa {name}` |
| rm_ask | `vr-ide deletes this connection and its saved {secret} from the system keyring.` | `vr-ide xóa kết nối này và {secret} đã lưu trong kho khóa của hệ thống.` |
| rm_ask_plain | `vr-ide deletes this connection.` | `vr-ide xóa kết nối này.` |
| rm_connected | `It is connected: Remove disconnects it first, which ends:` | `Kết nối đang mở: Xóa sẽ ngắt kết nối trước, việc đó kết thúc:` |
| rm_save_note | `Save All saves the files on the server, then removes.` | `Lưu hết sẽ lưu các tệp trên máy chủ, rồi xóa.` |
| rm_helper / rm_helper_stays / rm_shared / rm_recovery_one / rm_recovery_many / rm_unmatched | today's `rforget.ask_helper`, `ask_helper_stays`, `ask_shared`, `ask_recovery_*`, `ask_unmatched` texts with `{target}` → `{name}`, "Forget" → "Remove" | today's vi texts, same edits (`Quên` → `Xóa`) |
| rm_ssh | `~/.ssh (keys, known_hosts, config) is not touched.` | `~/.ssh (khóa, known_hosts, config) không bị đụng tới.` |
| rm_button | `Remove` | `Xóa` |
| rm_done | `Removed {name}` | `Đã xóa {name}` |
| rm_not_saved | `{name} not removed: a file is still unsaved` | `Chưa xóa {name}: vẫn còn tệp chưa lưu` |
| rm_secret_failed | `{name} removed; its saved {secret} could not be deleted from the keyring ({error}) and is deleted at the next start` | `Đã xóa {name}; chưa xóa được {secret} đã lưu khỏi kho khóa ({error}), sẽ xóa ở lần khởi động sau` |
| saved | `Saved {name}` | `Đã lưu {name}` |
| disconnected | `Disconnected from {name}` | `Đã ngắt kết nối {name}` |
| auth_notice | `{name}: {reason} by {host}; nothing is tried again until you Retry or Edit` | `{name}: {host} báo {reason}; không thử lại cho tới khi bạn chọn Thử lại hoặc Sửa` |
| last_tab_closed | `{name} stays connected; Disconnect is in its explorer menu` | `{name} vẫn đang kết nối; Ngắt kết nối nằm trong menu của nó ở thanh khám phá` |
| too_many | `{max} connections are open; disconnect one first` | `Đang mở {max} kết nối; hãy ngắt một kết nối trước` |
| too_many_tabs | `{name} has {max} terminals open; close one first` | `{name} đã mở {max} cửa sổ dòng lệnh; hãy đóng một cái trước` |
| nt_not_connected | `{name} is not connected; open it from the explorer first` | `{name} chưa kết nối; hãy mở nó từ thanh khám phá trước` |
| terms_one / terms_many | `1 terminal` / `{n} terminals` | `1 cửa sổ dòng lệnh` / `{n} cửa sổ dòng lệnh` |
| quit_one / quit_many | `1 SSH connection is open ({terms}); quitting disconnects it.` / `{n} SSH connections are open ({terms}); quitting disconnects them.` | `Đang mở 1 kết nối SSH ({terms}); thoát sẽ ngắt nó.` / `Đang mở {n} kết nối SSH ({terms}); thoát sẽ ngắt chúng.` |
| reload_title | `Reload vr-ide` | `Tải lại vr-ide` |
| reload_one / reload_many | `1 SSH connection is open ({terms}); reloading disconnects it and does not reopen its terminals.` / `{n} SSH connections are open ({terms}); reloading disconnects them and does not reopen their terminals.` | `Đang mở 1 kết nối SSH ({terms}); tải lại sẽ ngắt nó và không mở lại các cửa sổ dòng lệnh của nó.` / `Đang mở {n} kết nối SSH ({terms}); tải lại sẽ ngắt chúng và không mở lại các cửa sổ dòng lệnh của chúng.` |
| tab_starting | ` [starting]` | ` [đang khởi động]` |
| tab_n | `{name} ({n})` | `{name} ({n})` |
| term_starting | `Starting the shell on {name}…` | `Đang khởi động shell trên {name}…` |
| not_connected_row | `{name} is not connected: nothing was changed there; open it from the explorer to connect` | `{name} chưa kết nối: không có gì thay đổi ở đó; mở nó từ thanh khám phá để kết nối` |

Kept and reused: `remote_term.lost_*`, `remote_term.tab_lost`, `terminal.full_exit`, `terminal.close_*`,
`terminal.a_program`, `terminal.full_screen`, `rexplorer.reading`, `rexplorer.delete_*`, `rconnect.err_*` (Details
text), `dialog.*`, the existing Reload button text. Reworded: `explorer.place_offline` ("press Enter on its header to
reconnect" → `ssh_conn.not_connected_row`), `rleave.failed_retry` (drops "run SSH: Retry Connection"). The
`rleave.disconnect_*` / `unsaved_*` texts that name an "SSH workspace" are replaced by `ssh_conn.d_*`. vi strings
follow the existing vi file's terms (`cửa sổ dòng lệnh`, `trình trợ giúp`, `kho khóa`); the i18n parity test covers
the section.

### §F Fit check (worst case, en and vi)
Status lines: room 17 cells (80×24) / 37 cells (160×48) after the 2-cell indent.

| Text | en cells | vi cells | 80×24 form | 160×48 form |
|---|---|---|---|---|
| host key unknown (short) / `· Connect` (long) | 16 / 26 | 15 / 25 | short | long |
| keyring locked / `· Retry` | 14 / 22 | 16 / 26 | short | long |
| mismatch short `no longer matches` / mid `· Edit` / long (password) | 17 / 24 / 36 | 14 / 20 / 32 | short | long (passphrase en 38 → mid; vi 36 → long) |
| invalid entry / `· Edit` | 13 / 20 | 16 / 22 | short | long |
| ssh too old / `ssh older than 8.4 · Details` | 11 / 28 | 10 / 25 | short | long |
| other window / mid / long | 12 / 25 / 36 | 13 / 23 / 36 | short | long |
| needs a terminal / mid / long | 16 / 26 / 32 | 13 / 24 / 27 | short | long |
| store row (`! …`, indent 2): short / long | 15 / 36 | 15 / 37 | short | long (vi exactly 39 with indent) |
| connection row `▸ ○ lab  192.0.2.10` | 19 | 19 | drawn (rule 3) | drawn |
| `<reason>` short: server not supported `not supported` / `không hỗ trợ` (D-SSH2-65) | 13 | 12 | short | long |
| `<reason>` short: helper failed `helper failed` / `trợ giúp lỗi` (D-SSH2-65) | 13 | 12 | short | long |
| folder error short (child indent 4, room 14): `! lỗi đọc` vi (D-SSH2-65) | unchanged | 9 | short | long |
| copying helper short form `40 %` (D-SSH2-65) | 4 | 4 | short | long |
| welcome / explorer `No folder open`: vi `Chưa mở thư mục` (D-SSH2-65) | 14 | 15 | drawn | drawn |

Dialog texts wrap inside 60 cells (S3 messages inside the 46-cell input column); the longest new dialog (S7
connected) is 16 rows, under 24 (the dialog scrolls when the screen is shorter). Menu items are unchanged in width
(`Cửa sổ dòng lệnh mới` 20 + frame fits the existing box, which may cross the `│`). Tab names: 16-cell cut (S6-b).


S2-14 additions (S3 Save/Test results; exact en/vi texts live in `crates/vr-ide/src/i18n/ssh/{en,vi}_form.toml`): `save_delete_failed`, `save_secret_failed`, `save_busy`, `save_gone`, `save_full`, `save_failed`, `store_no_answer`, `st_hk_check_failed`, and `saving` (`Saving…` / `Đang lưu…`, result line while Save runs off the UI thread).

## Accessibility checklist
- No state by colour alone: every state has its own glyph shape (`○ ◌ ● !`) and every busy or error state a status
  line in words; test results start with `✓` / `✗`; validation marks the label with `!` plus a message.
- Visible focus without colour: cursor row `list_selected`; form `›` in column 0 + text cursor; radio
  `(•)`/`( )`; buttons `[ ]` with `button_selected`; a guarded [Accept] is dim and the focus mark still shows.
- Contrast: only existing theme tokens; `ok` on the explorer background joins the existing contrast tests.
- Full keyboard path with existing keys only (A2, S6-d); every menu item, form field and dialog button reachable with
  arrows, Tab, Enter, Esc; mouse reaches the same. The host-key dialog's accept path is named on screen (`hk_keys`).
- Secrets: a fixed 8-`•` mask that hides the length, a still cursor, no copy, cut or undo; never echoed in notices,
  Details, the status row, logs or snapshots (SEC-S2-8, SEC-S2-27); the fingerprint is never truncated.
- Text sizes: worst-case content drawn at 19 and 39 cells (§F); every element has a stated cut rule (row rules 1-4,
  status long / mid / short, tab name 16 cells, status row `shorten_left`, dialogs wrap).

## §K docs/keymap.md changes the build task applies (this spec does not edit the file)
- Line 53 `file.close`: "a focused terminal closes itself instead" → add "; an SSH tab closes only itself, its
  connection stays".
- Line 54 `explorer.new_file`: "a focused terminal opens a new terminal" → add "(in an SSH tab: another SSH tab on
  the same connection)".
- Lines 55-56 `tab.next` / `tab.prev`: add "(steps through the editor tab strip, SSH tabs included; a focused
  terminal, SSH tabs too, sends these keys to its program)".
- Line 71 `terminal.full_screen`: "the active terminal tab" also covers an SSH tab; add "a new SSH tab opens full
  screen".
- Lines 73-74 `terminal.new` / `terminal.close`: add the SSH tab meanings of S6-d (same connection, never local; this
  tab only, the connection stays).
- Line 77 (`remote.connect`) and line 176 (`ssh.connect`): rows removed (Removed UI).
- Lines 128-133 `[terminal]`: after the eight keys add: "In an SSH tab (a server shell in the editor tab strip) the
  same eight keys apply: `ctrl+n` opens another SSH tab on the same connection, `ctrl+w` closes that tab only (the
  connection stays), `` ctrl+` `` shows or hides the local panel, `f1` runs commands on that connection. `f8`, `f9`
  and the other global keys go to the program. To leave an SSH tab: `f11` (out of full screen), then `f1` →
  Explorer: Focus / Next Tab / Focus Editor, or a click."
- Line 188: add "A terminal on a saved SSH connection opens from the connection's explorer menu (New Terminal) or with
  `ctrl+n` in one of its SSH tabs; panel terminals are always local."
- Line 230 Explorer: add "In the SSH section `enter` on the `SSH` header or `+ Add connection` opens the connection
  form; on a connection row it opens the row's menu with the main action highlighted (New Terminal on a connected
  row); on a status line it runs its action; `right` / `left` expand / collapse a connected row."
- Line 231 Explorer menu: add "A connection row's menu lists connection actions without keys."
- Line 234 Dialogs: add "The Unknown Host Key dialog starts on Cancel and ignores input for 500 ms after it opens and
  after each focus move; only `left` (or `tab`) to Accept, then `enter`, accepts; after 2 minutes it closes as
  Cancel. The connection form: `tab` / `shift+tab` move between fields, `enter` saves (runs a focused button), `esc`
  cancels; in a password or passphrase field `backspace` clears the whole value and copy / cut are refused."
- Line 236 Terminal: "an SSH tab connects to the same target again" → "an SSH tab starts a new shell on its connection
  while it is connected"; "or on an SSH workspace" → removed ("a terminal running ssh (an SSH tab, or `ssh`, `mosh`,
  `docker`, `kubectl` typed in it) opens URLs only").

## Removed UI (USER-22: no stubs, no dead entries) — unchanged from v1
- Welcome screen: the START row `SSH: Connect to Host…` (`welcome.remote_connect`, `REMOTE_CONNECT_COMMAND`).
- Command window / palette: the SSH host list (`remote.connect`), `ssh.connect`, every `remote.*` entry; the `ctrl+f1`
  binding and its keymap comment; slash `/ssh`, `/remote`, `/remote forget` and `/ssh` completion (`completion.*` SSH
  parts, `ssh.err_*`).
- Connect progress popup and its Details / root question (`ui/remote_view.rs`, `rconnect.title`, `planning`,
  `checking`, `downloading`, `copying`, `keys_*`, `cancelling`, `details`, `root_*`, `busy`, `no_hosts`, `no_recent`).
- Remote folder pickers `Open Folder on {target}` / `Add Folder on {target}` (start folder is a form field).
- SSH login tabs (`TermRole::SshMain`, `rconnect.login_label`, `login_failed`, `rleave.login_opened`,
  `rconnect.err_auth_needed`, `err_master_gone`) and plain `/ssh` panel tabs (`TermTab.ssh`, `[ssh]` i18n section).
- The per-place explorer section header `SSH: <target>` with its `x` button and its `disconnected — Enter reconnects`
  line (`explorer.disconnected*`, `reconnect_*`), replaced by connection rows.
- Forget: `Forget SSH Target…` menu item and dialog (`rforget.*` except the clean-up texts re-keyed as `ssh_conn.rm_*`).
- Recent-host stores shown nowhere any more: `ssh-recent`, `remote-recent` rows (`ssh.row_*`, `rforget.row_*`).
- Setting `ssh_fullscreen` and its settings.toml comment.

## QC notes (accepted short forms, review minor "AC-5, AC-6")
At 80×24 the row shows only the short form; the `ssh-keygen -R` hint (S5), Retry (menu item 1) and the store name
(form store line) are one Enter away. qc checks AC-5 / AC-6 / SEC-S2-6 there; the leader may reword the ACs.

## Self-check (DESIGN-4: REAL, EASE, design gate §6)
- REAL-1 real content: content set above, worst case (31-char name, 46-char host) drawn at 19 and 39 cells; every
  new state drawn (S1-i, S1-k). pass.
- REAL-2 domain conventions: PhpStorm / WinSCP / Zed field set, fingerprint dialog, reconnect n/3, empty state with
  one Add action. pass. REAL-3 hierarchy: open = one click; rare actions (Edit, Remove, Details) in the menu. pass.
- REAL-4 palette: existing theme tokens only, semantic ok / warning / error. pass. REAL-6 icons: one glyph set
  (Geometric Shapes + existing `✓ ✗ ▸`). pass. REAL-7 copy: short verbs, users' terms, no marketing. pass.
  REAL-8 states: empty, loading, error, partial (folder error), refused store, long content drawn. pass.
- EASE-2 steps counted (Main tasks). EASE-3 one primary action per screen: form [Save] (Enter), host key
  [Cancel] as the safe default with a named accept path, row = Connect. pass. EASE-4 errors at the field with the
  fix, typed text kept; Remove confirms; Disconnect / Remove ask when they would end running programs or unsaved
  work; Enter, Enter on a connected row opens a terminal, never disconnects. pass.
- EASE-5 walked as a new user: "where do I add SSH?" → the `SSH +` header is always drawn, and a window with no
  folder but saved connections opens with the explorer on it (A11). "how do I get back from full screen?" → `f11
  exit` on the status row. "how do I leave the SSH tab?" → f11, then f1 or a click (S6-d). "did closing the tab
  disconnect?" → notice F10. pass.
- Design gate: DESIGN-2 skills read; DESIGN-3 spec only, no mockup; DESIGN-11 TUI: text wireframes, no browser page.

## Open questions
None open. v1 Q1 changed by the reviewer (A11); Q2 and Q3 kept (A2, A3); D-SSH2-4 records them.

## Changelog
- 2026-12-13 v1 (SSH2-UI, developer, UI design mode): first draft for the reviewer's approval (D-SSH2-2).
- 2026-12-13 v2 (SSH2-DESIGN fix round 1): all 7 majors and 9 minors of review_SSH2-DESIGN.md and the Q1 ruling
  applied: fixed 8-`•` secret mask (SEC-S2-8); S4 host/port from the store, 500 ms guard, Enter-never-accepts, 120 s
  timeout, user-started only (SEC-S2-17); new states host key unknown, keyring locked (30 s), secret mismatch, invalid
  entry, store refused, ssh < 8.4, other window, server asked for input, run-only store line, 17th-tab notice, reload
  guard (SEC-S2-1/3/6/7/9/13/16/19/22/30); binding = host, port, user, sign-in, key file (SEC-S2-9); validation
  rules and texts (SEC-S2-3); connected row Enter → New Terminal, one Disconnect/Remove dialog for unsaved files and
  running programs; SSH tab key table and keymap.md edit list; explorer at start for remote-only windows; `lab` row;
  `ssh -G` hint host; pending_delete text; `ssh said:` line; A5/A9 details; QC note; `id_example` seed.

UI_SPEC_DONE
