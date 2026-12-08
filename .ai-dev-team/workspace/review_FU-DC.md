# Review FU-DC (ab2fb8c on 344dfcd)

Files read: cleanup_view.rs, janitor.rs, janitor_tests.rs, cleanup_tests.rs, en.toml, vi.toml (all read); snapshots not changed.

## Checks
- Give-way order: Listed full -> `selected_min` -> title yields (same two forms on the full row) -> size alone. `yields` is decided on the short form vs `beside`; `listed_text(room)` then picks full or short, so when the title stays the short form always fits. Correct. Done: yields when the status at `beside` is too wide, or when the full sentence fits only on the whole row; `full > wu` leaves the old `finished_min` path. Correct. Running unchanged.
- Width math: all via `width_of` (ratatui Span width, unicode-aware). vi worst Listed form "tối đa 999.9 GiB" = 16 <= 18 cells at 20 cols. Done test counts `chars()`, which is >= width for NFC vi text, so the asserted range is conservative.
- size_label: rounded-1000 check cannot disagree with `{:.1}` (x*10 correctly rounded is monotonic against 9999.5), so no "1000.0 xiB" and max 9 cells to 999.9 TiB; 999.95 GiB, 1000-1023.9 GiB -> "1.0 TiB". u64::MAX gives "16384.0 TiB" (11 cells), unreachable for a disk size and already self-consistent in the existing `huge` test.
- i18n: `cleanup.selected_min` literal in code, present in en.toml and vi.toml, same placeholders.
- Tests fail before the change: Listed test (old code truncated the size from the front of "{n} selected · up to X" at 20-~30 cols), Done test (old code kept the title and showed `finished_min` at 52-66 cols), size_label asserts 1000<<30 -> was "1000.0 GiB". Assert the right thing (size whole in row; full sentence in row).
- Snapshots: 80x24/120x40 Listed/Done fit beside the title, no size >= 1000 in the repo's expected text (grep of 998.5-1029 KiB/MiB/GiB/TiB found none). No drift expected.

## Notes (not findings)
- size_label is shared (notice, log, free-space line): 1000-1023 KiB/MiB now read "1.0 MiB/GiB" (up to 2.4% over). Pinned by a test; acceptable.
- Uncertain until the gate: the Listed test goes down to 20 columns through the whole-app `text()`; if the app layout at 20 cols gives the editor less than the full width the row asserts fail. Existing tests start at 30.

APPROVED
FINDINGS 0
