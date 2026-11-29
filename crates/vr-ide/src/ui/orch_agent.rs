//! The Agent view of the AI panel (P2-13, AC-O8): the header (role, task, model, state), the last
//! events of one worker's stream as one line each, and a cost / usage footer. State and keys live
//! in `ai::agent_tab`; the lines come from `orch::stream` typed events (`Tracker::feed`).
//!
//! Every text drawn is stream text written by a model or a tool: it is data (SEC-O6). The views
//! already hold `stream::display_line` output; it is filtered once more here before it is
//! measured or drawn, so ESC, C1 and BIDI controls never reach the terminal.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::orch_board::truncate;
use crate::ai::agent_tab;
use crate::app::App;
use crate::orch::stream::{FeedKind, Usage, display_line};
use crate::orch::tools::AgentState;
use crate::theme::Theme;

fn clean(s: &str, max: usize) -> String {
    display_line(s, max)
}

fn state_text(app: &App, s: AgentState) -> &'static str {
    match s {
        AgentState::Running => app.t("orch_agent.s_running"),
        AgentState::Waiting => app.t("orch_agent.s_waiting"),
        AgentState::Done => app.t("orch_agent.s_done"),
        AgentState::Failed => app.t("orch_agent.s_failed"),
        AgentState::Stalled => app.t("orch_agent.s_stalled"),
    }
}

fn state_style(s: AgentState, theme: &Theme) -> Style {
    match s {
        AgentState::Running => Style::default().fg(theme.ai_accent()),
        AgentState::Waiting => theme.attention,
        AgentState::Done => theme.ok,
        AgentState::Failed => theme.error,
        AgentState::Stalled => theme.warning,
    }
}

fn kind_label(app: &App, k: FeedKind) -> &'static str {
    match k {
        FeedKind::Text => app.t("orch_agent.k_text"),
        FeedKind::Tool => app.t("orch_agent.k_tool"),
        FeedKind::Result => app.t("orch_agent.k_result"),
        FeedKind::Error => app.t("orch_agent.k_error"),
        FeedKind::Other => app.t("orch_agent.k_other"),
    }
}

fn kind_style(k: FeedKind, theme: &Theme) -> Style {
    match k {
        FeedKind::Text => theme.text,
        FeedKind::Tool => Style::default().fg(theme.ai_accent()),
        FeedKind::Result => theme.dim,
        FeedKind::Error => theme.error,
        FeedKind::Other => theme.dim,
    }
}

fn footer(app: &App, cost: Option<f64>, usage: Option<Usage>, turns: u64) -> String {
    match (cost, usage) {
        (Some(c), Some(u)) => app.tf(
            "orch_agent.footer",
            &[
                ("cost", &format!("{c:.4}")),
                ("input", &u.input_tokens),
                ("output", &u.output_tokens),
                ("turns", &turns),
            ],
        ),
        _ => app.t("orch_agent.no_usage").to_string(),
    }
}

pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let base = theme.text;
    let w = usize::from(area.width);
    for y in area.y..area.y + area.height {
        buf.set_stringn(area.x, y, " ".repeat(w), w, base);
    }
    let Some(tab) = &app.ai.board else { return };
    let Some(pane) = &tab.agent else { return };
    let put = |buf: &mut Buffer, y: u16, x: u16, text: &str, style: Style| {
        let room = usize::from(area.x + area.width).saturating_sub(usize::from(x));
        buf.set_stringn(x, y, truncate(text, room), room, style);
    };
    let (title, hint) = (app.t("orch_agent.title"), app.t("orch_agent.hint"));
    let view = agent_tab::current(tab);
    let n = tab.agents.len();
    let at = tab.agents.iter().position(|v| v.handle == pane.handle);
    let head = match at {
        Some(i) => format!(" {title} {}/{n}", i + 1),
        None => format!(" {title}"),
    };
    put(
        buf,
        area.y,
        area.x,
        &head,
        base.add_modifier(Modifier::BOLD),
    );
    let hint_w = hint.chars().count();
    if w > head.chars().count() + hint_w + 2 {
        put(
            buf,
            area.y,
            area.x + (w - hint_w - 1) as u16,
            hint,
            theme.dim,
        );
    }
    let Some(v) = view else {
        let msg = if tab.agents.is_empty() {
            app.t("orch_agent.none")
        } else {
            app.t("orch_agent.missing")
        };
        if area.height > 1 {
            put(buf, area.y + 1, area.x + 1, msg, theme.dim);
        }
        return;
    };

    // Two identity lines: state, role and task; then the model. The state word is coloured.
    if area.height < 3 {
        return;
    }
    let seg = |buf: &mut Buffer, x: &mut u16, y: u16, label: &str, value: &str, st: Style| {
        let l = format!("{label} ");
        put(buf, y, *x, &l, theme.dim);
        *x += l.chars().count() as u16;
        put(buf, y, *x, value, st.add_modifier(Modifier::BOLD));
        *x += value.chars().count() as u16 + 2;
    };
    let mut x = area.x + 1;
    let y = area.y + 1;
    let state = state_text(app, v.state);
    let task = clean(&v.task_id, 32);
    let role = clean(v.role, 32);
    // Full line with labels when it fits; else the task ID, state and role without labels, the
    // least useful (role, then labels) dropped first so the task ID always shows.
    let labels = [
        app.t("orch_agent.state"),
        app.t("orch_agent.role"),
        app.t("orch_agent.task"),
    ];
    let full_w: usize = labels.iter().map(|l| l.chars().count() + 1).sum::<usize>()
        + state.chars().count()
        + role.chars().count()
        + task.chars().count()
        + 4;
    if full_w < w {
        seg(
            buf,
            &mut x,
            y,
            labels[0],
            state,
            state_style(v.state, theme),
        );
        seg(buf, &mut x, y, labels[1], &role, base);
        seg(buf, &mut x, y, labels[2], &task, base);
    } else {
        put(buf, y, x, &task, base.add_modifier(Modifier::BOLD));
        x += task.chars().count() as u16 + 1;
        put(
            buf,
            y,
            x,
            state,
            state_style(v.state, theme).add_modifier(Modifier::BOLD),
        );
        x += state.chars().count() as u16 + 1;
        put(buf, y, x, &role, theme.dim);
    }
    if !v.model.is_empty() {
        let mut x = area.x + 1;
        seg(
            buf,
            &mut x,
            y + 1,
            app.t("orch_agent.model"),
            &clean(&v.model, 48),
            base,
        );
    }

    // Feed: the newest lines that fit between the identity line and the footer.
    let feed_top = area.y + 3;
    let foot_y = area.y + area.height - 1;
    let room = if area.height >= 5 {
        usize::from(foot_y - feed_top)
    } else {
        usize::from((area.y + area.height).saturating_sub(feed_top))
    };
    pane.page.set(room);
    if v.feed.is_empty() && room > 0 {
        put(
            buf,
            feed_top,
            area.x + 1,
            app.t("orch_agent.no_events"),
            theme.dim,
        );
    }
    let end = v.feed.len().saturating_sub(pane.back.min(v.feed.len()));
    let start = end.saturating_sub(room);
    let label_w = [
        FeedKind::Text,
        FeedKind::Tool,
        FeedKind::Result,
        FeedKind::Error,
        FeedKind::Other,
    ]
    .iter()
    .map(|k| kind_label(app, *k).chars().count())
    .max()
    .unwrap_or(4);
    for (i, f) in v.feed[start..end].iter().enumerate() {
        let y = feed_top + i as u16;
        let label = format!("{:<label_w$} ", kind_label(app, f.kind));
        put(buf, y, area.x + 1, &label, kind_style(f.kind, theme));
        put(
            buf,
            y,
            area.x + 1 + label.chars().count() as u16,
            &clean(&f.text, 400),
            if matches!(f.kind, FeedKind::Error) {
                theme.error
            } else {
                base
            },
        );
    }
    if area.height >= 5 {
        let mut text = footer(app, v.cost_usd, v.usage, v.turns);
        if text.chars().count() + 2 > w
            && let (Some(c), Some(u)) = (v.cost_usd, v.usage)
        {
            text = format!(
                "${c:.4} · {}/{} · {}",
                u.input_tokens, u.output_tokens, v.turns
            );
        }
        put(buf, foot_y, area.x + 1, &text, theme.dim);
    }
}
