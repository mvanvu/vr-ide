//! Markdown side of the board: parse a task board table, normalize its Files cells and render
//! it back with a `rendered by vr-ide` header.
//!
//! Parsing is lenient on purpose: a row that cannot be understood stays on the board with a
//! problem (and the row number), it is never dropped, so a re-render keeps the user's text.
//! Rendering is strict: every cell is escaped, so board text can never add columns, rows or
//! terminal control sequences (SEC-O6).

use super::board::{Board, Column, ColumnSpec, Row, SCHEMA_VERSION};

/// Where "i18n" in a Files cell points; the repo keeps its UI strings there.
pub const I18N_GLOBS: &[&str] = &[
    "crates/vr-ide/src/i18n/en.toml",
    "crates/vr-ide/src/i18n/vi.toml",
    "crates/vr-ide/src/i18n/mod.rs",
];

/// Where "snapshots" and "keymap" in a Files cell point.
pub const SNAPSHOT_GLOBS: &[&str] = &["crates/vr-ide/src/ui/tests/snapshots/**"];
pub const KEYMAP_GLOBS: &[&str] = &[
    "crates/vr-config/defaults/keymap.toml",
    "crates/vr-config/src/keymap.rs",
    "docs/keymap.md",
];

const MAX_CELL_CHARS: usize = 8192;
const MAX_BRACE_RESULTS: usize = 256;
const MAX_GLOBS_PER_CELL: usize = 256;

/// Why a document is not a board at all (a bad row is not an error, see module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

/// The `rendered by vr-ide` header read from a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderMark {
    pub rev: u64,
    pub sha256: String,
}

// ---------------------------------------------------------------- parse

/// Parses the first table of a markdown document as a board. `revision` is taken from a
/// render header when there is one, else 0.
pub fn parse(text: &str) -> Result<Board, ParseError> {
    let lines: Vec<&str> = text.lines().collect();
    let (start, columns) = find_table(&lines)?;
    let mut preamble = Vec::new();
    let mut revision = 0;
    for line in &lines[..start] {
        match parse_mark_line(line) {
            Some(mark) => revision = mark.rev,
            None => preamble.push((*line).to_owned()),
        }
    }
    let src_base = src_base_from(&preamble);

    let mut rows = Vec::new();
    let mut end = start + 2;
    while end < lines.len() && lines[end].trim_start().starts_with('|') {
        rows.push(parse_row(
            lines[end],
            end + 1,
            &columns,
            src_base.as_deref(),
        ));
        end += 1;
    }
    let notes = lines[end..].iter().map(|l| (*l).to_owned()).collect();
    let mut board = Board {
        schema: SCHEMA_VERSION,
        revision,
        preamble,
        columns,
        rows,
        notes,
    };
    board.mark_duplicates();
    Ok(board)
}

fn find_table(lines: &[&str]) -> Result<(usize, Vec<ColumnSpec>), ParseError> {
    for i in 0..lines.len().saturating_sub(1) {
        if !lines[i].trim_start().starts_with('|') || !is_separator(lines[i + 1]) {
            continue;
        }
        let labels = split_cells(lines[i]);
        let mut columns: Vec<ColumnSpec> = Vec::new();
        for label in labels {
            let kind = Column::from_label(&label).ok_or_else(|| ParseError {
                line: i + 1,
                message: format!("unknown column {label:?}"),
            })?;
            if columns.iter().any(|c| c.kind == kind) {
                return Err(ParseError {
                    line: i + 1,
                    message: format!("duplicate column {label:?}"),
                });
            }
            columns.push(ColumnSpec { kind, label });
        }
        for needed in [Column::Id, Column::Task, Column::Status] {
            if !columns.iter().any(|c| c.kind == needed) {
                return Err(ParseError {
                    line: i + 1,
                    message: format!("missing column {needed:?}"),
                });
            }
        }
        return Ok((i, columns));
    }
    Err(ParseError {
        line: 1,
        message: "no task table found".to_owned(),
    })
}

fn is_separator(line: &str) -> bool {
    let cells = split_cells(line);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let c = c.trim_matches(':');
            !c.is_empty() && c.bytes().all(|b| b == b'-')
        })
        && line.trim_start().starts_with('|')
}

/// Splits one table line on unescaped pipes and decodes `\|`, `\\` and `<br>`.
fn split_cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    if chars.peek() == Some(&'|') {
        chars.next();
    }
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some('\\') | Some('|')) => {
                cur.push(chars.next().unwrap_or('\\'));
            }
            '|' => {
                cells.push(finish_cell(&cur));
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        cells.push(finish_cell(&cur));
    }
    cells
}

fn finish_cell(raw: &str) -> String {
    raw.replace("<br>", "\n").trim().to_owned()
}

fn parse_row(line: &str, line_no: usize, columns: &[ColumnSpec], src_base: Option<&str>) -> Row {
    let cells = split_cells(line);
    let mut row = Row {
        line: line_no,
        ..Row::default()
    };
    if cells.len() != columns.len() {
        row.id = cells.first().cloned().unwrap_or_default();
        row.problems.push(format!(
            "row has {} cells, the table has {} columns",
            cells.len(),
            columns.len()
        ));
        row.raw_line = Some(sanitize_line(line));
        return row;
    }
    for (spec, cell) in columns.iter().zip(cells) {
        match spec.kind {
            Column::Id => row.id = cell,
            Column::Task => row.task = cell,
            Column::Owner => row.owner = cell,
            Column::Depends => row.depends = cell,
            Column::Tags => row.tags = cell,
            Column::Rules => row.rules = cell,
            Column::Files => row.files_cell = cell,
            Column::Verify => row.verify = cell,
            Column::Size => row.size = cell,
            Column::Model => row.model = cell,
            Column::Status => row.status = cell,
            Column::Rounds => match parse_rounds(&cell) {
                Some(n) => row.rounds = n,
                None => {
                    row.problems
                        .push(format!("rounds {cell:?} is not a number"));
                    row.raw_line = Some(sanitize_line(line));
                }
            },
        }
    }
    row.problems.extend(Board::row_problems(&row));
    if columns.iter().any(|c| c.kind == Column::Files) {
        match normalize_files(&row.files_cell, src_base) {
            Ok(files) => row.files = files,
            Err(message) => row.problems.push(format!("Files: {message}")),
        }
    }
    row
}

fn parse_rounds(cell: &str) -> Option<u32> {
    if cell.is_empty() {
        return Some(0);
    }
    if cell.bytes().all(|b| b.is_ascii_digit()) {
        return cell.parse().ok();
    }
    None
}

/// The directory `src/` stands for, from a header line like: `src/` below = `crates/x/src/`.
fn src_base_from(preamble: &[String]) -> Option<String> {
    for line in preamble {
        let Some(at) = line.find("`src/`") else {
            continue;
        };
        let rest = &line[at + "`src/`".len()..];
        let Some(eq) = rest.find('=') else { continue };
        let mut parts = rest[eq + 1..].split('`');
        parts.next();
        if let Some(base) = parts.next()
            && base.ends_with('/')
            && base.len() > 1
            && validate_path(base.trim_end_matches('/')).is_ok()
        {
            return Some(base.to_owned());
        }
    }
    None
}

// ---------------------------------------------------------------- Files cell

#[derive(Debug, PartialEq, Eq)]
enum Item {
    Path(String),
    Tests,
    Fixed(&'static [&'static str]),
}

/// Normalizes a Files cell to repo-relative globs by fixed rules:
/// backticked or plain paths and globs; `{a,b}` brace expansion; `src/` expands to the base the
/// board header names; `tests` (also `+ tests`) adds the `tests/` glob of each crate the cell
/// names; `i18n` adds [`I18N_GLOBS`]; text in parentheses is ignored; `none`, `—` or an empty
/// cell mean no files. Anything else is an error and the row stays unschedulable.
pub fn normalize_files(cell: &str, src_base: Option<&str>) -> Result<Vec<String>, String> {
    if cell.chars().count() > MAX_CELL_CHARS {
        return Err("cell is too long".to_owned());
    }
    let mut items = Vec::new();
    for atom in atoms(cell)? {
        match atom {
            Atom::Code(code) => {
                if let Some(item) = classify(code.trim(), true)? {
                    items.push(item);
                }
            }
            Atom::Text(text) => {
                for piece in split_pieces(&text) {
                    if let Some(item) = classify(&piece, false)? {
                        items.push(item);
                    }
                }
            }
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut crates: Vec<String> = Vec::new();
    for item in &items {
        if let Item::Path(raw) = item {
            let raw = raw.strip_prefix("./").unwrap_or(raw);
            let full = match (raw.strip_prefix("src/"), src_base) {
                (Some(rest), Some(base)) => format!("{base}{rest}"),
                _ => raw.to_owned(),
            };
            let mut expanded = Vec::new();
            expand_braces(&full, &mut expanded)?;
            for path in expanded {
                validate_path(&path)?;
                if let Some(name) = crate_of(&path)
                    && !crates.contains(&name)
                {
                    crates.push(name);
                }
                push_unique(&mut out, path)?;
            }
        }
    }
    for item in &items {
        match item {
            Item::Path(_) => {}
            Item::Tests => {
                if crates.is_empty() {
                    return Err(
                        "\"tests\" needs a path under crates/<name>/ in the same cell".to_owned(),
                    );
                }
                for name in &crates {
                    push_unique(&mut out, format!("crates/{name}/tests/**"))?;
                }
            }
            Item::Fixed(globs) => {
                for g in *globs {
                    push_unique(&mut out, (*g).to_owned())?;
                }
            }
        }
    }
    Ok(out)
}

/// Adds a glob once; the whole cell may name at most [`MAX_GLOBS_PER_CELL`].
fn push_unique(out: &mut Vec<String>, glob: String) -> Result<(), String> {
    if !out.contains(&glob) {
        if out.len() >= MAX_GLOBS_PER_CELL {
            return Err(format!("more than {MAX_GLOBS_PER_CELL} globs in one cell"));
        }
        out.push(glob);
    }
    Ok(())
}

fn crate_of(path: &str) -> Option<String> {
    let rest = path.strip_prefix("crates/")?;
    let name = rest.split('/').next()?;
    (!name.is_empty() && rest.len() > name.len() && !name.contains(['*', '?', '[', '{']))
        .then(|| name.to_owned())
}

enum Atom {
    Code(String),
    Text(String),
}

/// Splits a cell into backticked code and plain text, dropping everything in parentheses.
fn atoms(cell: &str) -> Result<Vec<Atom>, String> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut depth = 0usize;
    let mut chars = cell.chars();
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                let mut code = String::new();
                let mut closed = false;
                for d in chars.by_ref() {
                    if d == '`' {
                        closed = true;
                        break;
                    }
                    code.push(d);
                }
                if !closed {
                    return Err("unterminated backtick".to_owned());
                }
                if depth == 0 {
                    if !text.is_empty() {
                        out.push(Atom::Text(std::mem::take(&mut text)));
                    }
                    out.push(Atom::Code(code));
                }
            }
            '(' => {
                if depth == 0 && !text.is_empty() {
                    out.push(Atom::Text(std::mem::take(&mut text)));
                }
                depth += 1;
            }
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| "unbalanced \")\"".to_owned())?;
            }
            _ if depth == 0 => text.push(c),
            _ => {}
        }
    }
    if depth != 0 {
        return Err("unbalanced \"(\"".to_owned());
    }
    if !text.is_empty() {
        out.push(Atom::Text(text));
    }
    Ok(out)
}

/// Splits plain text on commas and semicolons outside braces, and on a standalone `+`.
fn split_pieces(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut pieces = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for (i, &c) in chars.iter().enumerate() {
        let standalone_plus = c == '+'
            && chars
                .get(i.wrapping_sub(1))
                .is_none_or(|p| p.is_whitespace())
            && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if (matches!(c, ',' | ';') && depth <= 0) || standalone_plus {
            pieces.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    pieces.push(cur);
    pieces
        .into_iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

/// `Ok(None)` for a piece that means nothing (the "no files" markers).
fn classify(piece: &str, code: bool) -> Result<Option<Item>, String> {
    let lower = piece.to_lowercase();
    match lower.as_str() {
        "" | "none" | "—" | "–" | "-" | "n/a" => return Ok(None),
        "tests" | "test" | "unit tests" | "own tests" | "tests inside" | "tests (new)" => {
            return Ok(Some(Item::Tests));
        }
        "i18n" | "i18n en/vi" => return Ok(Some(Item::Fixed(I18N_GLOBS))),
        "snapshots" | "own snapshots" => return Ok(Some(Item::Fixed(SNAPSHOT_GLOBS))),
        "keymap" => return Ok(Some(Item::Fixed(KEYMAP_GLOBS))),
        "root" => return Ok(None),
        _ => {}
    }
    let no_space = !piece.chars().any(char::is_whitespace);
    if no_space && (code || piece.contains('/') || piece.contains('.')) {
        return Ok(Some(Item::Path(piece.to_owned())));
    }
    Err(format!("cannot read {piece:?} as a path or glob"))
}

fn expand_braces(s: &str, out: &mut Vec<String>) -> Result<(), String> {
    let Some(open) = s.find('{') else {
        if s.contains('}') {
            return Err(format!("unbalanced braces in {s:?}"));
        }
        if out.len() >= MAX_BRACE_RESULTS {
            return Err("brace expansion is too large".to_owned());
        }
        out.push(s.to_owned());
        return Ok(());
    };
    let mut depth = 0usize;
    let mut close = None;
    let mut alts = Vec::new();
    let mut alt_start = open + 1;
    for (i, c) in s[open..].char_indices() {
        let i = open + i;
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    alts.push(&s[alt_start..i]);
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => {
                alts.push(&s[alt_start..i]);
                alt_start = i + 1;
            }
            _ => {}
        }
    }
    let close = close.ok_or_else(|| format!("unbalanced braces in {s:?}"))?;
    for alt in alts {
        expand_braces(&format!("{}{}{}", &s[..open], alt, &s[close + 1..]), out)?;
    }
    Ok(())
}

/// A normalized path or glob: relative, no `..`, no empty segment, a plain character set.
pub fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.starts_with('/') {
        return Err(format!("{path:?} is not a repo-relative path"));
    }
    if !path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-/*?[]@+~%=#!^".contains(&b))
    {
        return Err(format!("{path:?} has characters a path should not have"));
    }
    if path
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("{path:?} has an empty, . or .. segment"));
    }
    Ok(())
}

// ---------------------------------------------------------------- render

/// Renders the board as markdown: preamble, the `rendered by vr-ide` header, the table, the notes.
pub fn render(board: &Board) -> String {
    let table = render_table(board);
    let mut out = String::new();
    for line in &board.preamble {
        out.push_str(&text_line(line));
        out.push('\n');
    }
    out.push_str(&format!(
        "<!-- rendered by vr-ide rev={} sha256={} -->\n",
        board.revision,
        sha256_hex(table.as_bytes())
    ));
    out.push_str(&table);
    for line in &board.notes {
        out.push_str(&text_line(line));
        out.push('\n');
    }
    out
}

/// A free-text line (preamble or note) that cannot act as part of the board: a line that
/// looks like a render header or a table row gets a leading backslash, so a board built from
/// JSON cannot forge the header hash or add a row (SEC-O6).
fn text_line(line: &str) -> String {
    let clean = sanitize_line(line);
    let trimmed = clean.trim_start();
    if parse_mark_line(&clean).is_some()
        || trimmed.starts_with("<!-- rendered by vr-ide")
        || trimmed.starts_with('|')
    {
        format!("\\{clean}")
    } else {
        clean
    }
}

/// The table text the header hash covers: header, separator and rows, one `\n` after each line.
pub fn render_table(board: &Board) -> String {
    let mut out = String::new();
    let header: Vec<String> = board
        .columns
        .iter()
        .map(|c| escape_cell(&c.label))
        .collect();
    push_row(&mut out, &header);
    push_row(
        &mut out,
        &board
            .columns
            .iter()
            .map(|_| "---".to_owned())
            .collect::<Vec<_>>(),
    );
    for row in &board.rows {
        if let Some(raw) = &row.raw_line {
            // trimmed like `table_sha256` trims, so both hash the same bytes
            let line = sanitize_line(raw);
            let line = line.trim_end();
            if line.trim_start().starts_with('|') {
                out.push_str(line);
                out.push('\n');
            } else {
                push_row(&mut out, &[escape_cell(line)]);
            }
            continue;
        }
        let cells: Vec<String> = board
            .columns
            .iter()
            .map(|c| escape_cell(&cell_text(row, c.kind)))
            .collect();
        push_row(&mut out, &cells);
    }
    out
}

fn push_row(out: &mut String, cells: &[String]) {
    out.push('|');
    for cell in cells {
        out.push(' ');
        out.push_str(cell);
        out.push_str(" |");
    }
    out.push('\n');
}

fn cell_text(row: &Row, kind: Column) -> String {
    match kind {
        Column::Id => row.id.clone(),
        Column::Task => row.task.clone(),
        Column::Owner => row.owner.clone(),
        Column::Depends => row.depends.clone(),
        Column::Tags => row.tags.clone(),
        Column::Rules => row.rules.clone(),
        Column::Files if row.files_cell.is_empty() && !row.files.is_empty() => row
            .files
            .iter()
            .map(|f| format!("`{f}`"))
            .collect::<Vec<_>>()
            .join(", "),
        Column::Files => row.files_cell.clone(),
        Column::Verify => row.verify.clone(),
        Column::Size => row.size.clone(),
        Column::Model => row.model.clone(),
        Column::Status => row.status.clone(),
        Column::Rounds => row.rounds.to_string(),
    }
}

/// Characters that must never reach a markdown file or a terminal: controls (ESC included),
/// bidi overrides, zero-width and line-separator characters.
fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// Free text lines (preamble, notes, unreadable rows) keep their text minus the unsafe characters.
fn sanitize_line(line: &str) -> String {
    line.chars().filter(|&c| !is_unsafe_char(c)).collect()
}

/// One table cell: pipes escaped, newlines become `<br>`, unsafe characters removed, and a
/// backslash that could pair with the next character is doubled so `split_cells` reads it back.
pub fn escape_cell(text: &str) -> String {
    let text = text.replace("<br>", "&lt;br&gt;");
    let chars: Vec<char> = text
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if is_unsafe_char(c) => None,
            c => Some(c),
        })
        .collect();
    let chars: Vec<char> = {
        let s: String = chars.iter().collect();
        s.trim().chars().collect()
    };
    let mut out = String::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\n' => out.push_str("<br>"),
            '|' => out.push_str("\\|"),
            '\\' if matches!(chars.get(i + 1), None | Some('\\') | Some('|')) => {
                out.push_str("\\\\")
            }
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------- render mark and hash

fn parse_mark_line(line: &str) -> Option<RenderMark> {
    let inner = line
        .trim()
        .strip_prefix("<!-- rendered by vr-ide rev=")?
        .strip_suffix(" -->")?;
    let (rev, sha) = inner.split_once(" sha256=")?;
    let valid = sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !valid || rev.is_empty() || !rev.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(RenderMark {
        rev: rev.parse().ok()?,
        sha256: sha.to_owned(),
    })
}

/// The render header of a document, if it has a valid one.
pub fn read_mark(text: &str) -> Option<RenderMark> {
    text.lines()
        .take_while(|l| !l.trim_start().starts_with('|'))
        .find_map(parse_mark_line)
}

/// SHA-256 of the document's table text exactly as written, for comparing with the header
/// hash: a difference means the markdown was edited after the last render (AC-O2).
pub fn table_sha256(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let start = (0..lines.len().saturating_sub(1))
        .find(|&i| lines[i].trim_start().starts_with('|') && is_separator(lines[i + 1]))?;
    let mut table = String::new();
    for line in lines[start..]
        .iter()
        .take_while(|l| l.trim_start().starts_with('|'))
    {
        table.push_str(line.trim_end());
        table.push('\n');
    }
    Some(sha256_hex(table.as_bytes()))
}

/// Lower-case hex SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: [(&str, &str); 4] = [
        ("02_tasks.md", include_str!("testdata/02_tasks.md")),
        ("02_tasks-p2.md", include_str!("testdata/02_tasks-p2.md")),
        (
            "02_tasks-remote.md",
            include_str!("testdata/02_tasks-remote.md"),
        ),
        (
            "02_tasks-team.md",
            include_str!("testdata/02_tasks-team.md"),
        ),
    ];

    fn norm(cell: &str) -> Result<Vec<String>, String> {
        normalize_files(cell, Some("crates/vr-ide/src/"))
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let long = "a".repeat(1000);
        assert_eq!(
            sha256_hex(long.as_bytes()),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn files_backticked_braces_and_src_shorthand() {
        assert_eq!(
            norm("`src/orch/{heavy,watchdog}.rs` (tests inside)").unwrap(),
            [
                "crates/vr-ide/src/orch/heavy.rs",
                "crates/vr-ide/src/orch/watchdog.rs"
            ]
        );
        assert_eq!(
            norm("`a/{b,c/{d,e}}.rs`, README.md").unwrap(),
            ["a/b.rs", "a/c/d.rs", "a/c/e.rs", "README.md"]
        );
        assert_eq!(
            norm("`src/x.rs`, `src/x.rs`").unwrap(),
            ["crates/vr-ide/src/x.rs"]
        );
    }

    #[test]
    fn files_plain_old_board_forms() {
        assert_eq!(
            norm("crates/vr-ide/src/{ai/mod.rs,ui/ai_view.rs} + tests").unwrap(),
            [
                "crates/vr-ide/src/ai/mod.rs",
                "crates/vr-ide/src/ui/ai_view.rs",
                "crates/vr-ide/tests/**"
            ]
        );
        assert_eq!(
            norm("README.md, docs/*.md").unwrap(),
            ["README.md", "docs/*.md"]
        );
    }

    #[test]
    fn files_tests_i18n_and_parentheses() {
        assert_eq!(
            norm("`crates/vr-git/src/cmd.rs`, tests").unwrap(),
            ["crates/vr-git/src/cmd.rs", "crates/vr-git/tests/**"]
        );
        assert_eq!(
            norm("`src/a.rs`, i18n en/vi").unwrap(),
            [
                "crates/vr-ide/src/a.rs",
                I18N_GLOBS[0],
                I18N_GLOBS[1],
                I18N_GLOBS[2]
            ]
        );
        assert_eq!(norm("snapshots").unwrap(), SNAPSHOT_GLOBS);
        assert_eq!(norm("`src/a.rs`, own snapshots").unwrap().len(), 2);
        assert_eq!(norm("keymap").unwrap(), KEYMAP_GLOBS);
        assert_eq!(
            norm("root `Cargo.toml`, `Cargo.lock`").unwrap(),
            ["Cargo.toml", "Cargo.lock"]
        );
        assert_eq!(norm("Cargo.lock").unwrap(), ["Cargo.lock"]);
        assert_eq!(
            norm("`src/a.rs` (mod line) (1 line)").unwrap(),
            ["crates/vr-ide/src/a.rs"]
        );
        assert_eq!(
            norm("`a.rs` (rustix features `net`, `fs`)").unwrap(),
            ["a.rs"]
        );
    }

    #[test]
    fn files_none_markers_are_empty() {
        for cell in ["", "none", "—", "-", "none (QC artifacts)"] {
            assert_eq!(norm(cell).unwrap(), Vec::<String>::new(), "{cell:?}");
        }
    }

    #[test]
    fn files_unparseable_cells_are_refused() {
        for cell in [
            "AI panel / terminal render path (found by repro)",
            "tests",
            "`src/a.rs` (unclosed",
            "`src/a.rs`)",
            "`unterminated",
            "`../etc/passwd`",
            "`/etc/passwd`",
            "`a/{b,c.rs`",
            "`a b.rs`",
            "stubs `x.rs`",
        ] {
            assert!(norm(cell).is_err(), "{cell:?} should be refused");
        }
        // a brace bomb stops at the cap instead of growing without bound
        let bomb = format!("`{}`", "{a,b}".repeat(12));
        assert!(norm(&bomb).is_err());
    }

    #[test]
    fn src_base_comes_from_the_header_line() {
        let board = parse(concat!(
            "# T\n`src/` below = `crates/vr-ide/src/`. More.\n\n",
            "| ID | Task | Files | Status |\n|---|---|---|---|\n| X1 | t | `src/a.rs` | queued |\n"
        ))
        .unwrap();
        assert_eq!(board.rows[0].files, ["crates/vr-ide/src/a.rs"]);
        let plain = parse(
            "| ID | Task | Files | Status |\n|---|---|---|---|\n| X1 | t | `src/a.rs` | queued |\n",
        )
        .unwrap();
        assert_eq!(plain.rows[0].files, ["src/a.rs"]);
    }

    #[test]
    fn malformed_rows_stay_with_their_row_number() {
        let text = concat!(
            "| ID | Task | Files | Status | Rounds |\n|---|---|---|---|---|\n",
            "| A1 | ok | `a.rs` | queued | 0 |\n",
            "| A2 | too | many | cells | here | extra |\n",
            "| A3 | bad rounds | `a.rs` | queued | two |\n",
            "| bad id! | t | `a.rs` | queued | 0 |\n",
            "| A5 | t | `a.rs` | soonish | 0 |\n",
            "| A6 | t | stubs `x.rs` | queued | 0 |\n",
            "| A1 | dup | `a.rs` | queued | 0 |\n",
        );
        let board = parse(text).unwrap();
        assert_eq!(board.rows.len(), 7, "no row is dropped");
        let by_row: Vec<(usize, usize)> = board.issues().iter().map(|i| (i.row, i.line)).collect();
        assert_eq!(by_row, [(2, 4), (3, 5), (4, 6), (5, 7), (6, 8), (7, 9)]);
        assert!(board.rows[0].schedulable());
        assert!(board.rows[1..].iter().all(|r| !r.schedulable()));
        assert!(board.rows[1].raw_line.is_some() && board.rows[2].raw_line.is_some());
        let msg = board.issues()[4].to_string();
        assert!(msg.starts_with("row 6 (line 8"), "{msg}");

        // unreadable rows survive a render and a second parse unchanged
        let again = parse(&render(&board)).unwrap();
        assert_eq!(again.rows[1].raw_line, board.rows[1].raw_line);
        assert_eq!(again.issues().len(), board.issues().len());
    }

    #[test]
    fn not_a_board_is_an_error() {
        assert!(parse("just text\n").is_err());
        assert!(parse("| ID | Colour |\n|---|---|\n| a | b |\n").is_err());
        assert!(parse("| ID | Task |\n|---|---|\n").is_err());
        assert!(parse("| ID | Task | Status | Task |\n|---|---|---|---|\n").is_err());
    }

    #[test]
    fn hostile_cells_render_escaped() {
        let mut board =
            parse("| ID | Task | Rules | Files | Status |\n|---|---|---|---|---|\n| X1 | t | r | none | queued |\n")
                .unwrap();
        let row = &mut board.rows[0];
        row.task = "a | b\nnew | row\r\n| X2 | evil | none | done |\x1b[31mred\x1b[0m\u{202E}\0end"
            .to_owned();
        row.rules = "back\\| slash\\ and \\\\ and <br> literal".to_owned();
        let md = render(&board);

        assert!(
            !md.contains('\x1b') && !md.contains('\0') && !md.contains('\u{202E}'),
            "{md:?}"
        );
        assert!(!md.contains('\r'));
        let table: Vec<&str> = md.lines().filter(|l| l.starts_with('|')).collect();
        assert_eq!(table.len(), 3, "header, separator and one row: {table:?}");
        assert!(
            table[2].contains("a \\| b<br>new \\| row<br>\\| X2"),
            "{}",
            table[2]
        );

        let back = parse(&md).unwrap();
        assert_eq!(back.rows.len(), 1);
        assert_eq!(back.rows[0].id, "X1");
        assert_eq!(back.rows[0].status, "queued");
        assert!(
            back.rows[0]
                .task
                .contains("a | b\nnew | row\n| X2 | evil | none | done |")
        );
        assert_eq!(
            back.rows[0].rules,
            "back\\| slash\\ and \\\\ and &lt;br&gt; literal"
        );
        assert_eq!(render(&back), md, "render is stable");
    }

    #[test]
    fn hostile_text_lines_and_unreadable_rows_lose_control_characters() {
        let mut board = parse("# T\n| ID | Task | Status |\n|---|---|---|\n| X1 | t | queued |\n| X2 | a | b | c | d |\n")
            .unwrap();
        board.preamble.push("evil \x1b[2J line".to_owned());
        board.notes.push("note \x1b]0;title\x07".to_owned());
        let md = render(&board);
        assert!(!md.contains('\x1b') && !md.contains('\x07'));
    }

    #[test]
    fn render_and_table_sha256_hash_the_same_bytes_on_every_live_board() {
        for (name, text) in LIVE {
            let md = render(&parse(text).unwrap());
            let mark = read_mark(&md).unwrap_or_else(|| panic!("{name}: header"));
            assert_eq!(table_sha256(&md), Some(mark.sha256), "{name}");
        }
    }

    #[test]
    fn unreadable_rows_with_trailing_whitespace_do_not_cause_false_divergence() {
        let text = "| ID | Task | Status |\n|---|---|---|\n| A1 | t | queued |\n| A2 | a | b | c |   \t \n| A3 | t | queued |\n";
        let board = parse(text).unwrap();
        assert!(board.rows[1].raw_line.is_some());
        let md = render(&board);
        let mark = read_mark(&md).unwrap();
        assert_eq!(table_sha256(&md), Some(mark.sha256));
        // a raw line from JSON that is not even a table line is wrapped into one
        let mut hand = board.clone();
        hand.rows[1].raw_line = Some("not a table line  ".to_owned());
        let md = render(&hand);
        assert_eq!(table_sha256(&md), Some(read_mark(&md).unwrap().sha256));
        assert_eq!(md.lines().filter(|l| l.starts_with('|')).count(), 5);
    }

    #[test]
    fn json_boards_cannot_forge_the_header_or_inject_rows() {
        let mut board =
            parse("| ID | Task | Status |\n|---|---|---|\n| X1 | t | queued |\n").unwrap();
        let forged = format!(
            "<!-- rendered by vr-ide rev=1 sha256={} -->",
            "0".repeat(64)
        );
        board.preamble = vec![
            forged.clone(),
            "| ID | Task | Status |".into(),
            "|---|---|---|".into(),
        ];
        board.notes = vec!["| X9 | evil | done |".into(), format!("  {forged}")];
        let md = render(&board);
        let mark = read_mark(&md).unwrap();
        assert_eq!(mark.sha256, sha256_hex(render_table(&board).as_bytes()));
        let back = parse(&md).unwrap();
        assert_eq!(back.rows.len(), 1);
        assert_eq!(back.rows[0].id, "X1");
        assert_eq!(table_sha256(&md), Some(mark.sha256));
    }

    #[test]
    fn dot_segments_and_oversized_cells_are_refused() {
        assert!(norm("`crates/x/./src/a.rs`").is_err());
        assert!(norm("`./a.rs`").is_ok());
        let many: Vec<String> = (0..300).map(|i| format!("`d/f{i}.rs`")).collect();
        let err = norm(&many.join(", ")).unwrap_err();
        assert!(err.contains("256"), "{err}");
        let ok: Vec<String> = (0..256).map(|i| format!("`d/f{i}.rs`")).collect();
        assert_eq!(norm(&ok.join(", ")).unwrap().len(), 256);
    }

    #[test]
    fn header_hash_covers_the_table_and_detects_edits() {
        let board = parse(LIVE[1].1).unwrap();
        let md = render(&board);
        let mark = read_mark(&md).expect("header");
        assert_eq!(mark.rev, board.revision);
        assert_eq!(table_sha256(&md).as_deref(), Some(mark.sha256.as_str()));
        assert_eq!(sha256_hex(render_table(&board).as_bytes()), mark.sha256);

        let edited = md.replacen("| queued |", "| done |", 1);
        assert_ne!(table_sha256(&edited).as_deref(), Some(mark.sha256.as_str()));
        // notes after the table are not part of the hash
        let note_edit = format!("{md}extra note\n");
        assert_eq!(
            table_sha256(&note_edit).as_deref(),
            Some(mark.sha256.as_str())
        );
    }

    #[test]
    fn revision_follows_the_header() {
        let mut board = parse(LIVE[1].1).unwrap();
        board.revision = 7;
        let md = render(&board);
        assert!(md.contains("<!-- rendered by vr-ide rev=7 sha256="));
        assert_eq!(parse(&md).unwrap().revision, 7);
        assert_eq!(md.matches("<!-- rendered by vr-ide").count(), 1);
        assert_eq!(
            render(&parse(&md).unwrap())
                .matches("<!-- rendered by vr-ide")
                .count(),
            1
        );
    }

    #[test]
    fn every_live_board_round_trips() {
        for (name, text) in LIVE {
            let board = parse(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!board.rows.is_empty(), "{name}");
            let first = render(&board);
            let again = parse(&first).unwrap_or_else(|e| panic!("{name} again: {e}"));
            // the render header shifts source line numbers; everything else must be identical
            let (mut a, mut b) = (again.clone(), board.clone());
            a.rows
                .iter_mut()
                .chain(b.rows.iter_mut())
                .for_each(|r| r.line = 0);
            assert_eq!(a, b, "{name}: model changed across render and parse");
            assert_eq!(render(&again), first, "{name}: render is not stable");
            let table_rows = text.lines().filter(|l| l.starts_with('|')).count() - 2;
            assert_eq!(board.rows.len(), table_rows, "{name}: rows dropped");
        }
    }

    /// Prints the live rows whose Files cell did not normalize; run with `--nocapture`.
    #[test]
    fn live_files_normalization_report() {
        let mut failed = 0;
        let mut total = 0;
        for (name, text) in LIVE {
            for issue in parse(text).unwrap().issues() {
                if issue.message.starts_with("Files:") {
                    failed += 1;
                    eprintln!("FILES {name} {issue}");
                }
            }
            total += parse(text).unwrap().rows.len();
        }
        eprintln!("FILES summary: {failed} of {total} live rows failed to normalize");
    }
}
