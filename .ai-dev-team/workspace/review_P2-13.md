# Review P2-13 (Agent pane)

Verdict: APPROVED (0 high, 0 medium, 2 low, 2 info). Tests: 277 passed, 0 failed (orch_agent orch_board team place i18n). target-rev deleted.

## Checked OK
- Sanitising: every Feed text goes through display_line (flatten ws, safe_text::sanitize of ESC/C0/C1/bidi, max 200); view task/model too; renderer filters again; long lines cut by display width (truncate + set_stringn). Hostile snapshots (dark/light, 120x40/80x24) show ^[ and <U+202E> placeholders, no raw controls.
- Keys: no new key. Without a row agent Enter is consumed (no-op); Left/Right/Tab cycle is a no-op with 0 agents; Esc closes pane then board; scroll clamps (Home/End via +-isize/2 safe).
- Pane lives in BoardTab: steps aside for new session/picker via the P2-11 anchor; place table row LocalOnly + remote test; polling untouched (set_views only redraws on a changed list).
- i18n en/vi complete, same keys.

## Findings
- L1 (low): at 80x24 (panel ~31 cols) the identity line "state/role/task" is cut: the task ID is not visible, and the footer loses the token counts. Readable but not compact; consider putting task on the model line or dropping labels when narrow.
- L2 (low): Enter on the Board with no agent gives no feedback (silent). Maybe flash the "none" message or leave Enter unhandled.
- I1 (info): set_views compares full Vec<AgentView> (64 x 20 lines) per push; fine at tick rate, but compare a cheap revision if the pusher runs per frame (P2-0b).
- I2 (info): known gap, not a finding: runtime does not feed the pane yet (P2-0b / P2-9 follow-up).
