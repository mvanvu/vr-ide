# Review FR-11

## Files read
- crates/vr-fs/src/file_index.rs (diff + query body): read
- crates/vr-ide/src/commands/palette.rs (caller, lines 365-385): read
- nucleo-matcher 0.3.1 chars.rs / chars/normalize.rs: read
- 04_dev_FR-11.md: read

## Findings
[major] crates/vr-fs/src/file_index.rs:135-139 — Needle fold does not match haystack fold for capital-only Vietnamese letters (Đ, Ă, Ơ, Ư)
Scenario: nucleo's normalize table has only the lowercase forms (U+0111 đ→d, U+01B0 ư→u, U+01A1 ơ→o); the capitals U+0110, U+0102, U+01A0, U+01AF are not in it. The haystack is processed normalize-then-lowercase (chars.rs:134-143), so "Đóng.md" becomes "đong" (capital Đ is lowercased to đ, not d). The needle "đóng" or "dong" is folded to "dong", so it does not match "đong". "đóng" -> "Đóng.md" and "dong" -> "Đóng.md" (and "uu" -> "Ưu...", "ơ"/"o" -> "Ơ...", "an" -> "Ăn...") find nothing, while the same names in lowercase match. Capitalised Đ-words (Đóng, Đường, Điều) are common file and command titles, and the brief explicitly asks about đ/Đ. (Derived from source; not run.) The needle "Đóng" (uppercase, case-sensitive) still matches, so the test inputs hide it.
Fix: also fold the needle so it equals what the haystack produces: after normalize, map the four capitals + case via nucleo_matcher::chars::to_lower_case only for the ignore_case branch, and make plain needles match "đ" haystack chars by mapping đ/ư/ơ/ă to ASCII only when the haystack side does the same. Simplest robust option: pre-fold the haystack too (normalize each char of the candidate text after lowercasing it, i.e. normalize(to_lower_case(c))) and pass it as the haystack with config.normalize = false; keep needle as is. Add tests: "đóng"/"dong"/"Đong" vs "Đóng.md", "uu" vs "Ưu.md", "an" vs "Ăn.md".

[minor] crates/vr-fs/src/file_index.rs (test) — test covers no capital-initial accented names (Đ, Ư, Ơ, Ă) and no uppercase accented needle with a lowercase haystack, so finding 1 passes unnoticed.
Fix: add those cases as above.

## Verified OK
- Root cause correct: needle was passed raw, nucleo folds only the haystack.
- Combining range U+0300..U+036F covers all Vietnamese tone marks and the horn U+031B, breve U+0306, hook U+0309, dot below U+0323; dropping them is safe for NFD needles. NFD haystacks still match via fuzzy skipping.
- Performance: one String allocation per query; no per-file cost added.
- Callers: palette.rs:377 and :430 both use FileIndex::query, so palette and go-to-file get the fix; no other caller.
- English ranking unchanged (ASCII passes through normalize unchanged; only the needle copy is new). Smart case keeps working off the folded needle; uppercase accented needle stays case-sensitive.
- Tests were not rerun (notes show vr-fs 73+8+5+2 and palette 38 passed).

## Rule check FR-11
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only file_index.rs changed |
| BASE-2 | pass | signature unchanged |
| BASE-3 | pass | red/green in notes; test exists |
| BASE-4 | pass | run results in notes |
| BASE-16 | pass | reuses nucleo_matcher::chars::normalize |
| BASE-37 | fail | reporter's capital Đ/dong case ("Đóng" by "dong"/"đóng") was not exercised and does not work |
| BASE-47 | pass | single reader path through query |
| other BASE/COST | n-o / self-attested | notes carry a Rule compliance section |

CHANGES_REQUESTED

## Fix round 1 re-check
Files read: crates/vr-fs/src/file_index.rs (round diff `git diff HEAD`, whole): read. Only that file changed; no stray hunk (the only reformat is the test array that gained entries).

Finding 1 (capital Đ/Ă/Ơ/Ư): fixed. `fold` normalizes via nucleo, and for a capital nucleo leaves alone lowercases it, normalizes, and uppercases the ASCII result (Đ->D, Ư->U, Ơ->O, Ă->A). Traced: haystack "Đóng.md" -> "Dong.md"; needles "đóng"/"dong" -> "dong" (case-insensitive, matches), "Đóng" -> "Dong" (case-sensitive, matches). Smart case is preserved because a folded capital stays uppercase. The fold is char-for-char (1 char in, 1 char out), so highlight indices and the `offset` calculation are unchanged; '/' handling unaffected (ASCII). Non-Latin capitals (e.g. Cyrillic) fall back to `c`, as before. English/ASCII path unchanged. Tests now cover Đóng/Ưu/Ăn/Ơ with accented, plain and capital needles. Developer evidence: vr-fs and palette tests pass, guard clean.

[minor] file_index.rs:166 — a String is allocated and every path is folded on each query for every file (O(files) allocations per keystroke, including ASCII-only paths). No wrong behavior. Fix (optional): skip folding when `path` is ASCII (borrow the Cow) or fold into one reused buffer.

APPROVED

## Quick pass re-check
Files read: crates/vr-fs/src/file_index.rs (quick-pass diff, whole): read; only that file changed.
- ASCII paths are borrowed as is (fold is the identity on ASCII, so behavior is unchanged); non-ASCII paths are folded into one reused `fold_buf`, cleared per file. `text` is used only within its iteration (base slice, offset count, `Utf32Str::new`), never stored in `hits`, so the borrow is sound and results are unchanged.
- Char-for-char fold keeps indices valid; the new test asserts "dong" -> "src/Đóng.rs" with indices [4,5,6,7], which is correct (4-char "src/" prefix + 4 matched chars), and an ASCII path match.
- Minor finding at :166 resolved. No new findings.

APPROVED
