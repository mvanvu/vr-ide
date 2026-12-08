# Review FU-CAL (commit 6c2aee1) — APPROVED

Files read: crates/vr-ide/src/ui/welcome_calendar.rs (read), crates/vr-ide/src/ui/tests/welcome_tests.rs (read). Callers read: welcome.rs page_reserve use (hint pairing, list caps), take_units, first_fit.

- pick_page meets D-WS2-20: bordered iff width >= BOX_WIDTH and rows >= 3*weeks+7 and bordered page non-empty, else plain. No density comparison left; Unit::weight and the (n, lines) return are gone (grep: no remaining users).
- Bottom-up dropping unchanged (take_units / rank_rows untouched); prefix test asserts it.
- page_full_rows is used only by page_reserve (welcome.rs hint pairing and list caps); it now counts the bordered page at w >= 50, the card only exists at >= 52, so the right column and other sections see only a +2 row reserve on non-folded days, which is the intended "lists give way for the bordered page". `least` stays the plain minimum, so fallback to plain still shows a card.
- Fold: aligned x {full " · ", short " · ", short "  "} then "Sao " x same; first_fit uses CalLine::width (unicode cells) <= w=54, so no overflow; failure falls to separate Sao and gods rows. Width at the card is always 54, aligned fit implies unaligned fit, so no fold/border change from alignment.
- Week strip / narrow path (< 52, strip) untouched.
- New table test asserts the rule over 3 month shapes x 8 widths x heights 30..50 plus exact minimum windows; it fails on master (120x40 six-week month was plain there). Updated GF15 tests are consistent with the rule. Not run (batch gate); snapshot list in the notes is plausible and must be reviewed by diff at the gate (COMPACT-13).

Leader choices:
(a) Keep the fallback. Uniform would cost the fold (one more fact row) on most days for a cosmetic gain; both forms are fully on-grid and readable. Not a finding.
(b) Keep. 108-109 wide windows have a 50-cell column and no card at all (week strip on the right), so there is no unbordered grid to complain about; lowering PAGE_MIN_WIDTH to 50 would widen the plain/bordered card to a size not designed or tested. Not a finding.

FINDINGS 0
APPROVED
