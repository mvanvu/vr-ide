# Review FX-MIN (57fab3b) — re-check of final-review UI minors 2–9

Verdict: APPROVED (minors only)

## Files read
- crates/vr-ide/src/commands/cleanup.rs — read
- crates/vr-ide/src/ui/cleanup_view.rs — read
- crates/vr-ide/src/ui/ai_view.rs — read
- crates/vr-ide/src/ui/orch_monitor.rs — read
- crates/vr-ide/src/ui/welcome.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/commands/cleanup_tests.rs, ui/tests/orch_monitor_tests.rs, ui/tests/welcome_tests.rs, ai/usage_sync_tests.rs — read

## Earlier findings
| # | Finding | State |
|---|---|---|
| 2 | total "up to" with unknown sizes | fixed on the total line ("7.4 GiB + unknown"); the Clean all dialog still says "up to" (F1) |
| 3 | freed total repeated in title and total line | fixed (total line gone while running/done); opened F2 at narrow widths |
| 4 | Close pushed off at narrow widths | fixed: Rescan, Clean all, Clean selected drop first, Close stays; `keep_end` keeps "esc close"; tested at 40/50/80, en and vi |
| 5 | bare "(14:05)" in tab label | fixed: `tabs.usage_as_of` " (as of 14:05)" / " (lúc 14:05)", in both language files |
| 6 | "Pull request:" for a branch; PR number cut | header fixed ("Pull request #7 · commits: 1 · url", "Branch: … · commits: n"); the detail line still says "Pull request:" (F3) |
| 7 | vi explorer.goto_file | fixed: "Cây thư mục: Đi tới tệp trong thư mục" |
| 8 | vi "Monitor:" prefix | fixed in [mon_pr] and [mon_apply]; one "màn hình Monitor" left (F4) |
| 9 | no add cue on the welcome row | fixed: dim "+ add" / "+ thêm" after the label, inside the click target |

## Findings
[minor] F1 commands/cleanup.rs:783 — the Clean all confirm builds `{size}` with `items_size`. The same 6 items therefore read "Total to free (6 items) 7.4 GiB + unknown" on the list, then "Clean all: remove 6 items (up to 7.4 GiB)?" in the dialog the user confirms.
Fix: use `items_total_size` there (and in the selected-items confirm when it can hold a size-unknown row).

[minor] F2 cleanup_view.rs:249-300 + en/vi `cleanup.finished`/`progress` — the measured freed total (AC-D3) now lives only in the title status. That status is cut from the end to `room`, and the freed size is last in the string.
Scenario: at 50 columns (room ≈ 34) "done: 2 of 3 removed · at least 3.5 GiB freed" shows as "done: 2 of 3 removed · at least 3…", so the total freed is shown nowhere. The deleted total line kept it at every width.
Fix: put the size first ("{freed} freed · {removed} of {n} removed", vi likewise), or keep the total line only when the status had to be cut.

[minor] F3 orch_monitor.rs:430 — the detail still uses `d_pr` "Pull request: {where} · commit {commit}". For a run without a PR it reads "Pull request: team-rules/1 (local only) · commit 0123456789ab", which the header now correctly calls "Branch:".
Fix: add a `d_branch` key (en "Branch: {where} · commit {commit}", vi "Nhánh: …") and choose it as the header does.

[minor] F4 vi.toml:1321 `mon_pr.switched_off` — "…hãy duyệt nó trong màn hình Monitor…", while the vi view title is "Giám sát".
Fix: "màn hình Giám sát".

[minor] F5 cleanup_tests.rs (`cleanup_view_clean_all_confirm_fits_narrow_widths`) — the test asserts only "Cancel" at 40/50 columns. The three-button dialog ("Remove all", "Only the regenerable ones", "Cancel", 49 cells) can lose its two action buttons and still pass.
Fix: assert every button label (en and vi) at 40 and 50.

## Rule check FX-MIN
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | the footer drop order, PR/branch header form and size wording are decided in code (cleanup_view.rs:461-470, orch_monitor.rs:672-688, cleanup.rs:463-472) |
| USER-20 | pass | notes: one `cargo check --workspace --all-targets`, no tests run; snapshots listed for the gate |
| i18n en/vi, no literal keys | pass | new keys `welcome.recent_add`, `tabs.usage_as_of`, `orch_monitor.pr_header_num`, `orch_monitor.pr_header_branch`, `cleanup.plus_unknown` are in both files, in the same sections; removed `cleanup.total_running`/`total_done` are gone from both files and have no remaining reference |

## Re-check quick pass 1
Diff: 5195eaf (worktree ws2-fx-min). Files read: commands/cleanup.rs, commands/cleanup_tests.rs, i18n/en.toml, i18n/vi.toml, ui/orch_monitor.rs; ui/cleanup_view.rs `status()` (unchanged, read to check the claim about `progress`).

Verdict: APPROVED (one minor left)

| # | State |
|---|---|
| F1 | fixed: the Clean all confirm uses `items_total_size` ("7.4 GiB + unknown"); test updated |
| F2 | fixed for Done (en/vi `finished` puts the size first; test at 50 cols). Running: the developer's claim holds only partly, see F2b |
| F3 | fixed: `d_branch` "Branch:" / "Nhánh:" when the run has no URL; key is in both files |
| F4 | fixed: "màn hình Giám sát" |
| F5 | fixed: all three button labels asserted at 40 and 50 cols |

Checking the developer's claim about `progress` / `progress_between` (cleanup_view.rs:229-317). `room` = width − 2 − title − 2: en ("Disk Cleanup") 34 at 50 cols and 24 at 40; vi ("Dọn ổ đĩa") 37 and 27. When the item's action does not fit, `status()` falls back to `progress_between`. That keeps the size only while the line itself fits `room`; then `truncate` cuts from the end, which is where the size sits:
- en 50 cols, measured size: "2/3 · freed so far 4.0 GiB" (26) fits; throttled, only the busy suffix is cut. Confirmed.
- en 50 cols, a removed item not measured: "2/3 · freed so far at least 3.5 GiB" (35) > 34 → "…at least 3.5 G…". Refuted.
- en 40 cols: even "2/3 · freed so far 4.0 GiB" (26) > 24 → "…freed so far 4.0 …". Refuted.
- vi 40 cols with "ít nhất": "2/3 · đã giải phóng ít nhất 3.5 GiB" (34) > 27 → cut. Refuted. Two-digit counts ("12/15") or sizes ≥ 100 make every case 2-3 cells worse.

[minor] F2b cleanup_view.rs:276-289 + en/vi `cleanup.progress_between` — during a run at 40 columns (and at 50 columns once an item is "not measured"), the freed-so-far size, the only progress total left after the total line was removed, is cut mid-number.
Fix: put the size first in `progress_between` ("freed so far {freed} · {i}/{n}", vi "đã giải phóng {freed} · {i}/{n}"), as `finished` now does. Or add a last tier in `status()` that shows only "{freed} · {i}/{n}" when `progress_between` exceeds `room`. Add a test at 40 cols with an unmeasured removed item.

## Rule check FX-MIN quick pass 1
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | wording and label choice made in code (orch_monitor.rs:430-434, cleanup.rs:783) |
| USER-20 | pass | notes: one cargo check, no tests run; snapshots listed for the gate |
| i18n en/vi, no literal keys | pass | `orch_monitor.d_branch` added to both files; `finished` changed in both; no key used without an entry |

## Re-check quick pass 2
Diff: ae8bbf6 (worktree ws2-fx-min): cleanup_view.rs, cleanup_tests.rs, en/vi `cleanup.progress_min`. `truncate` (orch_board.rs:50) keeps at most `room - 1` cells plus "…" when the string is longer than `room`.

Verdict: APPROVED (F2b fixed except one boundary; minor)

Widths used: the room beside the title is `wu - title - 2`: en 24/34/64 and vi 27/37/67 at 40/50/80 cols. When the title yields while running, the room is `wu - 1` = 37/47/77. Sizes checked: "4.0 GiB", "at least 4.0 GiB" (16), "at least 123.4 GiB" (18), vi "ít nhất 123.4 GiB" (17); counters "2/3" and "12/15".
- **80 cols:** the `line(what)` branch is unchanged, with avail = 64 − 25 − 28 = 11 ≥ `MIN_WHAT`. The status fits beside the title, so the title stays and the 80-col title-truncation tests and the running_80x24 snapshot keep their text. Confirmed.
- **50 and 40 cols, not throttled:** `progress_min` ("at least 123.4 GiB · 12/15" = 26 en, 25 vi) fits beside the title or in the yielded row. The size is whole. Confirmed.
- **Throttled, generally:** `status()` appends " · " + busy after `between`, which picks the full form when `width(full) <= room`. When full == room exactly, `st` is longer than `room` and `truncate` replaces the last cell of the size with "…". Reachable at 40 cols with the title yielded (room 37):
  - en: "2/3 · freed so far at least 123.4 GiB" (37), or "12/15 · freed so far at least 4.0 GiB" (37) → "…at least 123.4 Gi…".
  - vi: "2/3 · đã giải phóng ít nhất 123.4 GiB" (37) → same.
  Refuted for this boundary only; the `progress_min` path has the same `==` edge.
- **Done, vi 40 cols:** the title does not yield in Done. "giải phóng ít nhất 123.4 GiB · xong: …" is cut at 27 to "giải phóng ít nhất 123.4 G…". en Done keeps its size ("at least 123.4 GiB free…"). Refuted for vi ≥ 100 GiB with an unmeasured item.

[minor] F2c cleanup_view.rs:258-275 and 451-461 — the freed size can still lose its last cell at 40 cols in two cases. While throttled, when the full or min form is exactly `room` wide. In Done for vi, when the title stays beside "giải phóng ít nhất ≥100 GiB".
Fix: in `between`, compare against `room - busy_w` (the busy part goes first anyway), or build `st` so the busy suffix is dropped before `main` is cut. Let the title yield in `Phase::Done` too (same check as Running).
Test: the new test runs "2/2" with Flow::Running only, although its comment claims two-digit counters. Add a throttled case at 40 cols with "12/15" and a ≥100 GiB unmeasured total, and the vi Done case.

## Rule check FX-MIN quick pass 2
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | the form (full / min / title yields) is chosen in code by width |
| USER-20 | pass | one cargo check; tests not run |
| i18n en/vi, no literal keys | pass | `cleanup.progress_min` added to both files |

## Re-check fix round 1
Diff: bd4f486 (worktree ws2-fx-min): cleanup_view.rs `status()` / title row, cleanup_tests.rs table test (`#[test]` present at :2561).

Verdict: CHANGES_REQUESTED (one case; the new test will go red at the gate)

How the fix works: `status()` drops the busy reason when `main + busy_w > room`, so in Running `st` is `main` alone. `between` picks the full words only when they fit by themselves, else `progress_min`. Running and Done let the title yield (room = `wu` = width − 2). `truncate` keeps at most `room − 1` cells + "…" when the string is longer than `room`.

Per flow, at 30–120 cols, en/vi, counters to 98/99 and 99/99, sizes to 999.9 GiB:
- **Running / Slowed / PausedInput:** the full form fits only when it fits whole; otherwise `progress_min`, whose worst case is "at least 999.9 GiB · 98/99" (26 en) or "ít nhất 999.9 GiB · 98/99" (25 vi), ≤ 28 at 30 cols. The reason is dropped before `main` is cut. Size whole. Confirmed.
- **Measuring (Scanning, read from code):** the title row shows only "scanning i/n…", with no size. The size is on the total line, whose right side is cut only to `wu` (cleanup_view.rs:543) while the left label yields (:545). "999.9 GiB + unknown" / "999.9 GiB + chưa rõ" (19) fits at 30. Confirmed.
- **Done, en:** "at least 999.9 GiB freed · done: …" is cut after the size at 30 (keeps 27: "…GiB freed · …"). Confirmed.
- **Done, vi, 30 cols, unmeasured item, ≥ 100 GiB:** the size part "giải phóng ít nhất 999.9 GiB" is 28 cells = `wu`. `finished` continues with " · xong: …", so `st` is longer than 28 and `truncate` keeps 27 cells: "giải phóng ít nhất 999.9 Gi…". The size is cut. The new table test runs exactly this case (w=30, Lang::Vi, gib=999 → about 998.x GiB, unmeasured=true, done=true), so it fails at the gate. 31 cols and up are fine.
- **80-col expectations:** unchanged. Running keeps `line(what)` + reason (avail accounts for `busy_w`); Done (45 cells) fits beside the title, so the title stays.

[minor UI / gate-blocking test] F2d cleanup_view.rs:300-317 (Done) + en/vi `cleanup.finished` — vi Done at 30 cols with an unmeasured item and ≥ 100 GiB cuts the last cell of the size. `cleanup_view_title_row_never_cuts_the_freed_size` asserts that case and will fail.
Fix: in Done, when `finished` is wider than `room`, use a short key `cleanup.finished_min`: en "{freed} freed", vi "giải phóng {freed}" (28 cells: fits because nothing follows it). Or build `st` as the size part plus a rest that alone is cut.

Out of scope, noted: in Listed, the title's "{n} selected · up to X" is still cut from the end at 40 cols and below. It is the selected size, not a freed size; the total line and the confirm dialog show sizes whole.

## Rule check FX-MIN fix round 1
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | the form and the reason drop are decided in code by width |
| USER-20 | pass | one cargo check; the predicted test failure found by reading |
| i18n en/vi, no literal keys | pass | no key added in this round (a `finished_min` fix must add en and vi) |

## Re-check fix round 2
Diff: c6796c5 (worktree ws2-fx-min): cleanup_view.rs Done arm, en/vi `cleanup.finished_min`, cleanup_tests.rs (table test and the 120x40 report test).

Verdict: APPROVED

- **F2d fixed.** In Done, `status()` uses `finished` only when it fits `room`, else `finished_min` (en "{freed} freed", vi "giải phóng {freed}"), with nothing after the size. Worst case at 30 cols (`wu` 28): en "at least 999.5 GiB freed" 24, vi "giải phóng ít nhất 999.5 GiB" 28 = `room`. Since `truncate` cuts only strings longer than `room`, the size is whole. A busy reason in Done is dropped first (round 1 rule). 30–120 cols, en/vi: size whole in every case. Confirmed.
- **The table test really runs vi / 30 / 999 / unmeasured / Done.** The loops enumerate Lang::Vi × w=30 × gib=999 × unmeasured=true × done=true (Flow::Running).
  - `unmeasured` now adds the removed item "3f2a9c1d0b7e" (the fixture's stopped container, cleanup_tests.rs:272) with mark Done and `freed = None`. That makes `freed_text` "ít nhất …" exactly when unmeasured, and the new guard asserts this.
  - Done gives `r` and the waiting item measured sizes (0.5 GiB + 1 MiB), so the total is 999.5 GiB. `size_label` formats `{v:.1}` (janitor.rs:341), so before=97 rounds to "999.0"/"999.5" and the `contains("999.")` guard holds.
- **The updated 120x40 assertions match.** In Done at 120 cols, beside = 104 and "at least 2.1 GiB freed · done: 4 of 4 removed" (45) fits, so the title stays and the full form shows. The total line is gone in Done (pass 1), so asserting "Freed, measured" absent is right. Both old expectations would have failed at the gate since pass 1.
- **Note (no change asked):** the notes say the full form is "tried again" once the title yields. In Done the title yields only when even `finished_min` does not fit beside it. Between about 52 and 66 cols the row therefore keeps the title and shows "{freed} freed" without the count, although the full form would fit if the title yielded. The size is whole; only the count wording is lost, and the item rows still show it.
- **Outside the brief's range, noted:** `size_label` prints 1000.0–1023.9 GiB with one more digit ("1023.9 GiB") before switching to TiB. vi Done at exactly 30 cols would then need 29 cells and lose the last one.

## Rule check FX-MIN fix round 2
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | full or short wording chosen in code by width (cleanup_view.rs Done arm) |
| USER-20 | pass | rustfmt check and one queued cargo check; no tests run |
| i18n en/vi, no literal keys | pass | `cleanup.finished_min` added to both files next to `finished` |
