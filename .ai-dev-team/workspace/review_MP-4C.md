CHANGES_REQUESTED MP-4C (round 0)

Scope: commit e28e257d, read as of that commit. Nothing was built, run or seen on a screen. Counts: 0 blocker, 1 major, 2 minor.

Skills loaded: `ai-dev-team:code-review-checklist`, `ai-dev-team:security-review-checklist`.

## Findings

[major] crates/vr-ide/src/place_jobs.rs:638 — "Open as Picture" gives up the text while the server is not connected (BASE-23)
Scenario: `logo.svg` of an SSH place is open as text, saved, and the link drops. The palette still offers "Open as Picture" (`candidates` asks only `svg_text`, and `file.open_as_picture` is `Placed`). `media::open` (media.rs:583) looks at the file for LOCAL only; for a server file it always returns `Ok`, so `replace_doc` drops the text, cursor and undo history at once. The next frame finds no connection (media.rs:994) and shows "Not connected to the server". "Open as Text" then fails too ("not opened: disconnected"), so the user has neither form until the link is back. If the file was deleted on the server while the link was down, the tab still says `InSync`, the check at :623 lets it pass, and the last copy of the text is lost. The other direction and LOCAL keep the old tab when the switch fails; only this route does not.
Fix: in `open_as_picture`, before `media::open`, when `!connected(app, place)`: warn with `rfile.not_opened_disconnected` and return. It is then asked again after a wait too, since the queued call runs the whole function. Test (MP-4T): SSH text tab, link down, command -> same document id and text, one message; link up -> it switches.
Left open by this fix (uncertain, small): connected, the file deleted a moment ago and its event not here yet. Closing that needs a `seen` call on a place job before the replacement.

[minor] crates/vr-ide/src/app.rs:969 — a picture replaced by its text does not move up in the recent files
Scenario: LOCAL `logo.svg` is open as a picture, five other files are opened after it, then a search result in `logo.svg` is chosen. The "already open" branch (:936) and `add_doc` (:1037) both call `remember_recent`, the `replace_doc` branch does not, so the file stays sixth on the welcome page and in `/recent`. With the text already open the same choice puts it first.
Fix: `self.remember_recent(&path)` in the `Some(i)` arm.

[minor] crates/vr-ide/src/commands/file.rs:799 — "This works only on an SVG file" is shown on an SVG file (USER-25)
Scenario: the user binds a key to `file.open_as_text` and presses it twice. The second press is on an SVG already open as text; the message says it works only on an SVG. The same happens at :809 with the picture command over a picture.
Fix: do nothing when the active tab already has the asked form (`svg_text` in `as_text`, `svg_picture` in `as_picture`), or a text such as "This SVG is already open as text".

## Looked at and right
- `replace_doc`: the new document has a new id, so `DocRef`, media answers, reload and disk check answers and the explorer's snapshot miss it. Highlighter: `reset` stays set while a picture is shown and restarts at the next sync, also after a rename. Git: `forget_doc_at` on the own place. Find box: cache dropped, a waiting rescan reads the text again. View, selection and scroll are new. Recovery is published from the live documents each frame. Path and place stay, so the watch stays valid.
- Unsaved text: `replace_doc` has three callers. Two replace a tab only when `svg_picture` holds; the third checks unsaved and deleted again on each run of the queue.
- One tab per path: `find_form` is asked at the start, after the wait and at the answer. A second open of the same file is blocked behind the first and then finds its tab. Save As closes an unmodified other tab on its target. Every lookup compares place and path.
- A failed picture-to-text switch: LOCAL returns before the replacement and frees the replace gate; SSH reports once, now or late, and the picture stays.
- Outside link: `OpenOutsideText` carries place and path; a yes goes through the same route with the permission and replaces only that path's tab.
- Callers of `open_path` / `open_at` / `open_at_then` (explorer Enter and click, Open File, Go to File, recent, welcome, command line, `/config`, `/keymap`, link without a line): picture is right for each. Text: search results, link with a line, New File, menu, label, palette, session.
- Session: `serde(default)` loads old files; `as_text` on another kind falls through to the normal route.
- Label: `text_at` is cleared and set on each frame of a media tab, read only for an active SVG picture inside the editor area. Dialog, menu, palette, find box and strip terminal take the mouse first. The press returns before a pan starts.
- A late server text takes the keys to the editor, as the explorer's and New File's server opens already do; not filed.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/app.rs | read (diff; open, replace, close, mouse and command routes) |
| crates/vr-ide/src/commands/dialog.rs | read (diff) |
| crates/vr-ide/src/commands/explorer.rs | read (diff; open and New File) |
| crates/vr-ide/src/commands/explorer_menu.rs | read (diff; open and choose) |
| crates/vr-ide/src/commands/file.rs | read (diff; open, close, Save As) |
| crates/vr-ide/src/commands/find.rs | read (diff; cache and rescan) |
| crates/vr-ide/src/commands/palette.rs | read (diff; list and accept) |
| crates/vr-ide/src/commands/search.rs | read (diff; gate, mark, open_result) |
| crates/vr-ide/src/i18n/en.toml | read (diff) |
| crates/vr-ide/src/i18n/vi.toml | read (diff) |
| crates/vr-ide/src/links.rs | read (diff) |
| crates/vr-ide/src/media.rs | read (diff; open, ensure, apply, mouse) |
| crates/vr-ide/src/place_jobs.rs | read (diff; queue, open, Save As, reload, disk check) |
| crates/vr-ide/src/place_table.rs | read (diff) |
| crates/vr-ide/src/session.rs | read (diff; restore and snapshot) |
| crates/vr-ide/src/ui/media_view.rs | read (diff; render) |

## Rule check MP-4C
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 16 files, all of the board row; the search.rs test change is forced by the new route |
| BASE-2 | pass | `open_path`, `open_at`, `open_at_then`, `OpenOutside` keep their signatures; `ask_outside` changed and both callers follow |
| BASE-6 | pass | `rule-checks.sh comments MP-4C`: only `other`; the task's lines read, at most 3 lines each, no history |
| BASE-7 | pass | `rule-checks.sh commits` ok; one English imperative line, no attribution, only crates/ files of the task |
| BASE-9 | pass | commands and menu item check tab or row again (file.rs:794, 804; explorer_menu.rs:306); session paths still go through `tab_file` |
| BASE-16 | pass | `DocRef`, `defer`, `forget_doc_at`, `cmd_title` reused; `created` shares `open_as_text`; `warn_read_only` taken out instead of copied |
| BASE-20 | pass | old code of `created` moved, imports used; `candidates` has one caller |
| BASE-22 | pass | `open_text` / `open_text_at_then` follow `open_path` / `open_at_then`; command ids follow `file.*` |
| BASE-23 | fail | place_jobs.rs:638, text to picture on a server without a connection (major above) |
| BASE-32 | pass | D-MP-1, D-MP-3, D-MP-12 followed in links.rs:690, search.rs:1295, session.rs:995; Go to Line not touched |
| BASE-47 | pass | own search of `id()`, `revision()`, `version()` and index users matches the notes' `## Readers`; none missed (recent files is the caller's side, minor above) |
| BASE-56 | pass | one flag through the existing routes, no setting |
| AC-13 | pass | code part: 4 texts in en.toml and vi.toml each; menu and label use the command title |
| AC-14 | pass | code part: menu, palette, label, "Open as Picture", session, search and links with a line all wired; the failure case is under BASE-23 |
| SEC-MP-14 | pass | app.rs:978 puts in a freshly opened document, no flag of the old one is changed; unsaved refused at place_jobs.rs:620; reload and recheck ask `media::is` first; one tab per path as above |
| SEC-MP-15 | pass | names through `shown` / `sanitize` (place_jobs.rs:619, 640; app.rs:963); label and titles are fixed texts |
| USER-5 | pass | no key bound for either command; no keymap file in the commit |
| USER-13 | pass | the form is chosen by code from file kind, line and session; the only question is the existing one about outside links |
| USER-21 | pass | added lines name no project, customer, host or account |
| USER-25 | pass | short everyday sentences in both languages; the wrong moment of `svg_only` is the minor above |

CHANGES_REQUESTED MP-4C

## Re-check round 1
Scope: commit 24a59afa, read as of that commit; the three findings, the open point, the new server read. Nothing was built, run or seen on a screen. New: 0 blocker, 1 major, 1 minor.

### Earlier findings
| Finding | State | Evidence |
|---|---|---|
| 1 major, text given up without a connection | fixed | place_jobs.rs:637 warns and returns before anything is replaced; a queued call runs the whole function again (:627), so it asks again after a wait |
| 1, open point: file deleted, event not here yet | fixed | the read at :649 fails with `NotFound`, :667 marks the tab `DeletedOnDisk` and says `media.gone`; the text stays. A later event on the file waits behind this job on the same key, so a file made again is noticed |
| 2 minor, recent files | fixed | app.rs:971 |
| 3 minor, false "only on an SVG" | fixed | file.rs:799 and :809 do nothing when the tab already has the asked form |

### New findings

[major] crates/vr-ide/src/place_jobs.rs:662 — a Save As asked while the picture is being read is dropped without a word
Scenario: SSH, `logo.svg` open as text and saved, the read takes over 300 ms. The user asks "Open as Picture", then Save As `copy.svg`. The Save As check has only the target as key (:1365), so it runs; `start_save` then needs `logo.svg` too and is queued behind the read (:941). The read's answer replaces the document (new id). The queued `start_save` finds no document and ends at `job.doc.find(app)?` (:920). If the check itself is late, its answer ends at :1389 the same way. `copy.svg` is never written, the "waits" notice goes away, no message comes. An open Save As dialog holds `drain`, so the read's answer stays waiting for as long as the user types the name. The same happens in the other order: Save As check still running, then "Open as Picture". Text typed before the Save As is safe (`only_copy` refuses the switch), so no unsaved text is lost, but the user believes there is a copy.
The same root gives the wrong form: a search result with a line, or "Open as Text" in the explorer, chosen during the read finds the text tab and stops there; the older request then puts the picture over it.
Fix: the later request wins. Keep a mark on the tab while the read runs, clear it when a Save As starts on the tab or `find_form` finds the tab with `as_text`, and let the answer keep the text when the mark is gone. For the other order, give the Save As check the tab's own path as a second key, so the picture waits behind it. At least: a warning "copy.svg was not saved" at :920 (`How::As`) and :1389 instead of a silent return. Test (MP-4T): hold the read, Save As, release: `copy.svg` exists, or one message says that it does not.

[minor] crates/vr-ide/src/place_jobs.rs:649 — an SVG of 8 to 16 MiB passes the check and then cannot be drawn
Scenario: SSH, a 10 MiB SVG open as text, "Open as Picture". The check reads with `MAX_IMAGE_FILE` (64 MiB, cut to the server's 16), all of it is sent, the text goes. The picture's own read asks with `MAX_SVG_FILE` (media.rs:1043) and shows "This file is too large to show". "Open as Text" brings the text back; cursor and undo history are gone. LOCAL also shows that message in place of the text.
Fix: `vr_media::MAX_SVG_FILE` at :649 (the tab is an SVG here). The server then refuses it before sending and the text stays.

### The new server read, case by case
- Typed: `only_copy` refuses after the read, one message. Typed and saved: the save waits behind the read (same key), the tab is still modified at the answer, so the text stays and the save runs next.
- Reload, disk check: wait behind the read; after a switch their `DocRef` or `media::is` stops the text route. Asked before it: the switch waits and decides again.
- Tab closed, place closed, workspace switched: the document is not found or the list is cleared; nothing is applied. Another path in the tab: dropped (:657).
- Explorer rename or delete: waits behind the read, then acts on the tab as it is by then. Rename first: the switch waits and takes the new path.
- Link lost: `NotConnected` gives the disconnected message; no answer in time gives the time-out text; the text stays.
- Two switches at once: the second waits; after a good first one its document id is gone, after a failed one it tries again and gives its own message.
- Claim: always given back. The job leaves the list before its answer is applied; a worker that ends without an answer gives `rfile.stopped`, no thread gives `rfile.no_thread`. The read has a deadline (base + 16 s), the same as a text open.
- Unreadable, no regular file, over 16 MiB, changed during the read: one error with the name, text kept. 8 to 16 MiB: minor above.
- `read_media` does not move the version a save expects (vr-remote fs.rs:1199).
- LOCAL: same order of checks and same `media::open` as before (:634); no job is made.

### Limits in the notes
- Deleted between the good read and the picture's first read: accepted. The result is the same as a deletion one second after any switch.
- SVG sent twice over SSH: accepted (at most 16 MiB; 8 MiB with the minor fixed).
- Link out of the folder without a permission in this session: accepted. A text tab on such a link needed the permission when it opened; what is left is a file swapped for a link later, and then text and an error stay.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/place_jobs.rs | read (diff; queue, open, save, Save As, reload, disk check) |
| crates/vr-ide/src/app.rs | read (diff; open_form, replace_doc) |
| crates/vr-ide/src/commands/file.rs | read (diff; Save As answer) |
| crates/vr-ide/src/media.rs | read (open, ensure, apply, read_failure) |
| crates/vr-remote/src/fs.rs | read (read_media, read_max, error kinds, deadline) |

## Rule check MP-4C
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 3 files, each hunk belongs to a finding |
| BASE-6 | pass | `rule-checks.sh comments MP-4C`: place_jobs.rs lines only `other`; :647 and :660 mark traps, at most 3 lines, no history |
| BASE-9 | pass | after the read the tab, its path, unsaved text and deletion are asked again (place_jobs.rs:654 to 662) |
| BASE-16 | pass | `connected`, `run_on`, `defer`, `DocRef`, `read_media` and existing texts reused; `only_copy` and `show_picture` stand once |
| BASE-23 | pass | menu, palette and label end in the same functions; SSH without a connection now keeps the text like LOCAL with a missing file |
| BASE-32 | pass | D-MP-3 and D-MP-12 kept: `media.gone` at :668 and :686 |
| BASE-47 | fail | a queued Save As holds the old document's id (:920, :1389) and is not in the notes' `## Readers` (major above) |
| BASE-56 | pass | no option, setting or text added |
| AC-13 | pass | no new text; the used ones are in en.toml and vi.toml |
| AC-14 | pass | both directions work for LOCAL and SSH; the late-request case is under the major |
| SEC-MP-14 | pass | place_jobs.rs:693 puts in a fresh document; unsaved refused before and after the read; one tab per path |
| USER-25 | pass | used texts are short and plain |

CHANGES_REQUESTED MP-4C
