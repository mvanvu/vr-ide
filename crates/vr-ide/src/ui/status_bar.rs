//! Status bar (`READ/EDIT file · Ln x, Col y · LF/CRLF · UTF-8`) and the notice lines above it.
//! Notices get their own rows (up to three, wrapped) so a long startup notice stays readable
//! even at 40 columns; Escape dismisses the one shown.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;
use vr_core::{DiskState, LineEnding};

use crate::app::{App, Focus, NoticeLevel, encoding_name};
use crate::remote::lifecycle::Tone;
use crate::theme::Theme;

const MAX_NOTICE_ROWS: u16 = 3;

/// Esc dismisses the oldest notice only when nothing else takes the key first: a dialog,
/// the palette and the find box (either scope) use it themselves, and in edit mode the
/// first Esc leaves for read mode (D151). The on-screen hint must hold in every state.
fn esc_dismisses(app: &App) -> bool {
    app.dialog.is_none()
        && app.palette.is_none()
        && matches!(app.focus, Focus::Editor | Focus::Explorer)
        && !(app.focus == Focus::Editor && app.edit_mode())
}

/// Text of the notice shown (the front one) with a hint about the rest; its detail (if any) comes
/// last.
pub fn notice_text(app: &App) -> Option<String> {
    let n = app.notices.front()?;
    let more = app.notices.len() - 1;
    let esc = esc_dismisses(app);
    // A focused terminal gives Esc to its program; a click on the notice dismisses it there.
    let click = crate::commands::terminal::has_keys(app);
    // Esc is a key name and stays as it is in every language.
    let key = if esc {
        Some("Esc")
    } else if click {
        Some(app.t("status.click"))
    } else {
        None
    };
    let suffix = if more > 0 {
        let key = key.map_or_else(String::new, |k| format!(" · {k}"));
        let more = app.tf("status.more_notices", &[("n", &more)]);
        format!("  ({more}{key})")
    } else if let Some(k) = key.filter(|_| n.level != NoticeLevel::Info) {
        format!("  ({k})")
    } else {
        String::new()
    };
    let detail = n
        .detail
        .as_ref()
        .map_or_else(String::new, |d| format!("  {d}"));
    Some(format!("{}{suffix}{detail}", n.text))
}

/// Greedy word wrap by display width; a word longer than a row is split.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in text.split_inclusive(' ') {
        let mut word = word;
        if used > 0 && used + width_of(word.trim_end()) > width {
            lines.push(String::new());
            used = 0;
        }
        while width_of(word.trim_end()) > width {
            let mut cut = 0;
            let mut cw = 0;
            for c in word.chars() {
                let ch = width_of(c.encode_utf8(&mut [0; 4]));
                if cw + ch > width {
                    break;
                }
                cut += c.len_utf8();
                cw += ch;
            }
            if cut == 0 {
                // A single glyph wider than the row: drop it rather than loop.
                word = &word[word.chars().next().map_or(0, char::len_utf8)..];
                continue;
            }
            lines.last_mut().unwrap().push_str(&word[..cut]);
            lines.push(String::new());
            word = &word[cut..];
            used = 0;
        }
        lines.last_mut().unwrap().push_str(word);
        used += width_of(word);
    }
    lines.iter().map(|l| l.trim_end().to_string()).collect()
}

/// The notice as at most `rows` rows of `width` cells; a cut ends in `…`.
fn notice_lines(text: &str, width: u16, rows: u16) -> Vec<String> {
    let mut lines = wrap(text, usize::from(width));
    let rows = usize::from(rows.max(1));
    if lines.len() > rows {
        lines.truncate(rows);
        let last = lines.last_mut().unwrap();
        while !last.is_empty() && width_of(last) + 1 > usize::from(width.max(1)) {
            last.pop();
        }
        last.push('…');
    }
    lines
}

/// Rows the oldest notice needs at `width` (0 without notices).
pub fn notice_rows(app: &App, width: u16) -> u16 {
    let Some(text) = notice_text(app) else {
        return 0;
    };
    (wrap(&text, usize::from(width)).len() as u16).clamp(1, MAX_NOTICE_ROWS)
}

pub fn render_notice(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    let (Some(text), Some(n)) = (notice_text(app), app.notices.front()) else {
        return;
    };
    if area.height == 0 {
        return;
    }
    let style = match n.level {
        NoticeLevel::Info => theme.info,
        NoticeLevel::Warning => theme.warning,
        NoticeLevel::Error => theme.error,
    };
    let width = usize::from(area.width);
    for (i, line) in notice_lines(&text, area.width, area.height)
        .iter()
        .enumerate()
    {
        buf.set_stringn(area.x, area.y + i as u16, line, width, style);
    }
}

pub fn render(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    render_bar(buf, area, app, theme);
}

/// The remote segment drawn at the bar's left edge: the longest text of the link state that
/// takes at most half the bar (the shortest one otherwise). Returns the cells it took.
fn render_remote(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) -> u16 {
    let Some(seg) = crate::remote::lifecycle::segment(app) else {
        return 0;
    };
    let width = usize::from(area.width);
    let budget = width / 2;
    let text = seg
        .tiers
        .iter()
        .map(|t| format!(" {t} "))
        .find(|t| width_of(t) <= budget)
        .unwrap_or_else(|| format!(" {} ", seg.tiers[2]));
    let style = match seg.tone {
        Tone::Normal => theme.status,
        Tone::Warning => theme.status.patch(theme.warning),
        Tone::Error => theme.status.patch(theme.error),
    };
    let used = width_of(&text).min(width);
    buf.set_stringn(area.x, area.y, &text, width, style);
    used as u16
}

fn render_bar(buf: &mut Buffer, area: Rect, app: &App, theme: &Theme) {
    if area.height == 0 {
        return;
    }
    buf.set_style(area, theme.status);
    // A remote window names its server and link state first, whatever has the focus.
    let used = render_remote(buf, area, app, theme);
    let area = Rect::new(area.x + used, area.y, area.width - used, area.height);
    if area.width == 0 {
        return;
    }
    // A focused terminal, the SSH tab shown in the editor area included: its status, never
    // that of the document hidden under it (D-SSH2-36).
    if crate::commands::terminal::focus_slot(app).is_some() {
        crate::ui::terminal_view::render_status(buf, area, app, theme);
        return;
    }
    let width = usize::from(area.width);
    // Branch, ahead/behind and the parent-repo label (M7-4a); sanitized by `git`.
    let git = crate::git::status_label(app);
    // A terminal shown in the editor area without the focus: the workspace line, never the
    // document hidden under it (D-SSH2-36).
    let doc = match crate::commands::terminal::shown_editor(app) {
        Some(_) => None,
        None => app.active_doc(),
    };
    let Some(doc) = doc else {
        let root = if app.workspace.is_empty() {
            app.t("welcome.no_folder").to_string()
        } else {
            app.workspace.label()
        };
        let branch = git.as_ref().map(|g| (g.full.as_str(), g.short.as_str()));
        let root = workspace_line(&root, branch, width);
        buf.set_stringn(area.x, area.y, root, width, theme.status);
        return;
    };
    let rope = doc.buffer.text();
    let head = doc.buffer.selection().primary().head;
    let line = rope.char_to_line(head);
    // On a long line counting graphemes from its start would cost a walk of the whole line
    // per frame; there Col counts chars instead.
    let pos = if crate::ui::editor_view::is_long(rope.line(line)) {
        vr_core::Pos {
            line,
            col: head - rope.line_to_char(line),
        }
    } else {
        vr_core::text::char_to_pos(rope, head)
    };
    let eol = match doc.line_ending {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
        LineEnding::Cr => "CR",
    };
    let (ln, col) = (pos.line + 1, pos.col + 1);
    let at = app.tf("status.position", &[("line", &ln), ("col", &col)]);
    let at_short = app.tf("status.position_short", &[("line", &ln), ("col", &col)]);
    let plain = [
        format!(" · {at} · {eol} · {} ", encoding_name(doc)),
        format!(" · {at} "),
        format!(" {at_short} "),
    ];
    // With git, each position tier comes first with the full, then the short branch text; the
    // branch is given up before the file name, and only after every shorter form failed.
    let mut rights: Vec<String> = Vec::new();
    if let Some(g) = &git {
        for (i, r) in plain.iter().enumerate() {
            let r = if i == 2 {
                format!(" · {}", r.trim_start())
            } else {
                r.clone()
            };
            rights.push(format!(" · {}{r}", g.full));
            rights.push(format!(" · {}{r}", g.short));
        }
    }
    rights.extend(plain.iter().cloned());
    let (mut long, mut short) = (String::new(), String::new());
    let mut flag = |l: &str, s: &str| {
        long.push(' ');
        long.push_str(l);
        short.push(' ');
        short.push_str(s);
    };
    if doc.read_only {
        flag(app.t("status.read_only"), app.t("status.read_only_short"));
    }
    // A server document's file lives on its server, not on this disk: the flag follows the
    // document's own place, whatever is focused.
    let remote = !crate::commands::file::doc_place(app, app.active).is_local();
    match doc.disk_state {
        DiskState::ChangedOnDisk if remote => {
            flag(app.t("rlife.flag_changed"), app.t("status.changed_short"))
        }
        DiskState::DeletedOnDisk if remote => {
            flag(app.t("rlife.flag_deleted"), app.t("status.deleted_short"))
        }
        DiskState::ChangedOnDisk => flag(app.t("status.changed"), app.t("status.changed_short")),
        DiskState::DeletedOnDisk => flag(app.t("status.deleted"), app.t("status.deleted_short")),
        DiskState::InSync => {}
    }
    let path = app.active_name();
    let file = doc
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
    // Room for the file name and a cut mark.
    let need = width_of(&file) + 1;
    // The mode badge (D145) comes first and also separates the path from the bar's edge; it
    // shrinks to its initial when the full word would leave no room for the file name with
    // the shortest position.
    let ((word, initial), badge_style) = if app.edit_mode() {
        (
            (app.t("status.mode_edit"), app.t("status.mode_edit_initial")),
            theme.mode_edit,
        )
    } else {
        (
            (app.t("status.mode_read"), app.t("status.mode_read_initial")),
            theme.mode_read,
        )
    };
    let badges = [
        format!(" {word} "),
        format!(" {initial} "),
        format!("{initial} "),
    ];
    // The badge shrinks to its initial before EOL and encoding are dropped (D156); the last
    // tier still keeps a space before the path.
    let fits = |b: &String, r: &str| width_of(b) + width_of(r) + width_of(&short) + need <= width;
    let badge = badges[..2]
        .iter()
        .find(|b| fits(b, &plain[0]))
        .or_else(|| badges.iter().find(|b| fits(b, &plain[2])))
        .unwrap_or(&badges[2]);
    let bw = width_of(badge).min(width);
    buf.set_stringn(area.x, area.y, badge, width, badge_style);
    let (x0, width) = (area.x + bw as u16, width - bw);
    // Give up detail in this order: the directory part of the path, the long flag text, EOL
    // and encoding, then "Col"; the file name itself is cut only when nothing else is left.
    let pick = rights
        .iter()
        .flat_map(|r| [(r, &long), (r, &short)])
        .find(|(r, f)| width_of(r) + width_of(f) + need <= width)
        .unwrap_or((&plain[2], &short));
    let (right, flags) = pick;
    let room = width.saturating_sub(width_of(right) + width_of(flags));
    let left = format!("{}{flags}", shorten_left(&path, room));
    let left_w = width_of(&left).min(width);
    buf.set_stringn(x0, area.y, &left, width, theme.status);
    let rx = x0 + left_w as u16;
    buf.set_stringn(rx, area.y, right, width - left_w, theme.status);
}

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

/// The workspace line ` root · branch`. The branch is never cut: a line too wide first drops
/// the branch label to its short form, then the root is shortened from the left (its last
/// folder stays); only when even that leaves no room does the root stay whole.
fn workspace_line(root: &str, git: Option<(&str, &str)>, width: usize) -> String {
    let Some((full, short)) = git else {
        return format!(" {root}");
    };
    let line = |r: &str, b: &str| format!(" {r} · {b}");
    for b in [full, short] {
        let l = line(root, b);
        if width_of(&l) <= width {
            return l;
        }
    }
    for b in [full, short] {
        let room = width.saturating_sub(width_of(&line("", b)));
        // The cut mark plus at least one more cell must stay for the root.
        if room >= 2 {
            return line(&shorten_left(root, room), b);
        }
    }
    line(root, short)
}

/// Keeps the end of `s` (the file name) within `room` cells, marking the cut with `…`.
pub(crate) fn shorten_left(s: &str, room: usize) -> String {
    if Span::raw(s).width() <= room {
        return s.to_string();
    }
    if room == 0 {
        return String::new();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut w = 1;
    for c in s.chars().rev() {
        let cw = Span::raw(c.to_string()).width();
        if w + cw > room {
            break;
        }
        w += cw;
        kept.push(c);
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

#[cfg(test)]
mod tests {
    use super::{width_of, workspace_line};

    const BRANCH: (&str, &str) = ("feature/x", "feature/x");

    #[test]
    fn long_root_is_shortened_from_the_left_and_the_branch_stays_whole() {
        let root = "/home/user/project-a/some/very/long/nested/directory/path/to/workspace-root";
        let line = workspace_line(root, Some(BRANCH), 60);
        assert!(line.ends_with("workspace-root · feature/x"), "{line}");
        assert!(line.starts_with(" …"), "{line}");
        assert_eq!(width_of(&line), 60, "{line}");
    }

    #[test]
    fn eighty_and_one_twenty_columns_keep_the_branch() {
        let root = format!("/home/user/{}workspace-root", "deep-folder/".repeat(12));
        for w in [80, 120] {
            let line = workspace_line(&root, Some(BRANCH), w);
            assert!(line.ends_with(" · feature/x"), "{w}: {line}");
            assert!(line.contains("workspace-root"), "{w}: {line}");
            assert_eq!(width_of(&line), w, "{w}: {line}");
        }
    }

    #[test]
    fn a_root_that_fits_is_unchanged() {
        let want = " /home/user/project-a · feature/x";
        assert_eq!(
            workspace_line("/home/user/project-a", Some(BRANCH), 80),
            want
        );
        assert_eq!(
            workspace_line("/home/user/project-a", Some(BRANCH), 33),
            want
        );
        let no_git = workspace_line("/home/user/project-a", None, 10);
        assert_eq!(no_git, " /home/user/project-a");
    }

    #[test]
    fn a_path_one_cell_too_wide_gets_one_ellipsis() {
        let line = workspace_line("/home/user/project-a", Some(BRANCH), 32);
        assert_eq!(line, " …ome/user/project-a · feature/x");
    }

    #[test]
    fn wide_characters_count_by_display_width() {
        let root = "/home/user/项目项目项目项目项目/工作区";
        let line = workspace_line(root, Some(BRANCH), 30);
        assert!(line.ends_with("工作区 · feature/x"), "{line}");
        assert!(width_of(&line) <= 30, "{line}");
    }

    #[test]
    fn parent_repo_label_gives_way_to_the_short_form_before_the_root() {
        let git = Some(("main · parent repo: /x/repo", "main"));
        let line = workspace_line("/home/user/project-a", git, 30);
        assert_eq!(line, " /home/user/project-a · main");
    }

    #[test]
    fn no_room_for_the_root_keeps_the_old_layout() {
        let line = workspace_line("/home/user/project-a", Some(BRANCH), 12);
        assert_eq!(line, " /home/user/project-a · feature/x");
    }
}
