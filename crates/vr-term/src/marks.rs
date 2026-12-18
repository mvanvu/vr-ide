//! Shell integration marks (OSC 133, as VS Code's shell integration and FinalTerm define them):
//! `A` the prompt starts, `B` the prompt ends (the command line starts), `C` the command runs,
//! `D[;exit]` it ended.
//!
//! The reader cuts these sequences out of the output before the emulator sees them (it would
//! ignore them). Each prompt gets a number, and the cells the prompt writes carry it as a
//! hyperlink no program can send (its URI starts with a NUL byte, which OSC strings never
//! hold). So a command stays tied to its prompt's line through scrolling, the history, a width
//! change that re-wraps it and a clear; it is gone with its line. Marks are taken from any
//! output, as VS Code takes them: a file printed with `cat` can add or end commands on the
//! screen, which only changes what the gutter shows; nothing is ever run from a mark.

use std::collections::VecDeque;
use std::time::Instant;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Cell as TermCell;
use alacritty_terminal::vte::ansi::{Handler, Hyperlink};

use crate::types::CommandState;

/// The start of the URI a prompt's cells carry; the prompt's number follows.
const STAMP: &str = "\0vr-ide-command:";

/// Longest mark sequence looked at, from its `ESC`; a longer one is left to the emulator.
const MAX_MARK: usize = 128;

/// Commands kept per terminal, newest last; past it the oldest is dropped.
pub(crate) const MAX_RECORDS: usize = 8192;

/// One mark sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    PromptStart,
    CommandStart,
    Executed,
    /// `D`, with its exit code when it had a valid one.
    Finished(Option<i32>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// `bytes[start..end]` is an OSC 133 sequence: `mark` when vr-ide uses it, `None` for one
    /// it drops (another letter, such as VS Code's property reports).
    Mark {
        start: usize,
        end: usize,
        mark: Option<Mark>,
    },
    /// `bytes[start..]` may be the beginning of one; hold it until more output comes.
    Partial(usize),
    None,
}

impl Found {
    /// Where the sequence (or the held tail) starts.
    pub(crate) fn start(&self) -> Option<usize> {
        match self {
            Found::Mark { start, .. } | Found::Partial(start) => Some(*start),
            Found::None => None,
        }
    }
}

/// The first OSC 133 sequence in `bytes` (`ESC ] 133 ; X [; params] BEL` or `… ESC \`).
pub(crate) fn find_mark(bytes: &[u8]) -> Found {
    const HEAD: &[u8] = b"\x1b]133;";
    let mut from = 0;
    while let Some(i) = bytes[from..]
        .iter()
        .position(|&b| b == 0x1b)
        .map(|i| from + i)
    {
        from = i + 1;
        let rest = &bytes[i..];
        let head = rest.len().min(HEAD.len());
        if rest[..head] != HEAD[..head] {
            continue;
        }
        if rest.len() < HEAD.len() {
            return Found::Partial(i);
        }
        let body = &rest[HEAD.len()..];
        let mut end = None;
        let mut cut = false;
        for (k, &b) in body.iter().enumerate().take(MAX_MARK) {
            match b {
                0x07 => {
                    end = Some((k, k + 1));
                    break;
                }
                0x1b => {
                    match body.get(k + 1) {
                        Some(b'\\') => end = Some((k, k + 2)),
                        // `ESC` that ends the buffer may be the start of `ESC \`.
                        None => return Found::Partial(i),
                        // Another sequence starts: this one was cut off.
                        Some(_) => cut = true,
                    }
                    break;
                }
                _ => {}
            }
        }
        match end {
            Some((len, total)) => {
                return Found::Mark {
                    start: i,
                    end: i + HEAD.len() + total,
                    mark: parse(&body[..len]),
                };
            }
            None if !cut && body.len() < MAX_MARK => return Found::Partial(i),
            None => {}
        }
    }
    Found::None
}

/// The mark a sequence's body (between `133;` and its terminator) stands for.
fn parse(body: &[u8]) -> Option<Mark> {
    let (letter, params) = match body.split_first()? {
        (l, [] | [b';', ..]) => (*l, body.get(2..).unwrap_or(&[])),
        _ => return None,
    };
    Some(match letter {
        b'A' => Mark::PromptStart,
        b'B' => Mark::CommandStart,
        b'C' => Mark::Executed,
        b'D' => {
            let code = params.split(|&b| b == b';').next().unwrap_or(&[]);
            Mark::Finished(
                std::str::from_utf8(code)
                    .ok()
                    .and_then(|s| s.parse::<i32>().ok()),
            )
        }
        _ => return None,
    })
}

/// One prompt and the command run from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Record {
    seq: u64,
    ran: bool,
    exit: Option<i32>,
    /// `D` came without a code and nothing ran: an empty command line, shown with no mark.
    empty: bool,
    started: Option<Instant>,
    ended: Option<Instant>,
}

/// What a command shows: its state, when it started, how long it ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown {
    pub state: CommandState,
    pub started: Option<Instant>,
    pub took: Option<std::time::Duration>,
    /// A command that ran (or ended with a code): the jumps stop at it.
    pub ran: bool,
}

/// The commands of one terminal, newest last.
#[derive(Debug, Default)]
pub(crate) struct Log {
    next: u64,
    /// The prompt the next `C` / `D` belongs to.
    current: Option<u64>,
    /// Written cells carry the current prompt's number.
    stamping: bool,
    records: VecDeque<Record>,
}

impl Log {
    /// What command `seq` shows; `None` for an empty one or one past the cap.
    pub(crate) fn shown(&self, seq: u64) -> Option<Shown> {
        let first = self.records.front()?.seq;
        let r = self
            .records
            .get(usize::try_from(seq.checked_sub(first)?).ok()?)?;
        if r.empty {
            return None;
        }
        let state = match (r.exit, r.ran, r.ended) {
            (Some(0), ..) => CommandState::Success,
            (Some(code), ..) => CommandState::Failed(code),
            (None, true, None) => CommandState::Running,
            _ => CommandState::Pending,
        };
        let took = match (r.started, r.ended) {
            (Some(s), Some(e)) => Some(e.saturating_duration_since(s)),
            _ => None,
        };
        Some(Shown {
            state,
            started: r.started,
            took,
            ran: r.ran || r.exit.is_some(),
        })
    }

    fn current_mut(&mut self) -> Option<&mut Record> {
        let seq = self.current?;
        self.records.back_mut().filter(|r| r.seq == seq)
    }
}

/// Applies `mark` to the emulator and the log (on the reader, under the emulator lock).
/// A prompt lasts from its `A` until its command's `D`, as in VS Code's
/// `CommandDetectionCapability` (`handlePromptStart` moves the start of the current command;
/// only `handleCommandFinished` begins a new one): an `A` with no `B` since the last `A` (a PS1
/// wrapped twice, such as a venv's `(venv) $PS1` on top of the marked one) goes on stamping the
/// same prompt; an `A` after a prompt that never ran a command (readline drawing it again below
/// a completion list) starts a new one and leaves the old one without a mark.
pub(crate) fn apply<T: EventListener>(term: &mut Term<T>, log: &mut Log, mark: Mark, now: Instant) {
    if mark == Mark::PromptStart && log.stamping {
        return;
    }
    if log.stamping {
        term.set_hyperlink(None);
        log.stamping = false;
    }
    match mark {
        Mark::PromptStart => {
            if let Some(old) = log.current_mut()
                && !old.ran
            {
                old.empty = true;
            }
            let seq = log.next;
            log.next += 1;
            if log.records.len() >= MAX_RECORDS {
                log.records.pop_front();
            }
            log.records.push_back(Record {
                seq,
                ran: false,
                exit: None,
                empty: false,
                started: None,
                ended: None,
            });
            log.current = Some(seq);
            let uri = format!("{STAMP}{seq}");
            term.set_hyperlink(Some(Hyperlink {
                id: Some(uri.clone()),
                uri,
            }));
            log.stamping = true;
        }
        Mark::CommandStart => {}
        Mark::Executed => {
            if let Some(r) = log.current_mut() {
                r.ran = true;
                r.started = Some(now);
            }
        }
        Mark::Finished(code) => {
            if let Some(r) = log.current_mut() {
                r.ended = Some(now);
                r.exit = code;
                r.empty = code.is_none() && !r.ran;
            }
            log.current = None;
        }
    }
}

/// The prompt number `uri` stamps, when it is a stamp.
pub(crate) fn stamp_seq(uri: &str) -> Option<u64> {
    uri.strip_prefix(STAMP)?.parse().ok()
}

/// A hyperlink URI that is a prompt stamp, never a program's link.
pub(crate) fn is_stamp(uri: &str) -> bool {
    uri.starts_with(STAMP)
}

/// The prompt number of the first stamped cell in `cells` (one row).
pub(crate) fn row_seq<'a>(cells: impl IntoIterator<Item = &'a TermCell>) -> Option<u64> {
    cells
        .into_iter()
        .find_map(|c| c.hyperlink().and_then(|h| stamp_seq(h.uri())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(bytes: &[u8]) -> Found {
        find_mark(bytes)
    }

    #[test]
    fn each_mark_is_found_with_either_terminator() {
        let cases: [(&[u8], Mark); 6] = [
            (b"\x1b]133;A\x07", Mark::PromptStart),
            (b"\x1b]133;B\x1b\\", Mark::CommandStart),
            (b"\x1b]133;C\x07", Mark::Executed),
            (b"\x1b]133;D;0\x07", Mark::Finished(Some(0))),
            (b"\x1b]133;D;127\x1b\\", Mark::Finished(Some(127))),
            (b"\x1b]133;D\x07", Mark::Finished(None)),
        ];
        for (bytes, want) in cases {
            let text = [b"ab", bytes, b"cd"].concat();
            assert_eq!(
                mark(&text),
                Found::Mark {
                    start: 2,
                    end: 2 + bytes.len(),
                    mark: Some(want)
                },
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn options_after_the_letter_are_accepted_and_negative_codes_kept() {
        assert_eq!(
            parse(b"A;k=s;aid=12"),
            Some(Mark::PromptStart),
            "FinalTerm options"
        );
        assert_eq!(parse(b"D;-1"), Some(Mark::Finished(Some(-1))));
        assert_eq!(parse(b"D;2;aid=4"), Some(Mark::Finished(Some(2))));
    }

    #[test]
    fn malformed_marks_are_dropped_or_left_to_the_emulator() {
        // A bad exit code: the command ends with no code.
        assert_eq!(parse(b"D;abc"), Some(Mark::Finished(None)));
        assert_eq!(parse(b"D;99999999999"), Some(Mark::Finished(None)));
        // Unknown letters, a letter run on, nothing at all: cut out but unused.
        for body in [&b"E;ls"[..], b"P;Cwd=/", b"AB", b""] {
            assert_eq!(parse(body), None, "{body:?}");
        }
        assert!(matches!(
            mark(b"\x1b]133;Zjunk\x07"),
            Found::Mark { mark: None, .. }
        ));
        // Other OSC numbers and look-alikes are not marks.
        for bytes in [
            &b"\x1b]1337;A\x07"[..],
            b"\x1b]13;A\x07",
            b"\x1b]0;title\x07",
        ] {
            assert_eq!(mark(bytes), Found::None, "{bytes:?}");
        }
        // Cut off by another sequence before its terminator: no mark, and the scan goes on.
        assert_eq!(
            mark(b"\x1b]133;A\x1b[0m\x1b]133;B\x07"),
            Found::Mark {
                start: 11,
                end: 19,
                mark: Some(Mark::CommandStart)
            }
        );
        // Longer than any mark without a terminator: left to the emulator.
        let long = [&b"\x1b]133;D;"[..], &[b'1'; 200]].concat();
        assert_eq!(mark(&long), Found::None);
    }

    #[test]
    fn a_mark_split_across_reads_is_held_until_it_completes() {
        let whole = b"x\x1b]133;D;1\x1b\\";
        for cut in 2..whole.len() {
            assert_eq!(mark(&whole[..cut]), Found::Partial(1), "cut at {cut}");
        }
        assert_eq!(mark(b"\x1b"), Found::Partial(0));
        assert!(matches!(mark(whole), Found::Mark { start: 1, .. }));
    }

    fn log_after(marks: &[Mark]) -> Log {
        use alacritty_terminal::term::Config;
        let mut term = Term::new(
            Config::default(),
            &crate::terminal::test_size(10, 3),
            alacritty_terminal::event::VoidListener,
        );
        let mut log = Log::default();
        let t0 = Instant::now();
        for (k, m) in marks.iter().enumerate() {
            apply(
                &mut term,
                &mut log,
                *m,
                t0 + std::time::Duration::from_secs(k as u64),
            );
        }
        log
    }

    #[test]
    fn a_full_cycle_ends_in_success_or_failure_with_the_code_and_the_time() {
        use Mark::*;
        let ok = log_after(&[PromptStart, CommandStart, Executed, Finished(Some(0))]);
        let s = ok.shown(0).unwrap();
        assert_eq!(s.state, CommandState::Success);
        assert_eq!(s.took, Some(std::time::Duration::from_secs(1)));
        assert!(s.ran);
        let bad = log_after(&[PromptStart, CommandStart, Executed, Finished(Some(2))]);
        assert_eq!(bad.shown(0).unwrap().state, CommandState::Failed(2));
        let running = log_after(&[PromptStart, CommandStart, Executed]);
        assert_eq!(running.shown(0).unwrap().state, CommandState::Running);
        let prompt = log_after(&[PromptStart, CommandStart]);
        let p = prompt.shown(0).unwrap();
        assert_eq!((p.state, p.ran), (CommandState::Pending, false));
    }

    #[test]
    fn an_empty_command_line_shows_no_mark() {
        use Mark::*;
        let log = log_after(&[PromptStart, CommandStart, Finished(None), PromptStart]);
        assert_eq!(log.shown(0), None);
        assert!(log.shown(1).is_some());
    }

    #[test]
    fn a_missing_d_leaves_the_command_running_and_the_next_prompt_starts_its_own() {
        use Mark::*;
        // No D after C: the next A starts a new command; the new one's D never ends the old one.
        let log = log_after(&[
            PromptStart,
            Executed,
            PromptStart,
            Executed,
            Finished(Some(1)),
        ]);
        assert_eq!(log.shown(0).unwrap().state, CommandState::Running);
        assert_eq!(log.shown(1).unwrap().state, CommandState::Failed(1));
    }

    #[test]
    fn an_a_inside_a_prompt_is_the_same_prompt() {
        use Mark::*;
        // A PS1 wrapped twice (a venv's `(venv) $PS1` on top of the marked one): one command.
        for marks in [
            &[
                PromptStart,
                PromptStart,
                CommandStart,
                Executed,
                Finished(Some(0)),
            ][..],
            &[
                PromptStart,
                PromptStart,
                CommandStart,
                CommandStart,
                Executed,
                Finished(Some(0)),
            ],
        ] {
            let log = log_after(marks);
            assert_eq!(
                log.shown(0).unwrap().state,
                CommandState::Success,
                "{marks:?}"
            );
            assert_eq!(log.shown(1), None, "{marks:?}");
            assert_eq!(log.records.len(), 1, "{marks:?}");
        }
    }

    #[test]
    fn a_prompt_drawn_again_leaves_no_mark_on_the_old_one() {
        use Mark::*;
        // readline draws the prompt again below a completion list: the old one never ran.
        let log = log_after(&[
            PromptStart,
            CommandStart,
            PromptStart,
            CommandStart,
            Executed,
            Finished(Some(0)),
        ]);
        assert_eq!(log.shown(0), None, "the old prompt shows no mark");
        assert_eq!(log.shown(1).unwrap().state, CommandState::Success);
    }

    #[test]
    fn stray_marks_change_only_the_newest_prompt() {
        use Mark::*;
        // C and D with no prompt, or a second D: nothing to change.
        let log = log_after(&[Executed, Finished(Some(3))]);
        assert_eq!(log.shown(0), None);
        let log = log_after(&[PromptStart, Executed, Finished(Some(0)), Finished(Some(9))]);
        assert_eq!(log.shown(0).unwrap().state, CommandState::Success);
    }

    #[test]
    fn the_log_keeps_at_most_its_cap() {
        let marks: Vec<Mark> = (0..MAX_RECORDS + 5)
            .flat_map(|_| [Mark::PromptStart, Mark::Executed])
            .collect();
        let log = log_after(&marks);
        assert_eq!(log.records.len(), MAX_RECORDS);
        assert_eq!(log.shown(4), None, "the oldest went first");
        assert!(log.shown(5).is_some());
    }

    #[test]
    fn stamps_are_told_from_program_links() {
        assert_eq!(stamp_seq("\0vr-ide-command:42"), Some(42));
        assert!(is_stamp("\0vr-ide-command:x"));
        assert!(!is_stamp("vr-ide-command:42"), "a program cannot send NUL");
        assert_eq!(stamp_seq("https://example.com"), None);
    }
}
