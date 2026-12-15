//! Links on a terminal screen (D-WS2-4): the OSC 8 hyperlinks a program set, `http://` and
//! `https://` URLs in the text, and file references (`path`, `path:line`, `path:line:col`).
//! Pure text work: whether a link may open, and how, is the UI's decision.

use std::ops::Range;

use crate::types::Grid;

/// What a link points at, as found on the screen (nothing here is checked against a scheme
/// list or the disk).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// An OSC 8 hyperlink's URI as the program sent it, of any scheme.
    Hyperlink(String),
    /// An `http://` or `https://` URL in the text, trailing punctuation left out.
    Url(String),
    /// A file reference in the text: a path, with the line and column when it had them.
    Path {
        path: String,
        line: Option<u32>,
        col: Option<u32>,
    },
}

/// Cells `start..end` of `row`, part of one link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpan {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

/// The link under a cell and the cells it covers (one span per screen row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkHit {
    pub target: LinkTarget,
    pub spans: Vec<LinkSpan>,
}

/// Most rows one logical line is joined from; a longer wrapped line is cut there.
const MAX_JOINED_ROWS: usize = 64;

/// Longest link vr-ide handles, in bytes: an OSC 8 URI over it is not kept in the snapshot,
/// and the UI hands no longer URL to an opener. The emulator puts no limit on OSC 8, and the
/// snapshot is taken on every frame.
pub const MAX_LINK_LEN: usize = 8192;

/// The link at cell (`row`, `col`) of `grid`: an OSC 8 hyperlink first, else a URL or a file
/// reference in the text of the line the cell is on, rows the line wrapped over included.
pub fn link_at(grid: &Grid, row: usize, col: usize) -> Option<LinkHit> {
    grid.cell(row, col)?;
    if let Some(run) = grid
        .hyperlinks
        .iter()
        .find(|h| h.row == row && (h.start..h.end).contains(&col))
    {
        let spans = grid
            .hyperlinks
            .iter()
            .filter(|h| h.uri == run.uri)
            .map(|h| LinkSpan {
                row: h.row,
                start: h.start,
                end: h.end,
            })
            .collect();
        return Some(LinkHit {
            target: LinkTarget::Hyperlink(run.uri.clone()),
            spans,
        });
    }
    let wraps = |r: usize| grid.wrapped.get(r).copied().unwrap_or(false);
    let mut first = row;
    while first > 0 && wraps(first - 1) && row - first < MAX_JOINED_ROWS {
        first -= 1;
    }
    let mut last = row;
    while last + 1 < grid.rows && wraps(last) && last - first < MAX_JOINED_ROWS {
        last += 1;
    }
    // The line's characters and the cell each one is drawn in.
    let mut chars = Vec::new();
    let mut at = Vec::new();
    for r in first..=last {
        for c in 0..grid.cols {
            let Some(cell) = grid.cell(r, c) else {
                continue;
            };
            if cell.flags.wide_spacer {
                continue;
            }
            for ch in cell.ch.chars() {
                chars.push(ch);
                at.push((r, c));
            }
        }
    }
    // The right half of a wide character belongs to the character.
    let clicked = at
        .iter()
        .position(|&p| p == (row, col))
        .or_else(|| at.iter().position(|&p| col > 0 && p == (row, col - 1)))?;
    let (range, target) = scan(&chars)
        .into_iter()
        .find(|(r, _)| r.contains(&clicked))?;
    // The line goes on in a row that was not joined (below the screen while scrolled back, or
    // past the cap): a link that may run on into it would open cut short, so it opens nothing.
    // The same for a link at the very start of a line that began above the rows joined.
    let runs_on = wraps(last) && !chars[range.end..].iter().any(|c| c.is_whitespace());
    let ran_in = first > 0 && wraps(first - 1) && range.start == 0;
    if runs_on || ran_in {
        return None;
    }
    Some(LinkHit {
        target,
        spans: cell_spans(grid, &at[range]),
    })
}

/// The cells of `at` (in line order) as one span per screen row; a wide character covers its
/// spacer too.
fn cell_spans(grid: &Grid, at: &[(usize, usize)]) -> Vec<LinkSpan> {
    let mut spans: Vec<LinkSpan> = Vec::new();
    for &(r, c) in at {
        let end = c + if grid.cell(r, c).is_some_and(|x| x.flags.wide) {
            2
        } else {
            1
        };
        match spans.last_mut() {
            Some(s) if s.row == r => s.end = s.end.max(end),
            _ => spans.push(LinkSpan {
                row: r,
                start: c,
                end,
            }),
        }
    }
    spans
}

/// The cells of every `http://` / `https://` URL in the text of `grid`, a line that wrapped
/// over several rows read as one: what a terminal view underlines without a hover. One linear
/// pass over the screen (no pattern engine), so a view takes it once per new snapshot.
pub fn url_spans(grid: &Grid) -> Vec<LinkSpan> {
    let wraps = |r: usize| grid.wrapped.get(r).copied().unwrap_or(false);
    let mut out = Vec::new();
    let mut chars = Vec::new();
    let mut at = Vec::new();
    for r in 0..grid.rows {
        for c in 0..grid.cols {
            let Some(cell) = grid.cell(r, c) else {
                continue;
            };
            if cell.flags.wide_spacer {
                continue;
            }
            for ch in cell.ch.chars() {
                chars.push(ch);
                at.push((r, c));
            }
        }
        if wraps(r) && r + 1 < grid.rows {
            continue;
        }
        for (range, _) in urls(&chars) {
            out.extend(cell_spans(grid, &at[range]));
        }
        chars.clear();
        at.clear();
    }
    out
}

/// The URLs and file references in `text`, with their ranges in characters (not bytes).
pub fn find_links(text: &str) -> Vec<(Range<usize>, LinkTarget)> {
    let chars: Vec<char> = text.chars().collect();
    scan(&chars)
}

/// One pass over the text: the URLs come in order and do not overlap, so one cursor walks
/// them along with the text (the scan stays linear on hostile output).
fn scan(chars: &[char]) -> Vec<(Range<usize>, LinkTarget)> {
    let urls = urls(chars);
    let mut found = Vec::new();
    let mut next = 0;
    let mut i = 0;
    while i < chars.len() {
        while next < urls.len() && urls[next].0.end <= i {
            next += 1;
        }
        let url_start = urls.get(next).map_or(chars.len(), |(r, _)| r.start);
        if url_start <= i {
            i = urls[next].0.end;
            continue;
        }
        if !is_path_char(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < url_start && is_path_char(chars[i]) {
            i += 1;
        }
        if let Some((len, target)) = path_ref(&chars[start..i]) {
            found.push((start..start + len, target));
        }
    }
    found.extend(urls);
    found.sort_by_key(|(r, _)| r.start);
    found
}

/// `http://` / `https://` URLs (scheme in any case) that do not start inside a word.
fn urls(chars: &[char]) -> Vec<(Range<usize>, LinkTarget)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let scheme = ["https://", "http://"]
            .into_iter()
            .find(|s| starts_with_ignore_case(&chars[i..], s));
        let boundary = i == 0 || !chars[i - 1].is_alphanumeric();
        let (Some(scheme), true) = (scheme, boundary) else {
            i += 1;
            continue;
        };
        let mut end = i + scheme.len();
        while end < chars.len() && is_url_char(chars[end]) {
            end += 1;
        }
        end = trim_end(chars, i, end);
        if end > i + scheme.len() {
            out.push((i..end, LinkTarget::Url(chars[i..end].iter().collect())));
            i = end;
        } else {
            i += scheme.len();
        }
    }
    out
}

fn starts_with_ignore_case(chars: &[char], prefix: &str) -> bool {
    chars.len() >= prefix.len()
        && prefix
            .chars()
            .zip(chars)
            .all(|(p, c)| c.eq_ignore_ascii_case(&p))
}

/// Printable ASCII that a URL in running text may hold; spaces, quotes-as-delimiters, box
/// drawing and other non-ASCII characters end it.
fn is_url_char(c: char) -> bool {
    c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
}

/// `end` moved back over punctuation that ends the sentence rather than the URL: `.,;:!?'"`,
/// and a `)` or `]` without its opening one inside the URL. The brackets are counted once and
/// the counts follow the cut, so a URL followed by thousands of `)` costs one pass.
fn trim_end(chars: &[char], start: usize, mut end: usize) -> usize {
    let count = |c: char| chars[start..end].iter().filter(|&&x| x == c).count();
    let (open_paren, open_bracket) = (count('('), count('['));
    let (mut close_paren, mut close_bracket) = (count(')'), count(']'));
    while end > start {
        let cut = match chars[end - 1] {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' => close_paren > open_paren,
            ']' => close_bracket > open_bracket,
            _ => false,
        };
        if !cut {
            break;
        }
        match chars[end - 1] {
            ')' => close_paren -= 1,
            ']' => close_bracket -= 1,
            _ => {}
        }
        end -= 1;
    }
    end
}

fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '~' | '+' | '@' | ':')
}

/// A file reference at the start of `token` (a run of path characters): `path`, `path:line` or
/// `path:line:col`, followed by anything (`src/x.rs:42:fn` from grep). Returns how many
/// characters it covers and what it is. The path needs a `/` or an extension and a letter, so
/// words and numbers are not taken for files.
fn path_ref(token: &[char]) -> Option<(usize, LinkTarget)> {
    let mut end = token.len();
    while end > 0 && matches!(token[end - 1], '.' | ':' | ',' | '!' | '?') {
        end -= 1;
    }
    let token = &token[..end];
    let mut parts = token.split(|&c| c == ':');
    let path = parts.next()?;
    let number = |p: Option<&[char]>| {
        p.filter(|p| !p.is_empty() && p.iter().all(char::is_ascii_digit))
            .and_then(|p| p.iter().collect::<String>().parse::<u32>().ok())
    };
    let (line_part, col_part) = (parts.next(), parts.next());
    let line = number(line_part);
    let col = line.and(number(col_part));
    let path_text: String = path.iter().collect();
    let name = path_text.rsplit('/').next().unwrap_or("");
    let has_ext = name
        .char_indices()
        .any(|(i, c)| c == '.' && i > 0 && i + 1 < name.len());
    if !(path_text.contains('/') || has_ext)
        || !path_text.chars().any(char::is_alphabetic)
        || path_text.contains("//")
    {
        return None;
    }
    let part_len = |n: Option<u32>, p: Option<&[char]>| match (n, p) {
        (Some(_), Some(p)) => 1 + p.len(),
        _ => 0,
    };
    let len = path.len() + part_len(line, line_part) + part_len(col, col_part);
    Some((
        len,
        LinkTarget::Path {
            path: path_text,
            line,
            col,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Cell, CellFlags, HyperlinkRun};

    fn url(s: &str) -> LinkTarget {
        LinkTarget::Url(s.into())
    }

    fn path(p: &str, line: Option<u32>, col: Option<u32>) -> LinkTarget {
        LinkTarget::Path {
            path: p.into(),
            line,
            col,
        }
    }

    fn targets(text: &str) -> Vec<LinkTarget> {
        find_links(text).into_iter().map(|(_, t)| t).collect()
    }

    /// A grid of `cols` columns with `lines` written from column 0, rows in `wrapped` marked
    /// as going on in the next row.
    fn grid(cols: usize, lines: &[&str], wrapped: &[usize]) -> Grid {
        let rows = lines.len();
        let mut cells = vec![
            Cell {
                ch: " ".into(),
                ..Cell::default()
            };
            cols * rows
        ];
        for (r, line) in lines.iter().enumerate() {
            let mut c = 0;
            for ch in line.chars() {
                let wide = ch == '世';
                cells[r * cols + c] = Cell {
                    ch: ch.to_string(),
                    flags: CellFlags {
                        wide,
                        ..CellFlags::default()
                    },
                    ..Cell::default()
                };
                if wide {
                    cells[r * cols + c + 1] = Cell {
                        ch: String::new(),
                        flags: CellFlags {
                            wide_spacer: true,
                            ..CellFlags::default()
                        },
                        ..Cell::default()
                    };
                    c += 1;
                }
                c += 1;
            }
        }
        Grid {
            cols,
            rows,
            cells,
            wrapped: (0..rows).map(|r| wrapped.contains(&r)).collect(),
            ..Grid::default()
        }
    }

    #[test]
    fn urls_leave_out_trailing_punctuation() {
        for (text, want) in [
            (
                "see https://example.com/a?b=1.",
                "https://example.com/a?b=1",
            ),
            ("(https://example.com/x)", "https://example.com/x"),
            ("[https://example.com/x]", "https://example.com/x"),
            ("'https://example.com/x'", "https://example.com/x"),
            ("\"https://example.com/x\";", "https://example.com/x"),
            ("go: https://example.com/x:", "https://example.com/x"),
            ("https://example.com/x,y, then", "https://example.com/x,y"),
            (
                "https://en.wikipedia.org/wiki/Rust_(language))",
                "https://en.wikipedia.org/wiki/Rust_(language)",
            ),
            ("HTTP://Example.com/", "HTTP://Example.com/"),
            ("│ https://example.com/x │", "https://example.com/x"),
            ("<https://example.com/x>", "https://example.com/x"),
        ] {
            assert_eq!(targets(text), vec![url(want)], "{text}");
        }
    }

    #[test]
    fn no_url_without_a_host_part_or_inside_a_word() {
        assert!(targets("https:// alone").is_empty());
        assert!(targets("xhttps://example.com").is_empty());
        assert!(targets("ftp://example.com/x").is_empty());
    }

    #[test]
    fn file_references_with_line_and_column() {
        assert_eq!(
            targets(" --> src/main.rs:4:5"),
            vec![path("src/main.rs", Some(4), Some(5))]
        );
        assert_eq!(
            targets("src/x.rs:42:fn main"),
            vec![path("src/x.rs", Some(42), None)]
        );
        assert_eq!(
            targets("see Cargo.toml."),
            vec![path("Cargo.toml", None, None)]
        );
        assert_eq!(
            targets("File \"app/run.py\", line 3"),
            vec![path("app/run.py", None, None)]
        );
        assert_eq!(targets("./run.sh:7"), vec![path("./run.sh", Some(7), None)]);
        assert_eq!(
            targets("/tmp/a b.rs"),
            vec![path("/tmp/a", None, None), path("b.rs", None, None)]
        );
    }

    #[test]
    fn words_and_numbers_are_not_paths() {
        assert!(targets("hello world 3.14 1.2.3 v2 .hidden. note: 42").is_empty());
        assert_eq!(
            targets("src/x.rs:042"),
            vec![path("src/x.rs", Some(42), None)]
        );
        assert_eq!(find_links("src/x.rs:042 y")[0].0, 0..12);
        assert_eq!(targets("and/or"), vec![path("and/or", None, None)]);
    }

    #[test]
    fn ranges_count_characters() {
        let found = find_links("é → https://e.com/x");
        assert_eq!(found[0].0, 4..19);
    }

    #[test]
    fn a_url_wrapped_over_rows_opens_whole() {
        let g = grid(10, &["see https:", "//example.", "com/x. ok"], &[0, 1]);
        for (row, col) in [(0, 6), (1, 3), (2, 2)] {
            let hit = link_at(&g, row, col).expect("link");
            assert_eq!(hit.target, url("https://example.com/x"));
            assert_eq!(
                hit.spans,
                vec![
                    LinkSpan {
                        row: 0,
                        start: 4,
                        end: 10
                    },
                    LinkSpan {
                        row: 1,
                        start: 0,
                        end: 10
                    },
                    LinkSpan {
                        row: 2,
                        start: 0,
                        end: 5
                    },
                ]
            );
        }
        assert_eq!(link_at(&g, 2, 7), None);
    }

    #[test]
    fn rows_not_wrapped_are_separate_lines() {
        let g = grid(10, &["see https:", "//example.", "com/x"], &[]);
        assert_eq!(link_at(&g, 1, 3), None);
        assert_eq!(link_at(&g, 0, 2), None);
    }

    #[test]
    fn wide_characters_keep_cells_and_characters_apart() {
        let g = grid(20, &["世 src/a.rs:3 世"], &[]);
        let hit = link_at(&g, 0, 4).expect("link");
        assert_eq!(hit.target, path("src/a.rs", Some(3), None));
        assert_eq!(
            hit.spans,
            vec![LinkSpan {
                row: 0,
                start: 3,
                end: 13
            }]
        );
        assert_eq!(link_at(&g, 0, 1), None);
    }

    #[test]
    fn an_osc8_hyperlink_wins_over_the_text() {
        let mut g = grid(30, &["click here https://x.io"], &[]);
        g.hyperlinks = vec![HyperlinkRun {
            row: 0,
            start: 6,
            end: 10,
            uri: "file:///etc/hosts".into(),
        }];
        let hit = link_at(&g, 0, 7).expect("link");
        assert_eq!(
            hit.target,
            LinkTarget::Hyperlink("file:///etc/hosts".into())
        );
        assert_eq!(
            hit.spans,
            vec![LinkSpan {
                row: 0,
                start: 6,
                end: 10
            }]
        );
        assert_eq!(link_at(&g, 0, 2), None);
        assert_eq!(link_at(&g, 0, 40), None);
        assert_eq!(
            link_at(&g, 0, 13).map(|h| h.target),
            Some(url("https://x.io"))
        );
    }

    /// AC-L2: scrolled back, the bottom row wraps into a row that is not on the screen; the
    /// URL there would open cut short, so it opens nothing.
    #[test]
    fn a_link_running_on_below_the_screen_opens_nothing() {
        let g = grid(10, &["ok x", "see https:", "//example."], &[1, 2]);
        assert_eq!(link_at(&g, 2, 3), None);
        assert_eq!(link_at(&g, 1, 6), None);
        // A space after the link on the rows joined: it ended there and opens.
        let g = grid(12, &["https://a.io", " and more te"], &[0, 1]);
        assert_eq!(
            link_at(&g, 0, 3).map(|h| h.target),
            Some(url("https://a.io"))
        );
        // Trailing punctuation does not make the end certain: the next row may go on.
        let g = grid(10, &["https://a.", "io/x.yy/z."], &[0, 1]);
        assert_eq!(link_at(&g, 0, 3), None);
    }

    /// AC-L2: a line longer than the rows joined is cut at the cap; a link touching either cut
    /// edge opens nothing instead of a part of itself.
    #[test]
    fn a_link_cut_by_the_joined_rows_cap_opens_nothing() {
        let rows = 70;
        let text = format!("see https://{}", "a".repeat(4 * rows - 12));
        let lines: Vec<String> = text
            .chars()
            .collect::<Vec<_>>()
            .chunks(4)
            .map(|c| c.iter().collect())
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let wrapped: Vec<usize> = (0..rows - 1).collect();
        let g = grid(4, &lines, &wrapped);
        assert_eq!(link_at(&g, 1, 0), None, "runs on past row 64");

        let mut lines = vec!["zzzz".to_string(); 66];
        lines.extend(["/x.r", "s ok", "    ", "    "].map(String::from));
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let g = grid(4, &lines, &(0..=66).collect::<Vec<_>>());
        assert_eq!(link_at(&g, 67, 0), None, "began above the rows joined");
    }

    /// Hostile text: a URL followed by tens of thousands of `)`, and thousands of URLs with
    /// paths between them, scan in one pass (quadratic work would take minutes here).
    #[test]
    fn hostile_text_scans_in_linear_time() {
        let parens = format!("https://a{}", ")".repeat(60_000));
        let many = "x.rs https://a.io/b ".repeat(10_000);
        let started = std::time::Instant::now();
        assert_eq!(targets(&parens), vec![url("https://a")]);
        let found = find_links(&many);
        assert_eq!(found.len(), 20_000);
        assert_eq!(found[1].1, url("https://a.io/b"));
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(3), "{took:?}");
    }

    fn span(row: usize, start: usize, end: usize) -> LinkSpan {
        LinkSpan { row, start, end }
    }

    /// AC-TM2: every http(s) URL on the screen, one span per row it covers; a URL wrapped over
    /// two rows is one URL; file references and bare words are not underlined; a wide
    /// character before a URL shifts its cells.
    #[test]
    fn url_spans_cover_every_url_on_the_screen_and_nothing_else() {
        let g = grid(
            12,
            &[
                "see http://a",
                ".io/b, then ",
                "src/x.rs:3  ",
                "世 https://c",
                "x https://d.",
            ],
            &[0],
        );
        assert_eq!(
            url_spans(&g),
            vec![
                span(0, 4, 12),
                span(1, 0, 5),
                span(3, 3, 12),
                span(4, 2, 11)
            ]
        );
        assert_eq!(url_spans(&grid(8, &["no links"], &[])), vec![]);
        assert_eq!(url_spans(&Grid::default()), vec![]);
    }
}
