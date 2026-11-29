//! Board model: rows with the columns of the markdown task board, a normalized `files` glob list
//! and optional runtime fields. Pure data and validation; parsing and rendering live in
//! `board_md`, persistence in `store`.
//!
//! Every field is data (SEC-O6): nothing here becomes argv except a validated ID.

use serde::{Deserialize, Serialize};

/// Version of the JSON layout written by the store.
pub const SCHEMA_VERSION: u32 = 1;

/// A column of the markdown table, independent of the label a given board uses for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    Id,
    Task,
    Owner,
    Depends,
    Tags,
    Rules,
    Files,
    Verify,
    Size,
    Model,
    Status,
    Rounds,
}

impl Column {
    /// Maps a header label (case-insensitive, with the aliases older boards use).
    pub fn from_label(label: &str) -> Option<Column> {
        Some(match label.trim().to_ascii_lowercase().as_str() {
            "id" => Column::Id,
            "task" | "title" => Column::Task,
            "owner" => Column::Owner,
            "depends on" | "depends" => Column::Depends,
            "tags" => Column::Tags,
            "rules" => Column::Rules,
            "files" => Column::Files,
            "verify with" | "verify" => Column::Verify,
            "size" => Column::Size,
            "model" => Column::Model,
            "status" => Column::Status,
            "rounds" => Column::Rounds,
            _ => return None,
        })
    }
}

/// One header cell: what it means and the label the source board used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub kind: Column,
    pub label: String,
}

/// The state of a row, read from the head of its Status cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Queued,
    Waiting,
    InProgress,
    Running,
    Review,
    Qc,
    Fix,
    Merging,
    Paused,
    Blocked,
    /// The watchdog stopped the row's worker after the stall limit with no output (AC-O5);
    /// the leader decides what follows (spawn again, or another status).
    Stalled,
    Done,
    Dropped,
    Split,
}

impl Status {
    /// Longest keywords first so `in progress` wins over any shorter prefix.
    const KEYWORDS: &'static [(&'static str, Status)] = &[
        ("in progress", Status::InProgress),
        ("queued", Status::Queued),
        ("waiting", Status::Waiting),
        ("running", Status::Running),
        ("review", Status::Review),
        ("qc", Status::Qc),
        ("fix", Status::Fix),
        ("merging", Status::Merging),
        ("paused", Status::Paused),
        ("blocked", Status::Blocked),
        ("stalled", Status::Stalled),
        ("done", Status::Done),
        ("dropped", Status::Dropped),
        ("split", Status::Split),
    ];

    /// Parses the head of a status cell; the free text after the keyword (`(round 2)`,
    /// `→ A4a + A4b`) is a note and does not change the state.
    pub fn parse(cell: &str) -> Option<Status> {
        let lower = cell.trim().to_lowercase();
        Status::KEYWORDS.iter().find_map(|(word, status)| {
            let rest = lower.strip_prefix(word)?;
            match rest.chars().next() {
                None => Some(*status),
                Some(c) if !c.is_alphanumeric() => Some(*status),
                Some(_) => None,
            }
        })
    }
}

/// Fields vr-ide fills while it supervises a task. All optional; absent in a freshly imported row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runtime {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The main branch commit the task branch started from (its merge scope is base..tip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// The last review verdict (APPROVED / CHANGES_REQUESTED) and the commit it was given for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Verdict>,
    /// The last QC verdict (QC_PASS / QC_FAIL) and the commit it was given for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc: Option<Verdict>,
    /// Where a gated merge stands (kept across a restart so merge_task can finish or redo it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<MergeState>,
}

/// A verdict as reported (text is data, never acted on).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub verdict: String,
    pub commit: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub at: u64,
}

/// The persisted state of a gated merge (orch/merge.rs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeState {
    /// `building`, `gating`, `gated`, `merged` or `failed`.
    pub phase: String,
    /// The main branch commit the integration build started from.
    #[serde(default)]
    pub base: String,
    /// The task commit being merged.
    #[serde(default)]
    pub tip: String,
    /// The merge commit built in the integration worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated: Option<String>,
    /// The status the row had before the merge started (restored on a refusal).
    #[serde(default)]
    pub prior: String,
    #[serde(default)]
    pub attempt: u32,
    /// The gate output tail of a failed gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<String>,
    #[serde(default)]
    pub at: u64,
}

impl Runtime {
    pub fn is_empty(&self) -> bool {
        *self == Runtime::default()
    }
}

/// One task row. Text columns are kept exactly as the board has them (unescaped).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub task: String,
    pub owner: String,
    pub depends: String,
    pub tags: String,
    pub rules: String,
    /// The Files cell as written; `files` is its normalized form.
    pub files_cell: String,
    pub verify: String,
    pub size: String,
    pub model: String,
    pub status: String,
    pub rounds: u32,
    /// Normalized repo-relative globs; empty when the cell names no file or could not be parsed.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Runtime::is_empty")]
    pub runtime: Runtime,
    /// 1-based line of the source markdown (0 when the row did not come from markdown).
    #[serde(default)]
    pub line: usize,
    /// Why the row cannot be scheduled; empty for a healthy row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// The source line of a row whose cells could not be split; rendered back verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_line: Option<String>,
}

impl Row {
    pub fn status_kind(&self) -> Option<Status> {
        Status::parse(&self.status)
    }

    /// A row with any problem stays on the board but is never handed to the scheduler.
    pub fn schedulable(&self) -> bool {
        self.problems.is_empty()
    }
}

/// A validation finding, addressed by the row number the user sees (1-based data row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowIssue {
    pub row: usize,
    pub line: usize,
    pub id: String,
    pub message: String,
}

impl std::fmt::Display for RowIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "row {} (line {}, id {:?}): {}",
            self.row, self.line, self.id, self.message
        )
    }
}

/// The board: markdown header lines, the table, the notes after it, and the revision counter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    #[serde(default = "schema_version")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    /// Lines before the table (title, prose, the `src/` shorthand), without the render mark.
    #[serde(default)]
    pub preamble: Vec<String>,
    pub columns: Vec<ColumnSpec>,
    pub rows: Vec<Row>,
    /// Lines after the table, kept as text.
    #[serde(default)]
    pub notes: Vec<String>,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

/// The problem text of a row whose ID an earlier row already uses.
pub const DUPLICATE_ID: &str = "duplicate id";

/// IDs reach branch names, worktree paths and tool calls, so the alphabet is fixed.
pub fn valid_id(id: &str) -> bool {
    (1..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Board {
    pub fn row(&self, id: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.id == id)
    }

    /// Marks every row whose valid ID an earlier row already uses as unschedulable.
    pub fn mark_duplicates(&mut self) {
        for i in 1..self.rows.len() {
            let dup = valid_id(&self.rows[i].id)
                && self.rows[..i].iter().any(|r| r.id == self.rows[i].id);
            if dup && !self.rows[i].problems.iter().any(|p| p == DUPLICATE_ID) {
                self.rows[i].problems.push(DUPLICATE_ID.to_owned());
            }
        }
    }

    pub fn has_column(&self, kind: Column) -> bool {
        self.columns.iter().any(|c| c.kind == kind)
    }

    /// Checks one row on its own; the result is what `problems` holds.
    pub fn row_problems(row: &Row) -> Vec<String> {
        let mut out = Vec::new();
        if !valid_id(&row.id) {
            out.push(format!(
                "invalid id {:?} (allowed: A-Z a-z 0-9 -, 1 to 16 characters)",
                row.id
            ));
        }
        if row.status_kind().is_none() {
            out.push(format!("unknown status {:?}", row.status));
        }
        out
    }

    /// Every problem on the board, with row numbers: per-row problems plus duplicate IDs.
    pub fn issues(&self) -> Vec<RowIssue> {
        let mut out = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            for message in &row.problems {
                out.push(RowIssue {
                    row: i + 1,
                    line: row.line,
                    id: row.id.clone(),
                    message: message.clone(),
                });
            }
            let listed = row.problems.iter().any(|p| p == DUPLICATE_ID);
            if !listed
                && self.rows[..i]
                    .iter()
                    .any(|r| r.id == row.id && valid_id(&row.id))
            {
                out.push(RowIssue {
                    row: i + 1,
                    line: row.line,
                    id: row.id.clone(),
                    message: DUPLICATE_ID.to_owned(),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_alphabet_and_length() {
        assert!(valid_id("P2-1"));
        assert!(valid_id("T1c"));
        assert!(valid_id("A234567890123456"));
        assert!(!valid_id(""));
        assert!(!valid_id("A2345678901234567"));
        assert!(!valid_id("a b"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id("a_b"));
        assert!(!valid_id("é"));
        assert!(!valid_id("x\n"));
    }

    #[test]
    fn status_head_is_the_state_and_the_tail_a_note() {
        assert_eq!(Status::parse("queued"), Some(Status::Queued));
        assert_eq!(
            Status::parse("in progress (R1, R3)"),
            Some(Status::InProgress)
        );
        assert_eq!(Status::parse("fix (round 3)"), Some(Status::Fix));
        assert_eq!(Status::parse("split → A4a + A4b"), Some(Status::Split));
        assert_eq!(Status::parse("Done"), Some(Status::Done));
        assert_eq!(Status::parse("doneness"), None);
        assert_eq!(Status::parse("opus"), None);
        assert_eq!(Status::parse(""), None);
    }

    #[test]
    fn column_aliases() {
        assert_eq!(Column::from_label("Title"), Some(Column::Task));
        assert_eq!(Column::from_label("Depends on"), Some(Column::Depends));
        assert_eq!(Column::from_label("verify"), Some(Column::Verify));
        assert_eq!(Column::from_label("Colour"), None);
    }

    #[test]
    fn row_problems_and_duplicates_carry_row_numbers() {
        let ok = Row {
            id: "T1".into(),
            status: "done".into(),
            ..Row::default()
        };
        let bad_id = Row {
            id: "T 2".into(),
            status: "done".into(),
            line: 9,
            ..Row::default()
        };
        let bad_status = Row {
            id: "T3".into(),
            status: "soonish".into(),
            ..Row::default()
        };
        assert!(Board::row_problems(&ok).is_empty());
        assert_eq!(Board::row_problems(&bad_id).len(), 1);
        assert_eq!(Board::row_problems(&bad_status).len(), 1);

        let mut dup = ok.clone();
        dup.line = 12;
        let board = Board {
            schema: SCHEMA_VERSION,
            revision: 0,
            preamble: vec![],
            columns: vec![],
            rows: vec![ok, dup],
            notes: vec![],
        };
        let issues = board.issues();
        assert_eq!(issues.len(), 1);
        assert_eq!((issues[0].row, issues[0].line), (2, 12));
        assert_eq!(issues[0].message, "duplicate id");
    }

    #[test]
    fn json_round_trip_skips_empty_runtime_fields() {
        let row = Row {
            id: "T1".into(),
            status: "queued".into(),
            files: vec!["a/**".into()],
            ..Row::default()
        };
        let json = serde_json::to_string(&row).unwrap();
        assert!(!json.contains("runtime"), "{json}");
        assert!(!json.contains("problems"), "{json}");
        let back: Row = serde_json::from_str(&json).unwrap();
        assert_eq!(back, row);

        let mut with_runtime = row;
        with_runtime.runtime.branch = Some("task/T1".into());
        let json = serde_json::to_string(&with_runtime).unwrap();
        assert!(json.contains("task/T1"));
        assert_eq!(serde_json::from_str::<Row>(&json).unwrap(), with_runtime);
    }
}
