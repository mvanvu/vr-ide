//! Scheduler: ready set, caps and file overlap. Pure functions over a `Board`; the caller owns
//! the running set, the caps and the facts that live outside the board (external dependencies,
//! the threat model).
//!
//! Every doubt resolves to "not ready" or "overlap": a task started late costs a tick, a task
//! started on a clashing file costs a merge.

use std::collections::HashSet;

use super::board::{Board, Row, Status, valid_id};

/// What a running task occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Writes files: counts against `max_agents` and against file overlap.
    Developer,
    /// Reviews or checks a branch: counts against `max_verifiers` only.
    Verifier,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub id: String,
    pub role: Role,
    /// Normalized globs the task holds (empty for verifiers).
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub max_agents: usize,
    pub max_verifiers: usize,
}

/// Facts the board cannot answer.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Satisfied conditions outside this board, such as `B1 merged` or `R28d` (case and spacing
    /// are ignored).
    pub external_done: HashSet<String>,
    /// A threat model path exists; security-tagged rows wait for it.
    pub threat_model: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyTask {
    pub id: String,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schedule {
    /// In start order: fix rounds, then review/QC, then queued rows in board order.
    pub ready: Vec<ReadyTask>,
    /// Every candidate row that cannot start now, in the same order, with the reason.
    pub blocked: Vec<Blocked>,
}

/// The ready set. Candidates are rows in `fix`, `review`, `qc` or `queued`; rows that are
/// already running are skipped. Tasks chosen in this call count as running for the later ones.
pub fn next_ready(board: &Board, running: &[Running], caps: Caps, ctx: &Context) -> Schedule {
    let mut candidates: Vec<(u8, &Row)> = board
        .rows
        .iter()
        .filter(|r| !running.iter().any(|t| t.id == r.id))
        .filter_map(|r| Some((priority(r.status_kind()?)?, r)))
        .collect();
    candidates.sort_by_key(|(p, _)| *p); // stable: board order inside a class

    let mut held: Vec<Running> = running.to_vec();
    let mut out = Schedule::default();
    for (_, row) in candidates {
        let status = row.status_kind();
        match check(board, row, status, &held, caps, ctx) {
            Ok(role) => {
                held.push(Running {
                    id: row.id.clone(),
                    role,
                    files: row.files.clone(),
                });
                out.ready.push(ReadyTask {
                    id: row.id.clone(),
                    role,
                });
            }
            Err(reason) => out.blocked.push(Blocked {
                id: row.id.clone(),
                reason,
            }),
        }
    }
    out
}

fn priority(status: Status) -> Option<u8> {
    match status {
        Status::Fix => Some(0),
        Status::Review | Status::Qc => Some(1),
        Status::Queued => Some(2),
        _ => None,
    }
}

fn check(
    board: &Board,
    row: &Row,
    status: Option<Status>,
    held: &[Running],
    caps: Caps,
    ctx: &Context,
) -> Result<Role, String> {
    if !row.schedulable() {
        return Err(format!("row has problems: {}", row.problems.join("; ")));
    }
    let role = match status {
        Some(Status::Review | Status::Qc) => Role::Verifier,
        _ => Role::Developer,
    };
    if role == Role::Developer && row.files.is_empty() {
        return Err("Files cell names no usable file".to_owned());
    }
    if status == Some(Status::Queued) {
        if has_tag(&row.tags, "security") && !ctx.threat_model {
            return Err("security task waits for the threat model".to_owned());
        }
        deps_met(board, row, ctx)?;
    }
    if role == Role::Developer
        && let Some(other) = held
            .iter()
            .filter(|t| t.role == Role::Developer)
            .find(|t| t.files.is_empty() || files_overlap(&row.files, &t.files))
    {
        return Err(format!("files overlap running task {}", other.id));
    }
    let used = held.iter().filter(|t| t.role == role).count();
    let (cap, name) = match role {
        Role::Developer => (caps.max_agents, "max_agents"),
        Role::Verifier => (caps.max_verifiers, "max_verifiers"),
    };
    if used >= cap {
        return Err(format!("cap reached: {name} {cap}"));
    }
    Ok(role)
}

fn has_tag(tags: &str, tag: &str) -> bool {
    tags.split(|c: char| !(c.is_alphanumeric() || c == '-'))
        .any(|t| t.eq_ignore_ascii_case(tag))
}

/// `Ok` when every dependency in the cell is satisfied; otherwise the reason.
fn deps_met(board: &Board, row: &Row, ctx: &Context) -> Result<(), String> {
    let deps = parse_deps(&row.depends)?;
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let external: HashSet<String> = ctx.external_done.iter().map(|s| norm(s)).collect();
    let mut unmet = Vec::new();
    for (id, word) in deps {
        let done = match board.row(&id) {
            Some(r) => r.status_kind() == Some(Status::Done),
            None => {
                let bare = norm(&id);
                let full = word.map_or(bare.clone(), |w| format!("{bare} {w}"));
                external.contains(&full) || external.contains(&bare)
            }
        };
        if !done {
            let state = board.row(&id).and_then(Row::status_kind);
            unmet.push(match state {
                Some(s @ (Status::Dropped | Status::Split)) => format!(
                    "{id} ({})",
                    if s == Status::Dropped {
                        "dropped"
                    } else {
                        "split"
                    }
                ),
                _ => id,
            });
        }
    }
    if unmet.is_empty() {
        Ok(())
    } else {
        Err(format!("waiting for {}", unmet.join(", ")))
    }
}

/// Splits a Depends cell into `(id, condition word)` pairs. Anything that is not a list of
/// `ID`, `ID merged` or `ID done` is unparseable.
fn parse_deps(cell: &str) -> Result<Vec<(String, Option<&'static str>)>, String> {
    let trimmed = cell.trim();
    if matches!(
        trimmed.to_lowercase().as_str(),
        "" | "—" | "–" | "-" | "none" | "n/a"
    ) {
        return Ok(Vec::new());
    }
    let unparseable = || {
        format!(
            "unparseable Depends cell {trimmed:?}; name rows as `A, B merged` and move notes to the Task cell"
        )
    };
    let mut out = Vec::new();
    for part in trimmed.split([',', '+', '&']) {
        let words: Vec<&str> = part.split_whitespace().collect();
        let (id, word) = match words.as_slice() {
            [id] => (*id, None),
            [id, w] if w.eq_ignore_ascii_case("merged") => (*id, Some("merged")),
            [id, w] if w.eq_ignore_ascii_case("done") => (*id, Some("done")),
            _ => return Err(unparseable()),
        };
        if !valid_id(id) {
            return Err(unparseable());
        }
        out.push((id.to_owned(), word));
    }
    Ok(out)
}

/// Whether any glob of `a` may match a path that a glob of `b` also matches. Conservative.
pub fn files_overlap(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| b.iter().any(|y| glob_overlap(x, y)))
}

const MAX_BRACE_ALTERNATIVES: usize = 64;

pub fn glob_overlap(a: &str, b: &str) -> bool {
    let (Some(xs), Some(ys)) = (expand_braces(a), expand_braces(b)) else {
        return true;
    };
    xs.iter().any(|x| ys.iter().any(|y| plain_overlap(x, y)))
}

/// Expands `{a,b}` groups (nesting allowed). `None` when unbalanced or too many alternatives.
fn expand_braces(glob: &str) -> Option<Vec<String>> {
    let Some(open) = glob.find('{') else {
        return if glob.contains('}') {
            None
        } else {
            Some(vec![glob.to_owned()])
        };
    };
    let mut depth = 0usize;
    let mut parts = Vec::new();
    let mut start = open + 1;
    let mut close = None;
    for (i, c) in glob[open..].char_indices() {
        let i = open + i;
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    parts.push(&glob[start..i]);
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => {
                parts.push(&glob[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    let close = close?;
    let (head, tail) = (&glob[..open], &glob[close + 1..]);
    let mut out = Vec::new();
    for p in parts {
        for e in expand_braces(&format!("{head}{p}{tail}"))? {
            out.push(e);
            if out.len() > MAX_BRACE_ALTERNATIVES {
                return None;
            }
        }
    }
    Some(out)
}

fn plain_overlap(a: &str, b: &str) -> bool {
    let clean = |s: &str| {
        s.trim()
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_owned()
    };
    let (a, b) = (clean(a), clean(b));
    if a.is_empty() || b.is_empty() {
        return true;
    }
    for (x, y) in a.split('/').zip(b.split('/')) {
        if x.contains("**") || y.contains("**") {
            return true;
        }
        if !segment_may_match(x, y) {
            return false;
        }
    }
    // One is a prefix of the other: the shorter may name a directory holding the longer.
    true
}

fn is_wild(s: &str) -> bool {
    s.contains(['*', '?', '[', ']'])
}

fn segment_may_match(x: &str, y: &str) -> bool {
    match (is_wild(x), is_wild(y)) {
        (false, false) => x == y,
        (true, false) => x.contains(['[', ']']) || wildcard(x.as_bytes(), y.as_bytes()),
        (false, true) => y.contains(['[', ']']) || wildcard(y.as_bytes(), x.as_bytes()),
        (true, true) => true,
    }
}

/// `*` and `?` matching of one path segment.
fn wildcard(pat: &[u8], text: &[u8]) -> bool {
    match pat.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|i| wildcard(rest, &text[i..])),
        Some((b'?', rest)) => !text.is_empty() && wildcard(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && wildcard(rest, &text[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, status: &str, depends: &str, files: &[&str]) -> Row {
        Row {
            id: id.into(),
            depends: depends.into(),
            status: status.into(),
            files: files.iter().map(|s| s.to_string()).collect(),
            ..Row::default()
        }
    }

    fn board(rows: Vec<Row>) -> Board {
        Board {
            schema: 1,
            revision: 0,
            preamble: Vec::new(),
            columns: Vec::new(),
            rows,
            notes: Vec::new(),
        }
    }

    const CAPS: Caps = Caps {
        max_agents: 3,
        max_verifiers: 2,
    };

    fn ids(s: &Schedule) -> Vec<&str> {
        s.ready.iter().map(|t| t.id.as_str()).collect()
    }

    fn reason<'a>(s: &'a Schedule, id: &str) -> &'a str {
        &s.blocked.iter().find(|b| b.id == id).unwrap().reason
    }

    fn dev(id: &str, files: &[&str]) -> Running {
        Running {
            id: id.into(),
            role: Role::Developer,
            files: files.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn glob_overlap_table() {
        let cases = [
            ("a/b.rs", "a/b.rs", true),
            ("a/b.rs", "a/c.rs", false),
            ("a/b", "a/b/c.rs", true),
            ("a/b/", "a/b/c.rs", true),
            ("./a/b.rs", "a/b.rs", true),
            ("a/**", "a/x/y.rs", true),
            ("**", "z.rs", true),
            ("a/**", "b/x.rs", false),
            ("a/*.rs", "a/b.rs", true),
            ("a/*.rs", "a/b.toml", false),
            ("a/*.rs", "a/b*", true),
            ("a/?.rs", "a/bc.rs", false),
            ("a/[ab].rs", "a/c.rs", true),
            ("a/{x,y}.rs", "a/y.rs", true),
            ("a/{x,y}.rs", "a/z.rs", false),
            ("a/{x,y}/**", "a/y/q.rs", true),
            ("a/{x,y", "b/c", true),
            ("", "a", true),
            ("src/a.rs", "src/a.rs/x", true),
            ("src/a/b.rs", "tests/a/b.rs", false),
        ];
        for (a, b, want) in cases {
            assert_eq!(glob_overlap(a, b), want, "{a} vs {b}");
            assert_eq!(glob_overlap(b, a), want, "{b} vs {a}");
        }
    }

    #[test]
    fn brace_expansion_over_the_cap_counts_as_overlap() {
        let big = "a/{1,2,3,4,5,6,7,8}{1,2,3,4,5,6,7,8}{1,2}.rs";
        assert!(glob_overlap(big, "z/q.rs"));
    }

    #[test]
    fn dependency_cells() {
        let b = board(vec![
            row("A", "done", "", &["a"]),
            row("B", "queued", "A", &["b"]),
            row("C", "queued", "A, B", &["c"]),
            row("D", "queued", "A + X1 merged", &["d"]),
            row("E", "queued", "design: —; build: A", &["e"]),
            row("F", "queued", "—", &["f"]),
            row("G", "queued", "A merged", &["g"]),
            row("H", "queued", "bad id!", &["h"]),
        ]);
        let mut ctx = Context::default();
        let s = next_ready(
            &b,
            &[],
            Caps {
                max_agents: 20,
                max_verifiers: 20,
            },
            &ctx,
        );
        assert_eq!(ids(&s), ["B", "F", "G"]);
        assert_eq!(reason(&s, "C"), "waiting for B");
        assert_eq!(reason(&s, "D"), "waiting for X1");
        assert!(reason(&s, "E").starts_with("unparseable Depends"));
        assert!(reason(&s, "H").starts_with("unparseable Depends"));
        ctx.external_done.insert("x1  Merged".into());
        let s = next_ready(
            &b,
            &[],
            Caps {
                max_agents: 20,
                max_verifiers: 20,
            },
            &ctx,
        );
        assert!(ids(&s).contains(&"D"));
    }

    #[test]
    fn dependency_on_unfinished_row_states() {
        let b = board(vec![
            row("A", "dropped", "", &["a"]),
            row("S", "split", "", &["s"]),
            row("P", "running", "", &["p"]),
            row("X", "queued", "A", &["x"]),
            row("Y", "queued", "S", &["y"]),
            row("Z", "queued", "P", &["z"]),
        ]);
        let s = next_ready(&b, &[], CAPS, &Context::default());
        assert!(s.ready.is_empty());
        assert_eq!(s.blocked.len(), 3);
        assert_eq!(reason(&s, "X"), "waiting for A (dropped)");
        assert_eq!(reason(&s, "Y"), "waiting for S (split)");
        assert_eq!(reason(&s, "Z"), "waiting for P");
    }

    #[test]
    fn overlap_with_running_and_between_selected() {
        let b = board(vec![
            row("A", "queued", "", &["src/orch/**"]),
            row("B", "queued", "", &["src/orch/sched.rs"]),
            row("C", "queued", "", &["src/ui/x.rs"]),
            row("D", "queued", "", &["docs/a.md"]),
        ]);
        let s = next_ready(&b, &[dev("R", &["docs/**"])], CAPS, &Context::default());
        assert_eq!(ids(&s), ["A", "C"]);
        assert_eq!(reason(&s, "B"), "files overlap running task A");
        assert_eq!(reason(&s, "D"), "files overlap running task R");
    }

    #[test]
    fn caps_apply_per_role() {
        let b = board(vec![
            row("A", "queued", "", &["a"]),
            row("B", "queued", "", &["b"]),
            row("V1", "review", "", &["a"]),
            row("V2", "qc", "", &["a"]),
            row("V3", "review", "", &["a"]),
        ]);
        let caps = Caps {
            max_agents: 1,
            max_verifiers: 2,
        };
        let s = next_ready(&b, &[], caps, &Context::default());
        assert_eq!(ids(&s), ["V1", "V2", "A"]);
        assert_eq!(reason(&s, "V3"), "cap reached: max_verifiers 2");
        assert_eq!(reason(&s, "B"), "cap reached: max_agents 1");
        // Running verifiers use verifier slots, running developers use developer slots.
        let running = [Running {
            id: "Z".into(),
            role: Role::Verifier,
            files: vec![],
        }];
        let s = next_ready(&b, &running, caps, &Context::default());
        assert_eq!(ids(&s), ["V1", "A"]);
    }

    #[test]
    fn zero_caps_block_everything() {
        let b = board(vec![
            row("A", "queued", "", &["a"]),
            row("V", "qc", "", &["a"]),
        ]);
        let s = next_ready(
            &b,
            &[],
            Caps {
                max_agents: 0,
                max_verifiers: 0,
            },
            &Context::default(),
        );
        assert!(s.ready.is_empty());
        assert_eq!(s.blocked.len(), 2);
    }

    #[test]
    fn priority_fix_then_verify_then_queued_in_board_order() {
        let b = board(vec![
            row("Q1", "queued", "", &["q1"]),
            row("R1", "review", "", &["r1"]),
            row("F1", "fix (round 2)", "", &["f1"]),
            row("Q2", "queued", "", &["q2"]),
            row("C1", "qc", "", &["c1"]),
            row("F2", "fix", "", &["f2"]),
        ]);
        let caps = Caps {
            max_agents: 9,
            max_verifiers: 9,
        };
        let s = next_ready(&b, &[], caps, &Context::default());
        assert_eq!(ids(&s), ["F1", "F2", "R1", "C1", "Q1", "Q2"]);
        // Under a tight cap the fix rounds win over queued rows.
        let caps = Caps {
            max_agents: 2,
            max_verifiers: 9,
        };
        let s = next_ready(&b, &[], caps, &Context::default());
        assert_eq!(ids(&s), ["F1", "F2", "R1", "C1"]);
        assert_eq!(reason(&s, "Q1"), "cap reached: max_agents 2");
    }

    #[test]
    fn security_waits_for_threat_model() {
        let mut sec = row("S", "queued", "", &["s"]);
        sec.tags = "ui, Security".into();
        let mut other = row("T", "queued", "", &["t"]);
        other.tags = "insecure-ish".into();
        let b = board(vec![sec, other]);
        let mut ctx = Context::default();
        let s = next_ready(&b, &[], CAPS, &ctx);
        assert_eq!(ids(&s), ["T"]);
        assert_eq!(reason(&s, "S"), "security task waits for the threat model");
        ctx.threat_model = true;
        assert_eq!(ids(&next_ready(&b, &[], CAPS, &ctx)), ["S", "T"]);
    }

    #[test]
    fn unparseable_files_and_problem_rows_never_ready() {
        let mut bad = row("B", "queued", "", &["b"]);
        bad.problems.push("unknown status".into());
        let b = board(vec![
            row("A", "queued", "", &[]),
            bad,
            row("V", "review", "", &[]),
        ]);
        let s = next_ready(&b, &[], CAPS, &Context::default());
        assert_eq!(ids(&s), ["V"]);
        assert_eq!(reason(&s, "A"), "Files cell names no usable file");
        assert!(reason(&s, "B").starts_with("row has problems"));
    }

    #[test]
    fn non_candidates_and_running_rows_are_skipped() {
        let b = board(vec![
            row("A", "in progress", "", &["a"]),
            row("B", "blocked", "", &["b"]),
            row("C", "done", "", &["c"]),
            row("D", "paused", "", &["d"]),
            row("E", "queued", "", &["e"]),
            row("F", "queued", "", &["f"]),
        ]);
        let s = next_ready(&b, &[dev("F", &["f"])], CAPS, &Context::default());
        assert_eq!(ids(&s), ["E"]);
        assert!(s.blocked.is_empty());
    }

    #[test]
    fn running_developer_with_unknown_files_overlaps_everything() {
        let b = board(vec![
            row("A", "queued", "", &["a"]),
            row("F", "fix", "", &["f"]),
        ]);
        let s = next_ready(&b, &[dev("R", &[])], CAPS, &Context::default());
        assert!(s.ready.is_empty());
        assert_eq!(reason(&s, "A"), "files overlap running task R");
        assert_eq!(reason(&s, "F"), "files overlap running task R");
    }

    #[test]
    fn running_developers_use_agent_slots_but_not_verifier_slots() {
        let b = board(vec![
            row("A", "queued", "", &["a"]),
            row("V", "qc", "", &["a"]),
        ]);
        let caps = Caps {
            max_agents: 2,
            max_verifiers: 1,
        };
        let s = next_ready(
            &b,
            &[dev("R1", &["x"]), dev("R2", &["y"])],
            caps,
            &Context::default(),
        );
        assert_eq!(ids(&s), ["V"]);
        assert_eq!(reason(&s, "A"), "cap reached: max_agents 2");
    }

    #[test]
    fn external_dependency_named_all_and_fix_rows_skip_deps_and_security_gate() {
        let mut fix = row("F", "fix", "NOPE", &["f"]);
        fix.tags = "security".into();
        let b = board(vec![fix, row("Q", "queued", "all", &["q"])]);
        let mut ctx = Context::default();
        let s = next_ready(&b, &[], CAPS, &ctx);
        assert_eq!(ids(&s), ["F"]);
        assert_eq!(reason(&s, "Q"), "waiting for all");
        ctx.external_done.insert("ALL".into());
        assert_eq!(ids(&next_ready(&b, &[], CAPS, &ctx)), ["F", "Q"]);
    }

    #[test]
    fn prose_dependency_reason_tells_how_to_fix_it() {
        let b = board(vec![row(
            "Q",
            "queued",
            "none (worktree from master)",
            &["q"],
        )]);
        let s = next_ready(&b, &[], CAPS, &Context::default());
        assert!(reason(&s, "Q").contains("unparseable Depends cell"));
        assert!(reason(&s, "Q").contains("A, B merged"));
    }

    #[test]
    fn verifier_rows_ignore_file_overlap_and_dependencies() {
        let b = board(vec![row("V", "review", "NOPE", &["src/a.rs"])]);
        let s = next_ready(&b, &[dev("D", &["src/**"])], CAPS, &Context::default());
        assert_eq!(ids(&s), ["V"]);
        assert_eq!(s.ready[0].role, Role::Verifier);
    }
}
