# Review FR-12

## Files read
- crates/vr-fs/src/file_index.rs (diff, fold(), nucleo-matcher 0.3.1 normalize table): read

## Findings
[minor] crates/vr-fs/src/file_index.rs:~516 — test covers only a, e, o, u, d-stroke, not the range edges
Scenario: a regression in the i (U+1EC8..1ECB) or y (U+1EF2..1EF9) arms, or in capital handling via the even/odd rule, would pass the suite.
Fix: add needles/names such as "Ỳ/ỹ" (y), "Ị/ị" (i), "Ậ", "Ợ", "Ữ" (capital stacked marks) with plain needles.

[minor] the `top 2` assertion — only partly meaningful
Scenario: it does check that the two names outrank the unrelated third and that tie-break order (byte length: sửa 5 < đọc 6) holds, but it pins the order to a byte-length tie-break rather than to anything FR-12 is about.
Fix: optional; compare as a set, or leave as is.

## Verification
- Table: checked all code points U+1EA0..U+1EF9 against Unicode. a 1EA0..1EB7, e 1EB8..1EC7, i 1EC8..1ECB, o 1ECC..1EE3, u 1EE4..1EF1, y 1EF2..1EF9 are all correct. Capitals are even and lowercase odd across the whole range, including Ỳ(1EF2)..ỹ(1EF9). Nothing outside the block is touched (1EFA.. are not Vietnamese and return None).
- Missed letters: ầ ẫ (1EA7, 1EAB), ợ (1EE3) and ữ (1EEF) are inside the range and now fold. Single-mark ă â ê ô ơ ư đ (U+00E2, 00EA, 00F4, 0103, 0111, 01A1, 01B0) are in nucleo's table (lowercase) and their capitals are handled by the existing fold fallback (FR-11), unchanged.
- Highlight indices: fold maps char to char, so indices line up. It stays one char in, one char out.
- FR-11: the new branch only fires for the 1EA0..1EF9 range, so Đ/Ă/Ơ/Ư (outside it) go through the old path unchanged. The FR-11 test still passes.
- `cargo test -p vr-fs`: 75 passed, 0 failed (1 ignored), the new test included. Other test binaries pass.

## Rule check FR-12
| Rule | Result |
|---|---|
| BASE-16 (reuse) | pass: extends the existing fold, no duplicate |
| BASE-50 (read-only) | pass |
| BASE-15 (no pkill) | pass |
| Tests for changed behavior | pass (minor gaps above) |

No blocker or major findings.

APPROVED

## Quick pass re-check
Diff read: crates/vr-fs/src/file_index.rs in worktree fr12q (tests only, no production change).
- Finding 1 (i/y/capital coverage): fixed. The new test `file_index_query_folds_stacked_marks_on_i_y_and_capitals` covers ky/kỳ (y arm), i/ỉ (i arm), an/Ấn and o/Ổ (capital stacked marks, with plain and accented needles). The developer's mutation runs for the i, y, o and a arms each failing a test are consistent with these cases.
- Finding 2 (top 2 order): fixed. The assertion now compares sorted vectors, so it no longer depends on the byte-length tie-break.
- Lowercase-only fold gap: acceptable. Matching is case-insensitive, so the fold and the case it keeps have no effect a user can see. Both sides fold the same way, so a case change cannot alter any match or any highlight index. A mutation with no observable behavior difference needs no test. The capital-letter cases still guard the range arms for the even/odd upper-case mapping at the level that matters (the base letter).
- No new issues; nothing outside the tests changed.

APPROVED
