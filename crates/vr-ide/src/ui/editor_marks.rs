//! Editor decorations that follow the cursor: other occurrences of the word under it, the
//! bracket matching the one beside it, and the indent block it sits in. Pure finders over the
//! rope; `editor_view` draws their answers. Every scan is bounded so frame time does not grow
//! with the file.

use vr_core::ropey::{Rope, RopeSlice};

use super::editor_view::{LONG_LINE, content_len};

/// Longest word that is highlighted (chars).
pub const MAX_WORD: usize = 128;
/// Lines with more chars than this are not searched for occurrences.
pub const MAX_OCCURRENCE_LINE: usize = 2000;
/// Chars a bracket search walks before it gives up.
pub const MAX_BRACKET_SCAN: usize = 100_000;
/// Lines the current block is followed up and down.
pub const MAX_BLOCK_LINES: usize = 2000;
/// Leading chars read to measure an indent.
pub const MAX_INDENT_CHARS: usize = 512;

/// A combining mark (Unicode Mn/Mc, such as the accents of decomposed Vietnamese): it belongs to
/// the letter before it.
fn is_combining_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{094F}'
        | '\u{0E31}'
        | '\u{0E34}'..='\u{0E3A}'
        | '\u{0E47}'..='\u{0E4E}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}'
    )
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_combining_mark(c)
}

/// The word under char `head` of `rope` (or ending right before it), as absolute char
/// offsets; none when it is not a word or longer than [`MAX_WORD`].
pub fn word_at(rope: &Rope, head: usize) -> Option<(usize, usize)> {
    let line = rope.char_to_line(head);
    let start = rope.line_to_char(line);
    let end = start + content_len(rope.line(line));
    let on = head < end && is_word_char(rope.char(head));
    let before = head > start && is_word_char(rope.char(head - 1));
    if !on && !before {
        return None;
    }
    let anchor = if on { head } else { head - 1 };
    let mut s = anchor;
    while s > start && is_word_char(rope.char(s - 1)) {
        s -= 1;
        if anchor - s > MAX_WORD {
            return None;
        }
    }
    let mut e = anchor + 1;
    while e < end && is_word_char(rope.char(e)) {
        e += 1;
        if e - s > MAX_WORD {
            return None;
        }
    }
    Some((s, e))
}

/// Whole-word matches of `word` in `line` as char ranges relative to the line start; none for
/// lines over [`MAX_OCCURRENCE_LINE`].
pub fn word_ranges(line: RopeSlice, word: &[char]) -> Vec<(usize, usize)> {
    let n = content_len(line);
    if word.is_empty() || n > MAX_OCCURRENCE_LINE {
        return Vec::new();
    }
    let chars: Vec<char> = line.chars().take(n).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if !is_word_char(chars[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && is_word_char(chars[j]) {
            j += 1;
        }
        if chars[i..j] == *word {
            out.push((i, j));
        }
        i = j;
    }
    out
}

fn pair(c: char) -> Option<(char, char, bool)> {
    Some(match c {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        '}' => ('{', '}', false),
        _ => return None,
    })
}

/// The bracket on `head` (else the one before it) and its partner, as absolute char offsets
/// `(under the cursor, partner)`. Only the same kind of bracket is counted; brackets inside
/// strings and comments are counted like any other.
pub fn matching_bracket(rope: &Rope, head: usize) -> Option<(usize, usize)> {
    let len = rope.len_chars();
    let candidates = [
        (head < len).then_some(head),
        head.checked_sub(1).filter(|&p| p < len),
    ];
    for pos in candidates.into_iter().flatten() {
        let Some((open, close, forward)) = pair(rope.char(pos)) else {
            continue;
        };
        let mut depth = 0usize;
        let mut hit = None;
        if forward {
            for (k, c) in rope.chars_at(pos + 1).take(MAX_BRACKET_SCAN).enumerate() {
                if c == open {
                    depth += 1;
                } else if c == close {
                    if depth == 0 {
                        hit = Some(pos + 1 + k);
                        break;
                    }
                    depth -= 1;
                }
            }
        } else {
            for (k, c) in rope
                .chars_at(pos)
                .reversed()
                .take(MAX_BRACKET_SCAN)
                .enumerate()
            {
                if c == close {
                    depth += 1;
                } else if c == open {
                    if depth == 0 {
                        hit = Some(pos - 1 - k);
                        break;
                    }
                    depth -= 1;
                }
            }
        }
        if let Some(m) = hit {
            return Some((pos, m));
        }
    }
    None
}

/// Indent of `line` in display columns; none for a blank line. A very long line counts as
/// indent 0 (it is never measured).
pub fn indent_cols(line: RopeSlice, tab_width: usize) -> Option<usize> {
    if line.len_chars() > LONG_LINE {
        return Some(0);
    }
    let tw = tab_width.max(1);
    let n = content_len(line);
    let mut col = 0;
    for (i, c) in line.chars().take(n).enumerate() {
        match c {
            ' ' => col += 1,
            '\t' => col += tw - col % tw,
            _ => return Some(col),
        }
        if i >= MAX_INDENT_CHARS {
            return Some(col);
        }
    }
    None
}

/// Indent of the first code line after `line` (within [`MAX_BLOCK_LINES`] lines) and that
/// line's index; the guides of a blank line follow it.
pub fn next_code_indent(rope: &Rope, line: usize, tab_width: usize) -> Option<(usize, usize)> {
    let tw = tab_width.max(1);
    (line + 1..rope.len_lines())
        .take(MAX_BLOCK_LINES)
        .find_map(|l| indent_cols(rope.line(l), tw).map(|i| (l, i)))
}

/// [`next_code_indent`] for a run of rows: a scan answers every blank row up to the code line
/// it found, so a long blank run costs one scan.
#[derive(Default)]
pub struct NextIndent {
    until: usize,
    indent: usize,
    pub scans: usize,
}

impl NextIndent {
    /// Indent the guides of blank line `line` follow (0 when no code line follows).
    pub fn at(&mut self, rope: &Rope, line: usize, tab_width: usize) -> usize {
        if line < self.until {
            return self.indent;
        }
        self.scans += 1;
        match next_code_indent(rope, line, tab_width) {
            Some((l, i)) => {
                (self.until, self.indent) = (l, i);
                i
            }
            None => {
                // Nothing follows within reach; the answer holds only when the file ends there.
                let end = rope.len_lines();
                self.until = if end - line <= MAX_BLOCK_LINES {
                    end
                } else {
                    0
                };
                self.indent = 0;
                0
            }
        }
    }
}

/// Char index in `line` of the char covering display column `col`; none past the text.
pub fn char_at_col(line: RopeSlice, col: usize, tab_width: usize) -> Option<usize> {
    let tw = tab_width.max(1);
    let mut c0 = 0;
    for (i, c) in line.chars().take(content_len(line)).enumerate() {
        let w = if c == '\t' { tw - c0 % tw } else { 1 };
        if col < c0 + w {
            return Some(i);
        }
        c0 += w;
    }
    None
}

/// The indent block holding the cursor: the guide column and the first and last line it runs
/// over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub col: usize,
    pub first: usize,
    pub last: usize,
}

impl Block {
    pub fn guide_at(&self, line: usize, col: usize) -> bool {
        col == self.col && line >= self.first && line <= self.last
    }
}

/// The block of line `head_line`: when the next code line is indented deeper the line opens
/// a block at its own indent, else the block is the one its indent sits in. Blank lines
/// continue a block. None on a blank line or at indent 0 without a deeper next line.
pub fn current_block(rope: &Rope, head_line: usize, tab_width: usize) -> Option<Block> {
    let tw = tab_width.max(1);
    let lines = rope.len_lines();
    let indent = |l: usize| indent_cols(rope.line(l), tw);
    let own = indent(head_line)?;
    let next = (head_line + 1..lines)
        .take(MAX_BLOCK_LINES)
        .find_map(indent);
    let col = if next.is_some_and(|n| n > own) {
        own
    } else if own > 0 {
        (own - 1) / tw * tw
    } else {
        return None;
    };
    let inside = |l: usize| indent(l).is_none_or(|i| i > col);
    let mut first = head_line;
    while first > 0 && head_line - first < MAX_BLOCK_LINES && inside(first - 1) {
        first -= 1;
    }
    let mut last = head_line;
    while last + 1 < lines && last - head_line < MAX_BLOCK_LINES && inside(last + 1) {
        last += 1;
    }
    Some(Block { col, first, last })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn word_under_or_before_the_cursor() {
        let r = Rope::from_str("let foo_1 = bar;\n  漢字 x");
        assert_eq!(word_at(&r, 5), Some((4, 9)));
        assert_eq!(word_at(&r, 4), Some((4, 9)));
        assert_eq!(word_at(&r, 9), Some((4, 9)), "end of the word");
        assert_eq!(word_at(&r, 10), None, "on the space between words");
        assert_eq!(word_at(&r, 12), Some((12, 15)));
        let cjk = r.line_to_char(1) + 3;
        assert_eq!(word_at(&r, cjk), Some((cjk - 1, cjk + 1)));
        assert_eq!(word_at(&Rope::from_str(""), 0), None);
        let long = Rope::from_str(&"a".repeat(MAX_WORD + 5));
        assert_eq!(word_at(&long, 3), None);
    }

    #[test]
    fn occurrences_are_whole_words() {
        let r = Rope::from_str("foo foobar xfoo foo\t(foo)\n");
        let got = word_ranges(r.line(0), &chars("foo"));
        assert_eq!(got, vec![(0, 3), (16, 19), (21, 24)]);
        assert!(word_ranges(r.line(0), &[]).is_empty());
        let huge = Rope::from_str(&"foo ".repeat(MAX_OCCURRENCE_LINE));
        assert!(word_ranges(huge.line(0), &chars("foo")).is_empty());
    }

    #[test]
    fn matching_bracket_pairs_nested_and_adjacent() {
        let r = Rope::from_str("f(a[1], (b))\n");
        assert_eq!(matching_bracket(&r, 1), Some((1, 11)));
        assert_eq!(matching_bracket(&r, 2), Some((1, 11)), "after the bracket");
        assert_eq!(
            matching_bracket(&r, 12),
            Some((11, 1)),
            "close, cursor after"
        );
        assert_eq!(matching_bracket(&r, 3), Some((3, 5)), "square pair");
        assert_eq!(matching_bracket(&r, 8), Some((8, 10)), "inner pair");
        assert_eq!(matching_bracket(&r, 0), None);
        let open = Rope::from_str("{ (]");
        assert_eq!(matching_bracket(&open, 0), None, "unmatched");
        assert_eq!(matching_bracket(&open, 2), None, "other kinds do not count");
    }

    #[test]
    fn combining_marks_keep_a_decomposed_word_whole() {
        let nfd = "ti\u{0302}\u{0301}ng viet\u{0323}";
        let r = Rope::from_str(nfd);
        assert_eq!(word_at(&r, 3), Some((0, 6)));
        assert_eq!(word_at(&r, 4), Some((0, 6)), "on the mark");
        assert_eq!(word_at(&r, 6), Some((0, 6)), "end of the word");
        let got = word_ranges(r.line(0), &chars("ti\u{0302}\u{0301}ng"));
        assert_eq!(got, vec![(0, 6)]);
        let part = word_ranges(r.line(0), &chars("tiing"));
        assert!(part.is_empty());
    }

    #[test]
    fn a_blank_run_costs_one_scan() {
        let text = format!("a {{\n{}    b\n", "\n".repeat(500));
        let r = Rope::from_str(&text);
        let mut n = NextIndent::default();
        for l in 1..=500 {
            assert_eq!(n.at(&r, l, 4), 4);
        }
        assert_eq!(n.scans, 1);
        assert_eq!(
            char_at_col(Rope::from_str("\t  x").slice(..), 5, 4),
            Some(2)
        );
        assert_eq!(char_at_col(Rope::from_str("\t").slice(..), 4, 4), None);
    }

    #[test]
    fn blank_line_follows_the_next_code_indent() {
        let r = Rope::from_str("a {\n\n    b\n\n");
        assert_eq!(next_code_indent(&r, 1, 4), Some((2, 4)));
        assert_eq!(next_code_indent(&r, 3, 4), None);
    }

    #[test]
    fn indent_counts_tabs_to_stops_and_skips_blank_lines() {
        let r = Rope::from_str("    a\n\t  b\n   \n\n");
        assert_eq!(indent_cols(r.line(0), 4), Some(4));
        assert_eq!(indent_cols(r.line(1), 4), Some(6));
        assert_eq!(indent_cols(r.line(2), 4), None);
        assert_eq!(indent_cols(r.line(3), 4), None);
    }

    #[test]
    fn block_of_the_cursor_line() {
        let text = "fn a() {\n    if x {\n        y;\n\n        z;\n    }\n}\nfn b() {}\n";
        let r = Rope::from_str(text);
        // On the opener: its own block, at its indent.
        assert_eq!(
            current_block(&r, 0, 4),
            Some(Block {
                col: 0,
                first: 0,
                last: 5
            })
        );
        // Inside the inner block: the guide of the level the line sits in, across the blank
        // line.
        assert_eq!(
            current_block(&r, 2, 4),
            Some(Block {
                col: 4,
                first: 2,
                last: 4
            })
        );
        assert_eq!(
            current_block(&r, 1, 4),
            Some(Block {
                col: 4,
                first: 1,
                last: 4
            })
        );
        // A closing brace at indent 0 with nothing deeper after it has no block.
        assert_eq!(current_block(&r, 6, 4), None);
        assert_eq!(current_block(&r, 3, 4), None, "blank line");
        assert!(
            Block {
                col: 4,
                first: 1,
                last: 5
            }
            .guide_at(3, 4)
        );
        assert!(
            !Block {
                col: 4,
                first: 1,
                last: 5
            }
            .guide_at(6, 4)
        );
    }
}
