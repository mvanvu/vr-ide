//! Stream-json parser for worker output (AC-O6, SEC-O6, plan "Workers").
//!
//! A worker is `claude -p --output-format stream-json --verbose`: every stdout line is one JSON
//! object. The shapes come from the installed claude 2.1.332 bundle (read-only string search, no
//! session started; see the P2-12b notes):
//!
//! - `system`/`init`: `session_id`, `cwd`, `model`, `tools`, `permissionMode`,
//!   `claude_code_version`, and `agents`, the agent types this session knows. The init event
//!   names no main-thread agent: the agent check reads `agent` when a later claude adds one, and
//!   otherwise requires the requested `<plugin>:<role>` among `agents`. claude matches `--agent`
//!   against exactly those types, so an agent missing there is the silent fallback to the
//!   default agent that stream-json mode allows (review_P2-12a F1b).
//! - `assistant` / `user`: `message.content` blocks (`text`, `thinking`, `tool_use`,
//!   `tool_result`); an assistant event that is an API error carries `error` (`rate_limit`, ...).
//! - `result`: `subtype` (`success`, `error_during_execution`, `error_max_turns`, ...),
//!   `is_error`, `result`, `num_turns`, `duration_ms`, `total_cost_usd`, `usage`,
//!   `api_error_status`.
//! - `rate_limit_event`: `rate_limit_info.{status, resetsAt, rateLimitType}`; `status` is
//!   `allowed`, `allowed_warning` or `rejected`.
//!
//! Everything else (other `system` subtypes, `stream_event`, `tool_use_summary`, kinds a later
//! claude adds) is kept as opaque data. A line that is not a JSON object, or is longer than
//! [`MAX_LINE`], is an [`Event::Invalid`]; parsing never panics. All text is data: it is kept as
//! written (clipped to [`MAX_TEXT`]) and passes [`display_line`] / [`display_text`] before it
//! is shown or summarised.
//!
//! Usage limits ([`limit_of`]): a `rate_limit_event` with status `rejected` (structured), an
//! assistant API error `rate_limit` whose text is claude's limit message, or an error result
//! whose text is claude's limit message (the `ai/limits.rs` text matcher as the fallback). A
//! model's own text never counts: it is only ever a `text` block or a successful result.

use std::collections::VecDeque;

use serde_json::{Map, Value};

use crate::ai::limits;
use crate::ui::safe_text;

/// The longest line read; the supervisor drops longer ones before they get here.
pub const MAX_LINE: usize = super::worker::MAX_LINE;
/// Bytes kept of one text field.
pub const MAX_TEXT: usize = 64 * 1024;
/// Items kept of one list (content blocks, tools, agents).
pub const MAX_ITEMS: usize = 256;
/// Characters of one event summary.
pub const SUMMARY_CHARS: usize = 200;
/// Summaries a [`Tracker`] keeps.
pub const RECENT: usize = 20;

/// What one feed line of the Agent view shows (P2-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedKind {
    /// Assistant text.
    Text,
    /// A tool call, as one line.
    Tool,
    /// A tool result.
    Result,
    /// An error: an API error, a failed tool result, a failed outcome, an unreadable line.
    Error,
    /// Anything else (init, thinking, rate limit, system, unknown).
    Other,
}

/// One display-safe line of a worker's feed (every text field went through [`display_line`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub kind: FeedKind,
    pub text: String,
}

/// One stream-json line.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Init(Init),
    Assistant(Message),
    User(Message),
    Result(Outcome),
    RateLimit(RateLimit),
    /// A `system` event other than `init`.
    System {
        subtype: String,
        data: Value,
    },
    /// A kind this parser does not know.
    Unknown {
        kind: String,
        data: Value,
    },
    /// Not a JSON object, or over [`MAX_LINE`].
    Invalid(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Init {
    pub session_id: String,
    /// The main-thread agent, when claude names it (2.1.332 does not).
    pub agent: Option<String>,
    /// The agent types the session knows.
    pub agents: Vec<String>,
    pub model: String,
    pub tools: Vec<String>,
    /// The plugins the session loaded, as claude lists them: the monitor may load only the
    /// CLI's own built-ins (P3 M5b, SEC-M1).
    pub plugins: Vec<InitPlugin>,
    pub cwd: String,
    pub permission_mode: String,
    pub version: String,
}

/// One entry of the init event's `plugins` list. A plain string entry has only a name; an
/// entry or list whose shape is unknown is kept as an entry with neither path nor source, so a
/// loaded plugin is never missed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InitPlugin {
    pub name: String,
    /// `"builtin"` for a plugin shipped inside the CLI, else its install folder.
    pub path: Option<String>,
    /// `<name>@<marketplace>`; `<name>@builtin` for a built-in.
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Message {
    pub blocks: Vec<Block>,
    /// An assistant API error (`rate_limit`, `authentication_failed`, ...).
    pub error: Option<String>,
    pub parent_tool_use_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(String),
    Thinking(String),
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        text: String,
        is_error: bool,
    },
    /// Another block type (`redacted_thinking`, `server_tool_use`, ...), by its type.
    Other(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub subtype: String,
    pub is_error: bool,
    pub result: String,
    pub num_turns: u64,
    pub duration_ms: u64,
    pub total_cost_usd: f64,
    pub usage: Usage,
    pub session_id: String,
    pub api_error_status: Option<u64>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RateLimit {
    /// `allowed`, `allowed_warning` or `rejected`.
    pub status: String,
    pub resets_at: Option<i64>,
    /// `five_hour`, `seven_day`, `seven_day_opus`, `seven_day_sonnet`, `overage`, ...
    pub kind: Option<String>,
    pub utilization: Option<f64>,
}

// ---------------------------------------------------------------- parsing

/// `s` cut to at most `max` bytes on a character boundary.
fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| clip(s, MAX_TEXT))
        .unwrap_or_default()
}

fn opt_text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| clip(s, MAX_TEXT))
}

fn count(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .take(MAX_ITEMS)
                .map(|s| clip(s, 256))
                .collect()
        })
        .unwrap_or_default()
}

/// The init event's plugins: `{"name", "path", "source"}` objects or plain strings (name only).
/// No `plugins` field means none. Any other shape, and the entries past [`MAX_ITEMS`], become
/// one entry with neither path nor source, so whoever checks the list fails closed.
fn plugins(v: &Value) -> Vec<InitPlugin> {
    let unknown = |what: &str| InitPlugin {
        name: what.to_owned(),
        path: None,
        source: None,
    };
    let field = |p: &Value, key: &str| p.get(key).and_then(Value::as_str).map(|s| clip(s, 256));
    match v.get("plugins") {
        None => Vec::new(),
        Some(Value::Array(a)) => {
            let mut out: Vec<InitPlugin> = a
                .iter()
                .take(MAX_ITEMS)
                .map(|p| match p.as_str() {
                    Some(name) => unknown(&clip(name, 256)),
                    None => InitPlugin {
                        name: field(p, "name").unwrap_or_default(),
                        path: field(p, "path"),
                        source: field(p, "source"),
                    },
                })
                .collect();
            if a.len() > MAX_ITEMS {
                out.push(unknown(&format!("({} more plugins)", a.len() - MAX_ITEMS)));
            }
            out
        }
        Some(_) => vec![unknown("(plugins is not a list)")],
    }
}

fn usage(v: Option<&Value>) -> Usage {
    let Some(v) = v else {
        return Usage::default();
    };
    Usage {
        input_tokens: count(v, "input_tokens"),
        output_tokens: count(v, "output_tokens"),
        cache_creation_input_tokens: count(v, "cache_creation_input_tokens"),
        cache_read_input_tokens: count(v, "cache_read_input_tokens"),
    }
}

/// The text of a tool result: a string, or the `text` of its text blocks.
fn result_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => clip(s, MAX_TEXT),
        Some(Value::Array(a)) => {
            let joined: Vec<&str> = a
                .iter()
                .take(MAX_ITEMS)
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect();
            clip(&joined.join("\n"), MAX_TEXT)
        }
        _ => String::new(),
    }
}

fn block(b: &Value) -> Block {
    let kind = b.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "text" => Block::Text(text(b, "text")),
        "thinking" => Block::Thinking(text(b, "thinking")),
        "tool_use" => Block::ToolUse {
            id: clip(&text(b, "id"), 128),
            name: clip(&text(b, "name"), 256),
            input: b.get("input").cloned().unwrap_or(Value::Null),
        },
        "tool_result" => Block::ToolResult {
            tool_use_id: clip(&text(b, "tool_use_id"), 128),
            text: result_text(b.get("content")),
            is_error: b.get("is_error").and_then(Value::as_bool).unwrap_or(false),
        },
        other => Block::Other(clip(other, 64)),
    }
}

fn message(o: &Map<String, Value>) -> Message {
    let v = Value::Object(o.clone());
    let content = v.get("message").and_then(|m| m.get("content"));
    let blocks = match content {
        Some(Value::String(s)) => vec![Block::Text(clip(s, MAX_TEXT))],
        Some(Value::Array(a)) => a.iter().take(MAX_ITEMS).map(block).collect(),
        _ => Vec::new(),
    };
    Message {
        blocks,
        error: opt_text(&v, "error").map(|e| clip(&e, 64)),
        parent_tool_use_id: opt_text(&v, "parent_tool_use_id").map(|e| clip(&e, 128)),
    }
}

fn init(v: &Value) -> Init {
    Init {
        session_id: clip(&text(v, "session_id"), 64),
        agent: opt_text(v, "agent").map(|a| clip(&a, 256)),
        agents: strings(v, "agents"),
        model: clip(&text(v, "model"), 128),
        tools: strings(v, "tools"),
        plugins: plugins(v),
        cwd: clip(&text(v, "cwd"), 4096),
        permission_mode: clip(&text(v, "permissionMode"), 64),
        version: clip(&text(v, "claude_code_version"), 64),
    }
}

fn outcome(v: &Value) -> Outcome {
    Outcome {
        subtype: clip(&text(v, "subtype"), 64),
        is_error: v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
        result: text(v, "result"),
        num_turns: count(v, "num_turns"),
        duration_ms: count(v, "duration_ms"),
        total_cost_usd: v
            .get("total_cost_usd")
            .and_then(Value::as_f64)
            .filter(|c| c.is_finite() && *c >= 0.0)
            .unwrap_or(0.0),
        usage: usage(v.get("usage")),
        session_id: clip(&text(v, "session_id"), 64),
        api_error_status: v.get("api_error_status").and_then(Value::as_u64),
        errors: strings(v, "errors"),
    }
}

fn rate_limit(v: &Value) -> RateLimit {
    let info = v.get("rate_limit_info").cloned().unwrap_or(Value::Null);
    RateLimit {
        status: clip(&text(&info, "status"), 32),
        resets_at: info.get("resetsAt").and_then(Value::as_i64),
        kind: opt_text(&info, "rateLimitType").map(|k| clip(&k, 64)),
        utilization: info
            .get("utilization")
            .and_then(Value::as_f64)
            .filter(|u| u.is_finite()),
    }
}

/// Parses one stdout line of a worker.
pub fn parse_line(line: &str) -> Event {
    if line.len() > MAX_LINE {
        return Event::Invalid(format!("a line of {} bytes (over {MAX_LINE})", line.len()));
    }
    let v: Value = match serde_json::from_str(line.trim()) {
        Ok(v) => v,
        Err(e) => return Event::Invalid(format!("not JSON: {e}")),
    };
    let Value::Object(o) = &v else {
        return Event::Invalid("not a JSON object".into());
    };
    let Some(kind) = o.get("type").and_then(Value::as_str) else {
        return Event::Invalid("no type".into());
    };
    match kind {
        "system" => {
            let subtype = text(&v, "subtype");
            if subtype == "init" {
                Event::Init(init(&v))
            } else {
                Event::System {
                    subtype: clip(&subtype, 64),
                    data: v,
                }
            }
        }
        "assistant" => Event::Assistant(message(o)),
        "user" => Event::User(message(o)),
        "result" => Event::Result(outcome(&v)),
        "rate_limit_event" => Event::RateLimit(rate_limit(&v)),
        other => Event::Unknown {
            kind: clip(other, 64),
            data: v,
        },
    }
}

// ---------------------------------------------------------------- display

/// One line for display: newlines and tabs become blanks, every other control, C1 and
/// direction-changing character becomes a visible placeholder (`ui/safe_text.rs`), at most
/// `max` characters.
pub fn display_line(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = safe_text::sanitize(&flat);
    let mut out: String = safe.chars().take(max).collect();
    if safe.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

/// Text for display keeping its lines: each line as [`display_line`] would show it (CR, ESC,
/// C1 and BIDI made visible), at most the last `max` bytes.
pub fn display_text(s: &str, max: usize) -> String {
    let joined: Vec<String> = s
        .split('\n')
        .map(|l| safe_text::sanitize(l.strip_suffix('\r').unwrap_or(l)))
        .collect();
    let all = joined.join("\n");
    if all.len() <= max {
        return all;
    }
    let mut start = all.len() - max;
    while !all.is_char_boundary(start) {
        start += 1;
    }
    all[start..].to_owned()
}

fn first_text(m: &Message) -> String {
    m.blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Event {
    /// The feed lines of this event, display-safe, at most [`SUMMARY_CHARS`] characters each.
    pub fn feed(&self) -> Vec<Feed> {
        let line = |kind, s: String| Feed {
            kind,
            text: display_line(&s, SUMMARY_CHARS),
        };
        let mut out = Vec::new();
        match self {
            Event::Init(i) => out.push(line(FeedKind::Other, format!("init {}", i.model))),
            Event::Assistant(m) | Event::User(m) => {
                if let Some(e) = &m.error {
                    out.push(line(FeedKind::Error, format!("error {e}")));
                }
                for b in &m.blocks {
                    match b {
                        Block::Text(t) => out.push(line(FeedKind::Text, t.clone())),
                        Block::Thinking(_) => out.push(line(FeedKind::Other, "(thinking)".into())),
                        Block::ToolUse { name, input, .. } => {
                            let input = clip(&input.to_string(), 256);
                            out.push(line(FeedKind::Tool, format!("{name} {input}")));
                        }
                        Block::ToolResult { text, is_error, .. } => {
                            let kind = if *is_error {
                                FeedKind::Error
                            } else {
                                FeedKind::Result
                            };
                            out.push(line(kind, clip(text, 256)));
                        }
                        Block::Other(k) => out.push(line(FeedKind::Other, format!("({k})"))),
                    }
                }
            }
            Event::Result(o) => {
                let kind = if o.is_error {
                    FeedKind::Error
                } else {
                    FeedKind::Result
                };
                out.push(line(
                    kind,
                    format!("{}: {}", o.subtype, clip(&o.result, 256)),
                ));
            }
            Event::RateLimit(r) => {
                out.push(line(FeedKind::Other, format!("rate limit {}", r.status)))
            }
            Event::System { subtype, .. } => {
                out.push(line(FeedKind::Other, format!("system {subtype}")))
            }
            Event::Unknown { kind, .. } => out.push(line(FeedKind::Other, format!("event {kind}"))),
            Event::Invalid(why) => {
                out.push(line(FeedKind::Error, format!("unreadable line: {why}")))
            }
        }
        out
    }

    /// One display-safe line of at most [`SUMMARY_CHARS`] characters.
    pub fn summary(&self) -> String {
        let s = match self {
            Event::Init(i) => format!(
                "init: session {} model {} ({} tools)",
                i.session_id,
                i.model,
                i.tools.len()
            ),
            Event::Assistant(m) => {
                let mut parts = Vec::new();
                if let Some(e) = &m.error {
                    parts.push(format!("error {e}:"));
                }
                for b in &m.blocks {
                    match b {
                        Block::Text(t) => parts.push(t.clone()),
                        Block::Thinking(_) => parts.push("(thinking)".into()),
                        Block::ToolUse { name, input, .. } => {
                            let input = clip(&input.to_string(), 512);
                            parts.push(format!("tool {name} {input}"));
                        }
                        Block::ToolResult { .. } => {}
                        Block::Other(k) => parts.push(format!("({k})")),
                    }
                }
                format!("assistant: {}", parts.join(" "))
            }
            Event::User(m) => {
                let parts: Vec<String> = m
                    .blocks
                    .iter()
                    .map(|b| match b {
                        Block::ToolResult { text, is_error, .. } => format!(
                            "tool result{}: {}",
                            if *is_error { " (error)" } else { "" },
                            clip(text, 1024)
                        ),
                        Block::Text(t) => clip(t, 1024),
                        _ => String::new(),
                    })
                    .collect();
                format!("user: {}", parts.join(" "))
            }
            Event::Result(o) => format!(
                "result {}{}: {} ({} turns, ${:.4})",
                o.subtype,
                if o.is_error { " (error)" } else { "" },
                clip(&o.result, 1024),
                o.num_turns,
                o.total_cost_usd
            ),
            Event::RateLimit(r) => format!(
                "rate limit {} {}{}",
                r.status,
                r.kind.as_deref().unwrap_or("-"),
                r.resets_at
                    .map(|t| format!(" resets at {t}"))
                    .unwrap_or_default()
            ),
            Event::System { subtype, .. } => format!("system {subtype}"),
            Event::Unknown { kind, .. } => format!("event {kind}"),
            Event::Invalid(why) => format!("unreadable line: {why}"),
        };
        display_line(&s, SUMMARY_CHARS)
    }
}

// ---------------------------------------------------------------- usage limits

/// Where a limit was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitSource {
    /// `rate_limit_event` with status `rejected`.
    RateLimitEvent,
    /// An assistant API error `rate_limit` carrying claude's limit message.
    AssistantError,
    /// An error result carrying claude's limit message (text matcher fallback).
    ResultText,
}

impl LimitSource {
    pub fn name(self) -> &'static str {
        match self {
            LimitSource::RateLimitEvent => "rate_limit_event",
            LimitSource::AssistantError => "assistant_error",
            LimitSource::ResultText => "result_text",
        }
    }
}

/// A worker's account hit a usage limit: the account switch (P2-14) pauses scheduling and
/// resumes the worker by session id on the next account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitSignal {
    pub source: LimitSource,
    /// Unix seconds, when known.
    pub resets_at: Option<i64>,
    /// Not a 5-hour/weekly window (a model's own limit, overage, a spend cap).
    pub sticky: bool,
    /// `rateLimitType` of a structured event.
    pub kind: Option<String>,
}

/// claude's limit message as the last non-empty line of `text`, by the `ai/limits.rs` matcher.
fn text_limit(text: &str) -> Option<limits::LimitHit> {
    let last = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    limits::limit_hit("claude", last)
}

/// The usage limit an event reports, if any (see the module doc for what counts).
pub fn limit_of(ev: &Event) -> Option<LimitSignal> {
    match ev {
        Event::RateLimit(r) if r.status == "rejected" => Some(LimitSignal {
            source: LimitSource::RateLimitEvent,
            resets_at: r.resets_at,
            sticky: matches!(
                r.kind.as_deref(),
                Some("seven_day_opus" | "seven_day_sonnet" | "overage")
            ),
            kind: r.kind.clone(),
        }),
        Event::Assistant(m) if m.error.as_deref() == Some("rate_limit") => {
            let hit = text_limit(&first_text(m))?;
            Some(LimitSignal {
                source: LimitSource::AssistantError,
                resets_at: hit.resets_at,
                sticky: hit.sticky,
                kind: None,
            })
        }
        Event::Result(o) if o.is_error => {
            let hit = text_limit(&o.result)?;
            Some(LimitSignal {
                source: LimitSource::ResultText,
                resets_at: hit.resets_at,
                sticky: hit.sticky,
                kind: None,
            })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- agent check

/// Whether the session runs as `want` (`<plugin>:<role>`): the init event's `agent` when it
/// names one, otherwise `want` among the agents the session knows (see the module doc).
pub fn check_agent(init: &Init, want: &str) -> Result<(), String> {
    match &init.agent {
        Some(a) if a == want => Ok(()),
        Some(a) => Err(format!(
            "claude runs agent {} instead of {want}",
            display_line(a, 64)
        )),
        None if init.agents.iter().any(|a| a == want) => Ok(()),
        None => Err(format!(
            "claude did not load agent {want} (it would run as its default agent)"
        )),
    }
}

// ---------------------------------------------------------------- tracker

/// What a line changed that the supervisor acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// The session does not run as the requested agent: stop the worker.
    AgentMismatch(String),
    /// The first usage limit of this run.
    Limit(LimitSignal),
    /// A turn ended.
    Result(Outcome),
}

/// The state of one worker run, folded from its lines: bounded whatever the worker prints.
#[derive(Debug, Clone)]
pub struct Tracker {
    want_agent: String,
    pub init: Option<Init>,
    pub outcome: Option<Outcome>,
    pub limit: Option<LimitSignal>,
    pub mismatch: Option<String>,
    pub events: u64,
    pub tool_uses: u64,
    pub invalid: u64,
    recent: VecDeque<String>,
    feed: VecDeque<Feed>,
}

impl Tracker {
    /// A run that must be agent `want_agent` (`<plugin>:<role>`).
    pub fn new(want_agent: &str) -> Tracker {
        Tracker {
            want_agent: want_agent.to_owned(),
            init: None,
            outcome: None,
            limit: None,
            mismatch: None,
            events: 0,
            tool_uses: 0,
            invalid: 0,
            recent: VecDeque::new(),
            feed: VecDeque::new(),
        }
    }

    pub fn push_line(&mut self, line: &str) -> Vec<Signal> {
        self.push(parse_line(line))
    }

    pub fn push(&mut self, ev: Event) -> Vec<Signal> {
        let mut out = Vec::new();
        self.events += 1;
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(ev.summary());
        for f in ev.feed() {
            if self.feed.len() == RECENT {
                self.feed.pop_front();
            }
            self.feed.push_back(f);
        }
        match &ev {
            Event::Init(i) => {
                if let Err(why) = check_agent(i, &self.want_agent)
                    && self.mismatch.is_none()
                {
                    self.mismatch = Some(why.clone());
                    out.push(Signal::AgentMismatch(why));
                }
                self.init = Some(i.clone());
            }
            Event::Assistant(_) | Event::User(_) | Event::Result(_)
                if self.init.is_none() && self.mismatch.is_none() =>
            {
                let why = "the worker answered before its init event; its agent is unknown";
                self.mismatch = Some(why.into());
                out.push(Signal::AgentMismatch(why.into()));
            }
            Event::Invalid(_) => self.invalid += 1,
            _ => {}
        }
        if let Event::Assistant(m) = &ev {
            self.tool_uses += m
                .blocks
                .iter()
                .filter(|b| matches!(b, Block::ToolUse { .. }))
                .count() as u64;
        }
        if self.limit.is_none()
            && let Some(l) = limit_of(&ev)
        {
            self.limit = Some(l.clone());
            out.push(Signal::Limit(l));
        }
        if let Event::Result(o) = ev {
            self.outcome = Some(o.clone());
            out.push(Signal::Result(o));
        }
        out
    }

    /// The last [`RECENT`] typed feed lines, oldest first (display-safe).
    pub fn feed(&self) -> Vec<Feed> {
        self.feed.iter().cloned().collect()
    }

    /// The last [`RECENT`] event summaries, oldest first (display-safe).
    pub fn recent(&self) -> Vec<String> {
        self.recent.iter().cloned().collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    pub(crate) fn fixture_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orch/testdata/streams")
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(fixture_dir().join(name)).unwrap()
    }

    fn events(name: &str) -> Vec<Event> {
        fixture(name).lines().map(parse_line).collect()
    }

    fn run(name: &str) -> (Tracker, Vec<Signal>) {
        let mut t = Tracker::new("ai-dev-team:developer");
        let mut sig = Vec::new();
        for l in fixture(name).lines() {
            sig.extend(t.push_line(l));
        }
        (t, sig)
    }

    #[test]
    fn a_normal_run_gives_init_text_and_a_result() {
        let ev = events("normal.jsonl");
        let Event::Init(i) = &ev[0] else {
            panic!("{:?}", ev[0])
        };
        assert_eq!(i.session_id, "5b0c2f3e-8d41-4c7a-9e2b-1f6a7c3d9e10");
        assert_eq!(i.model, "claude-opus-4-1-20250805");
        assert_eq!(i.permission_mode, "acceptEdits");
        assert_eq!(i.version, "2.1.332");
        assert!(i.agents.contains(&"ai-dev-team:developer".to_owned()));
        assert!(
            i.tools
                .contains(&"mcp__vr-ide-team__report_done".to_owned())
        );
        assert_eq!(i.agent, None);
        let Event::Assistant(m) = &ev[1] else {
            panic!()
        };
        assert!(matches!(&m.blocks[0], Block::Text(t) if t.starts_with("I read the task")));
        let Event::Result(o) = &ev[2] else { panic!() };
        assert_eq!(o.subtype, "success");
        assert!(!o.is_error);
        assert_eq!(o.num_turns, 3);
        assert_eq!(o.duration_ms, 15234);
        assert!((o.total_cost_usd - 0.0421).abs() < 1e-9);
        assert_eq!(
            o.usage,
            Usage {
                input_tokens: 4200,
                output_tokens: 950,
                cache_creation_input_tokens: 1200,
                cache_read_input_tokens: 52000
            }
        );
        let (t, sig) = run("normal.jsonl");
        assert_eq!(sig.len(), 1);
        assert!(matches!(&sig[0], Signal::Result(o) if !o.is_error));
        assert_eq!((t.events, t.tool_uses, t.invalid), (3, 0, 0));
        assert!(t.mismatch.is_none() && t.limit.is_none());
        assert_eq!(t.recent().len(), 3);
    }

    #[test]
    fn tool_use_and_tool_results_are_typed() {
        let ev = events("tool_use.jsonl");
        assert!(matches!(&ev[1], Event::Assistant(m) if matches!(m.blocks[0], Block::Thinking(_))));
        let Event::Assistant(m) = &ev[2] else {
            panic!()
        };
        let Block::ToolUse { id, name, input } = &m.blocks[0] else {
            panic!()
        };
        assert_eq!((id.as_str(), name.as_str()), ("toolu_01ABC", "Bash"));
        assert_eq!(input["command"], "cargo check -p vr-ide");
        let Event::User(u) = &ev[3] else { panic!() };
        assert!(
            matches!(&u.blocks[0], Block::ToolResult { tool_use_id, text, is_error: false }
            if tool_use_id == "toolu_01ABC" && text.contains("Finished"))
        );
        // A block-list tool result is joined from its text blocks.
        let Event::User(u) = &ev[5] else { panic!() };
        assert!(
            matches!(&u.blocks[0], Block::ToolResult { text, is_error: true, .. }
            if text.contains("\"exit\":101"))
        );
        let (t, sig) = run("tool_use.jsonl");
        assert_eq!(t.tool_uses, 2);
        assert_eq!(sig.len(), 1);
        let r = t.recent();
        assert!(r[2].starts_with("assistant: tool Bash {"), "{r:?}");
        assert!(r[5].starts_with("user: tool result (error):"), "{r:?}");
    }

    #[test]
    fn an_error_result_is_an_error_but_not_a_limit() {
        let (t, sig) = run("error_result.jsonl");
        let o = t.outcome.unwrap();
        assert_eq!(o.subtype, "error_during_execution");
        assert!(o.is_error);
        assert_eq!(
            o.errors,
            ["Tool permission request failed: Error: Stream closed"]
        );
        assert!(t.limit.is_none());
        assert_eq!(sig.len(), 1);
    }

    #[test]
    fn a_usage_limit_is_seen_once_from_the_structured_event() {
        let ev = events("usage_limit.jsonl");
        let Event::RateLimit(r) = &ev[1] else {
            panic!()
        };
        assert_eq!(r.status, "rejected");
        assert_eq!(r.resets_at, Some(1764514800));
        assert_eq!(r.kind.as_deref(), Some("five_hour"));
        // Each of the three lines reports it on its own.
        let l = limit_of(&ev[1]).unwrap();
        assert_eq!(l.source, LimitSource::RateLimitEvent);
        assert_eq!((l.resets_at, l.sticky), (Some(1764514800), false));
        assert_eq!(
            limit_of(&ev[2]).unwrap().source,
            LimitSource::AssistantError
        );
        let Event::Result(o) = &ev[3] else { panic!() };
        assert_eq!(o.api_error_status, Some(429));
        assert_eq!(limit_of(&ev[3]).unwrap().source, LimitSource::ResultText);
        // The tracker signals the first only.
        let (t, sig) = run("usage_limit.jsonl");
        let limits: Vec<_> = sig
            .iter()
            .filter_map(|s| match s {
                Signal::Limit(l) => Some(l.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].source, LimitSource::RateLimitEvent);
        assert_eq!(t.limit.unwrap().kind.as_deref(), Some("five_hour"));
    }

    #[test]
    fn a_limit_with_only_claudes_text_is_found_by_the_text_matcher() {
        let (t, sig) = run("usage_limit_text.jsonl");
        let l = t.limit.clone().unwrap();
        assert_eq!(l.source, LimitSource::ResultText);
        assert!(!l.sticky);
        assert!(sig.iter().any(|s| matches!(s, Signal::Limit(_))));
        // A model's own copy of the message is text, or a successful result, or an allowed
        // rate-limit event: none of it counts.
        let (t, _) = run("spoofed_limit.jsonl");
        assert!(t.limit.is_none());
        // A model's limit is sticky; an error that is not claude's message is no limit.
        let sticky = Event::RateLimit(RateLimit {
            status: "rejected".into(),
            kind: Some("seven_day_opus".into()),
            ..RateLimit::default()
        });
        assert!(limit_of(&sticky).unwrap().sticky);
        let other = Event::Result(Outcome {
            is_error: true,
            result: "API Error: 500 internal".into(),
            ..Outcome::default()
        });
        assert!(limit_of(&other).is_none());
        let transient = parse_line(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"API Error: Request rejected (429)"}]},"error":"rate_limit"}"#,
        );
        assert!(limit_of(&transient).is_none());
    }

    #[test]
    fn unknown_and_malformed_lines_are_kept_opaque_and_never_panic() {
        let ev = events("unknown_event.jsonl");
        assert!(
            matches!(&ev[1], Event::System { subtype, data } if subtype == "hook_started" && data["hook_id"] == "h1")
        );
        assert!(
            matches!(&ev[2], Event::Unknown { kind, data } if kind == "stream_event" && data["event"]["delta"]["text"] == "par")
        );
        assert!(matches!(&ev[3], Event::Unknown { kind, .. } if kind == "tool_use_summary"));
        assert!(
            matches!(&ev[4], Event::RateLimit(r) if r.status == "allowed_warning" && r.utilization == Some(0.91))
        );
        assert!(limit_of(&ev[4]).is_none());
        assert!(matches!(&ev[5], Event::Unknown { kind, .. } if kind == "future_kind"));
        assert!(matches!(&ev[6], Event::Invalid(w) if w.starts_with("not JSON")));
        assert!(matches!(&ev[7], Event::Invalid(w) if w == "not a JSON object"));
        assert!(matches!(&ev[8], Event::Invalid(w) if w == "no type"));
        // Wrong field types read as empty, never as a panic.
        assert!(matches!(&ev[9], Event::Assistant(m) if m.blocks.is_empty()));
        let Event::Result(o) = &ev[10] else { panic!() };
        assert!(!o.is_error);
        assert_eq!((o.num_turns, o.total_cost_usd), (0, 0.0));
        let Event::Assistant(m) = &ev[11] else {
            panic!()
        };
        assert_eq!(
            m.blocks[..2],
            [
                Block::Other("redacted_thinking".into()),
                Block::Other("server_tool_use".into())
            ]
        );
        let (t, sig) = run("unknown_event.jsonl");
        assert_eq!(t.invalid, 3);
        assert!(t.mismatch.is_none());
        assert_eq!(sig.len(), 2, "{sig:?}"); // two results, no limit
        // Arbitrary bytes and deep nesting never panic.
        for line in [
            "",
            "{",
            "\u{0}\u{1b}",
            "null",
            "\"x\"",
            &"[".repeat(10_000),
            &format!("{}{}", "{\"a\":".repeat(5000), "1"),
        ] {
            let _ = parse_line(line).summary();
        }
    }

    #[test]
    fn hostile_text_is_kept_as_data_and_every_summary_is_display_safe() {
        let ev = events("hostile.jsonl");
        // Kept as written for the model ...
        let Event::Assistant(m) = &ev[1] else {
            panic!()
        };
        assert!(
            matches!(&m.blocks[0], Block::Text(t) if t.contains("\u{1b}[2J") && t.contains('\r'))
        );
        // ... and made visible for display.
        let (t, sig) = run("hostile.jsonl");
        for s in t.recent() {
            assert!(
                !s.chars().any(safe_text::is_unsafe_char),
                "unsafe char in {s:?}"
            );
            assert!(s.chars().count() <= SUMMARY_CHARS + 1);
        }
        let r = t.recent();
        assert!(r[1].contains("^[[2J"), "{}", r[1]);
        assert!(r[1].contains("<U+009B>") && r[1].contains("<U+202E>"));
        assert!(r[2].contains("Bash^[[31m"));
        assert!(r[3].contains("^@nul"));
        assert!(r[4].contains("system weird^[[5m"));
        assert!(r[5].contains("event kind^[[2J"));
        // A successful result holding the limit text is not a limit.
        assert!(t.limit.is_none());
        assert!(sig.iter().all(|s| !matches!(s, Signal::Limit(_))));
        let shown = display_text(&t.outcome.unwrap().result, 4096);
        assert!(
            !shown
                .chars()
                .any(|c| c != '\n' && safe_text::is_unsafe_char(c))
        );
        assert!(shown.contains("^[]52;c;cGF5bG9hZA==^Gdone"));
        assert_eq!(display_text("a\r\nb\rc", 100), "a\nb^Mc");
        assert_eq!(display_text("éé", 3), "é");
    }

    #[test]
    fn the_agent_check_needs_the_requested_agent() {
        let (t, sig) = run("agent_fallback.jsonl");
        let why = t.mismatch.unwrap();
        assert!(
            why.contains("did not load agent ai-dev-team:developer"),
            "{why}"
        );
        assert!(matches!(&sig[0], Signal::AgentMismatch(_)));
        // Once only, even when init repeats.
        let mut t = Tracker::new("ai-dev-team:developer");
        let line = fixture("agent_fallback.jsonl");
        let first = line.lines().next().unwrap();
        assert_eq!(t.push_line(first).len(), 1);
        assert!(t.push_line(first).is_empty());
        // A later claude naming the agent: that name decides.
        let mut i = Init {
            agents: vec!["ai-dev-team:developer".into()],
            agent: Some("general-purpose".into()),
            ..Init::default()
        };
        assert!(check_agent(&i, "ai-dev-team:developer").is_err());
        i.agent = Some("ai-dev-team:developer".into());
        assert!(check_agent(&i, "ai-dev-team:developer").is_ok());
        // The reviewer is not the developer.
        let (t, _) = {
            let mut t = Tracker::new("ai-dev-team:reviewer");
            let s = t.push_line(first);
            (t, s)
        };
        assert!(t.mismatch.is_some());
        // Output before any init event cannot be checked: refused.
        let mut t = Tracker::new("ai-dev-team:developer");
        let sig = t.push_line(fixture("normal.jsonl").lines().nth(1).unwrap());
        assert!(matches!(&sig[0], Signal::AgentMismatch(w) if w.contains("before its init")));
    }

    pub(crate) fn oversized_stream() -> String {
        let pad = "x".repeat(MAX_LINE + 16);
        fixture("oversized.template.jsonl").replace("@@PAD@@", &pad)
    }

    #[test]
    fn an_oversized_line_is_refused_and_the_rest_still_parses() {
        let text = oversized_stream();
        let ev: Vec<Event> = text.lines().map(parse_line).collect();
        assert!(matches!(&ev[1], Event::Invalid(w) if w.contains("over 1048576")));
        assert!(
            matches!(&ev[2], Event::Assistant(m) if matches!(&m.blocks[0], Block::Text(t) if t == "after the big line"))
        );
        assert!(matches!(&ev[3], Event::Result(_)));
        // A long field under the line cap is clipped to MAX_TEXT on a char boundary.
        let big = format!(
            r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"{}"}}]}}}}"#,
            "é".repeat(MAX_TEXT)
        );
        let Event::Assistant(m) = parse_line(&big) else {
            panic!()
        };
        let Block::Text(t) = &m.blocks[0] else {
            panic!()
        };
        assert!(t.len() <= MAX_TEXT && t.chars().all(|c| c == 'é'));
        // The tracker keeps RECENT summaries whatever the run prints.
        let mut tr = Tracker::new("ai-dev-team:developer");
        for _ in 0..500 {
            tr.push_line(&big);
        }
        assert_eq!(tr.recent().len(), RECENT);
    }
}
