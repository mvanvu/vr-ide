//! The committed version of a file (HEAD) and a unified line diff for the changes review.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::Result;
use crate::parse::{as_bytes, fields, lossy, os};
use crate::repo::Repo;

/// What HEAD holds at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadKind {
    File,
    Executable,
    Symlink,
    /// A gitlink: a submodule's commit, no content here.
    Submodule,
    /// A tree: the path is a folder in HEAD.
    Folder,
}

/// The HEAD entry of one path. `bytes` is the blob's raw content (empty for a submodule or a
/// folder); a symlink's bytes are its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadBlob {
    pub kind: HeadKind,
    pub bytes: Vec<u8>,
}

impl Repo {
    /// The HEAD entry of `path`; `None` when HEAD has no commit yet or does not hold the path.
    /// The blob is read raw (no smudge filter runs) and bounded by the per-file cap
    /// ([`GitError::TooLarge`]).
    pub fn head_blob(&self, path: &Path) -> Result<Option<HeadBlob>> {
        let rel = self.relative(path)?;
        if self.head_oid()?.is_none() {
            return Ok(None);
        }
        let out = self.run(&[
            os("ls-tree"),
            os("-z"),
            os("HEAD"),
            os("--"),
            rel.as_os_str(),
        ])?;
        for rec in fields(&out) {
            // "<mode> <type> <oid>\t<path>"
            let Some(tab) = rec.iter().position(|&b| b == b'\t') else {
                continue;
            };
            if &rec[tab + 1..] != as_bytes(&rel) {
                continue;
            }
            let meta = lossy(&rec[..tab]);
            let mut parts = meta.split(' ');
            let (Some(mode), Some(kind), Some(oid)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let kind = match (mode, kind) {
                ("100644", "blob") => HeadKind::File,
                ("100755", "blob") => HeadKind::Executable,
                ("120000", "blob") => HeadKind::Symlink,
                ("160000", "commit") => HeadKind::Submodule,
                (_, "tree") => HeadKind::Folder,
                _ => return Err(crate::parse::parse_err("ls-tree", meta.clone())),
            };
            let bytes = match kind {
                HeadKind::Submodule | HeadKind::Folder => Vec::new(),
                _ => self.blob(oid)?,
            };
            return Ok(Some(HeadBlob { kind, bytes }));
        }
        Ok(None)
    }

    /// True when a `filter` attribute applies to `path`: git then stores the file through a
    /// clean filter, so the worktree bytes and the HEAD blob may differ while git calls the
    /// file unchanged. Only the attribute is read; no filter runs.
    pub fn has_filter(&self, path: &Path) -> Result<bool> {
        let rel = self.relative(path)?;
        let out = self.run(&[
            os("check-attr"),
            os("-z"),
            os("filter"),
            os("--"),
            rel.as_os_str(),
        ])?;
        let f = fields(&out);
        Ok(f.chunks(3)
            .filter(|c| c.len() == 3 && c[1] == b"filter")
            .any(|c| c[2] != b"unspecified" && c[2] != b"unset"))
    }
}

/// The kind of a line of a unified diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    /// `@@ -a,b +c,d @@`.
    Hunk,
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file` after the line it is about.
    NoNewline,
}

/// One line of a unified diff; `text` holds no line break and no `+`/`-`/space prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

/// How long the line diff may search for the shortest edit before it settles for a longer one.
const DIFF_DEADLINE: Duration = Duration::from_millis(500);

/// Text of the line [`DiffKind::NoNewline`] stands for, as git prints it.
pub const NO_NEWLINE: &str = "\\ No newline at end of file";

/// A unified line diff of `old` against `new` with `context` unchanged lines around each change,
/// hunk headers numbered as git numbers them. Empty when the texts are equal.
pub fn unified(old: &str, new: &str, context: usize) -> Vec<DiffLine> {
    use similar::{Algorithm, ChangeTag, TextDiff};
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .deadline(Instant::now() + DIFF_DEADLINE)
        .diff_lines(old, new);
    let mut out = Vec::new();
    for group in diff.grouped_ops(context) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old_range = first.old_range().start..last.old_range().end;
        let new_range = first.new_range().start..last.new_range().end;
        out.push(DiffLine {
            kind: DiffKind::Hunk,
            text: format!(
                "@@ -{} +{} @@",
                range(old_range.start, old_range.len()),
                range(new_range.start, new_range.len())
            ),
        });
        for op in &group {
            for change in diff.iter_changes(op) {
                let kind = match change.tag() {
                    ChangeTag::Equal => DiffKind::Context,
                    ChangeTag::Delete => DiffKind::Removed,
                    ChangeTag::Insert => DiffKind::Added,
                };
                let value = change.value();
                let line = value.strip_suffix('\n').unwrap_or(value);
                let line = line.strip_suffix('\r').unwrap_or(line);
                out.push(DiffLine {
                    kind,
                    text: line.to_string(),
                });
                if !value.ends_with('\n') {
                    out.push(DiffLine {
                        kind: DiffKind::NoNewline,
                        text: NO_NEWLINE.to_string(),
                    });
                }
            }
        }
    }
    out
}

/// git's hunk range: 1-based start, the length left out when it is 1, and the line before the
/// change (0 at the top) when the range is empty.
fn range(start: usize, len: usize) -> String {
    match len {
        0 => format!("{start},0"),
        1 => format!("{}", start + 1),
        n => format!("{},{n}", start + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(lines: &[DiffLine]) -> String {
        lines
            .iter()
            .map(|l| match l.kind {
                DiffKind::Hunk | DiffKind::NoNewline => l.text.clone(),
                DiffKind::Context => format!(" {}", l.text),
                DiffKind::Added => format!("+{}", l.text),
                DiffKind::Removed => format!("-{}", l.text),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn hunks_carry_the_context_asked_for() {
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        let new = "a\nb\nC\nd\ne\nf\ng\nh\n";
        assert_eq!(
            render(&unified(old, new, 1)),
            "@@ -2,3 +2,3 @@\n b\n-c\n+C\n d\n@@ -7 +7,2 @@\n g\n+h"
        );
    }

    #[test]
    fn equal_texts_have_no_diff() {
        assert!(unified("a\nb\n", "a\nb\n", 3).is_empty());
        assert!(unified("", "", 3).is_empty());
    }

    #[test]
    fn a_new_file_and_a_removed_file_count_from_zero() {
        assert_eq!(render(&unified("", "x\ny\n", 3)), "@@ -0,0 +1,2 @@\n+x\n+y");
        assert_eq!(render(&unified("x\n", "", 3)), "@@ -1 +0,0 @@\n-x");
    }

    #[test]
    fn a_missing_last_line_break_is_marked_and_crlf_is_not_shown() {
        assert_eq!(
            render(&unified("a\r\nb", "a\r\nB", 3)),
            format!("@@ -1,2 +1,2 @@\n a\n-b\n{NO_NEWLINE}\n+B\n{NO_NEWLINE}")
        );
    }
}
