//! MCP wire protocol for the team tools: JSON-RPC 2.0 over newline-delimited JSON (the MCP
//! stdio transport), the 1 MiB frame cap (SEC-O4) and the per-tool argument check (SEC-O5).
//!
//! Only what the team channel needs: `initialize`, `ping`, `tools/list`, `tools/call`;
//! notifications and responses from the client are read and ignored. No batches (MCP
//! 2025-06-18 dropped them). Transport and authentication live in [`super::mcp`].

use std::io::{self, BufRead, Write};

use serde_json::{Map, Value, json};

/// The largest frame read or written, newline excluded (SEC-O4).
pub const MAX_FRAME: usize = 1 << 20;

/// Protocol revisions this server speaks, newest first; `initialize` answers with the client's
/// revision when it is listed, else the newest.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// The server name in `initialize` (also the `--mcp-config` server key, plan "Control channel").
pub const SERVER_NAME: &str = "vr-ide-team";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;

/// Deepest schema nesting [`validate`] follows; the team schemas are two levels deep.
const SCHEMA_DEPTH: usize = 16;

#[derive(Debug)]
pub enum FrameError {
    /// The frame passed [`MAX_FRAME`]; the rest of the stream cannot be resynchronised.
    TooLarge,
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::TooLarge => write!(f, "frame exceeds {MAX_FRAME} bytes"),
            FrameError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// One frame without its line end; `None` at a clean end of stream. Never buffers more than
/// [`MAX_FRAME`] + one read chunk, whatever the peer sends.
pub fn read_frame<R: BufRead>(r: &mut R) -> Result<Option<Vec<u8>>, FrameError> {
    let mut frame = Vec::new();
    loop {
        let chunk = match r.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(FrameError::Io(e)),
        };
        if chunk.is_empty() {
            // End of stream: a last line without a newline still counts.
            return Ok((!frame.is_empty()).then_some(frame));
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(at) => (at, true),
            None => (chunk.len(), false),
        };
        if frame.len() + take > MAX_FRAME {
            return Err(FrameError::TooLarge);
        }
        frame.extend_from_slice(&chunk[..take]);
        r.consume(if done { take + 1 } else { take });
        if done {
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            if frame.iter().all(u8::is_ascii_whitespace) {
                frame.clear();
                continue;
            }
            return Ok(Some(frame));
        }
    }
}

/// Writes `msg` as one compact line (serde_json escapes every newline inside strings). A
/// message over [`MAX_FRAME`] is replaced by an internal-error response for the same id.
pub fn write_frame<W: Write>(w: &mut W, msg: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(msg).map_err(io::Error::other)?;
    if bytes.len() > MAX_FRAME {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        bytes = serde_json::to_vec(&error(id, INTERNAL_ERROR, "response exceeds 1 MiB"))
            .map_err(io::Error::other)?;
    }
    bytes.push(b'\n');
    w.write_all(&bytes)?;
    w.flush()
}

/// A JSON-RPC error response.
pub fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// A JSON-RPC success response.
pub fn success(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// One parsed client message.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
    },
    /// A response to a server request; this server sends none, so it is dropped.
    Response,
}

/// Parses one frame; a malformed one comes back as the error response to send.
pub fn parse(frame: &[u8]) -> Result<Incoming, Value> {
    let v: Value = serde_json::from_slice(frame)
        .map_err(|_| error(Value::Null, PARSE_ERROR, "parse error"))?;
    let Value::Object(mut m) = v else {
        return Err(error(
            Value::Null,
            INVALID_REQUEST,
            "expected one JSON-RPC object",
        ));
    };
    let id = m.remove("id");
    let id_ok = |id: &Value| id.is_string() || id.is_i64() || id.is_u64();
    if m.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        let id = id.filter(id_ok).unwrap_or(Value::Null);
        return Err(error(id, INVALID_REQUEST, "jsonrpc must be \"2.0\""));
    }
    let Some(method) = m.get("method").and_then(Value::as_str).map(str::to_string) else {
        if m.contains_key("result") || m.contains_key("error") {
            return Ok(Incoming::Response);
        }
        let id = id.filter(id_ok).unwrap_or(Value::Null);
        return Err(error(id, INVALID_REQUEST, "method missing"));
    };
    let params = m.remove("params").unwrap_or(Value::Null);
    match id {
        None => Ok(Incoming::Notification { method }),
        Some(id) if id_ok(&id) => Ok(Incoming::Request { id, method, params }),
        Some(_) => Err(error(
            Value::Null,
            INVALID_REQUEST,
            "id must be a string or integer",
        )),
    }
}

/// A tool as `tools/list` shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// A JSON Schema object; [`validate`] checks calls against it.
    pub input_schema: Value,
}

impl ToolSpec {
    fn to_json(&self) -> Value {
        json!({"name": self.name, "description": self.description, "inputSchema": self.input_schema})
    }
}

/// What a tool call returns: text for the model, optionally structured content too.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub text: String,
    pub is_error: bool,
    pub structured: Option<Value>,
}

impl ToolResult {
    pub fn ok(text: impl Into<String>) -> ToolResult {
        ToolResult {
            text: text.into(),
            is_error: false,
            structured: None,
        }
    }

    pub fn err(text: impl Into<String>) -> ToolResult {
        ToolResult {
            text: text.into(),
            is_error: true,
            structured: None,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v =
            json!({"content": [{"type": "text", "text": self.text}], "isError": self.is_error});
        if let Some(s) = &self.structured {
            v["structuredContent"] = s.clone();
        }
        v
    }
}

/// A protocol-level refusal of a call (unknown tool, bad arguments), as opposed to a tool that
/// ran and failed ([`ToolResult::err`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub fn invalid_params(message: impl Into<String>) -> RpcError {
        RpcError {
            code: INVALID_PARAMS,
            message: message.into(),
        }
    }
}

/// The tools one session may see and call; [`super::mcp`] implements it per connection.
pub trait Handler {
    fn tools(&self) -> Vec<ToolSpec>;
    fn call(&self, name: &str, args: Value) -> Result<ToolResult, RpcError>;
}

/// Per-connection protocol state.
#[derive(Debug, Default)]
pub struct Session {
    initialized: bool,
}

impl Session {
    /// The response to `msg`, if it needs one.
    pub fn handle(&mut self, msg: Incoming, h: &dyn Handler) -> Option<Value> {
        let Incoming::Request { id, method, params } = msg else {
            return None;
        };
        let reply = match method.as_str() {
            "initialize" => {
                self.initialized = true;
                Ok(initialize_result(&params))
            }
            "ping" => Ok(json!({})),
            "tools/list" | "tools/call" if !self.initialized => Err(RpcError {
                code: INVALID_REQUEST,
                message: "initialize first".into(),
            }),
            "tools/list" => {
                Ok(json!({"tools": h.tools().iter().map(ToolSpec::to_json).collect::<Vec<_>>()}))
            }
            "tools/call" => call(&params, h).map(|r| r.to_json()),
            _ => Err(RpcError {
                code: METHOD_NOT_FOUND,
                message: format!("method not found: {}", clip(&method)),
            }),
        };
        Some(match reply {
            Ok(result) => success(id, result),
            Err(e) => error(id, e.code, &e.message),
        })
    }
}

fn initialize_result(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|v| Some(**v) == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
    })
}

fn call(params: &Value, h: &dyn Handler) -> Result<ToolResult, RpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("tools/call needs a string name"))?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(a @ Value::Object(_)) => a.clone(),
        Some(_) => return Err(RpcError::invalid_params("arguments must be an object")),
    };
    h.call(name, args)
}

/// A name echoed in an error, cut so a hostile method name cannot fill the reply.
pub fn clip(s: &str) -> String {
    s.chars().take(64).collect()
}

/// Checks `value` against the subset of JSON Schema the team tools use: `type`, `properties`,
/// `required`, `additionalProperties: false`, `enum`, `minLength` / `maxLength`, `items`,
/// `maxItems`, `minimum` / `maximum`. Other keywords are ignored. The error names the path.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    check(schema, value, "$", 0)
}

fn check(schema: &Value, v: &Value, at: &str, depth: usize) -> Result<(), String> {
    if depth > SCHEMA_DEPTH {
        return Err(format!("{at}: nested too deeply"));
    }
    let Some(s) = schema.as_object() else {
        return Ok(());
    };
    if let Some(t) = s.get("type").and_then(Value::as_str) {
        let ok = match t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "integer" => v.is_i64() || v.is_u64(),
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            _ => true,
        };
        if !ok {
            return Err(format!("{at}: expected {t}"));
        }
    }
    if let Some(allowed) = s.get("enum").and_then(Value::as_array)
        && !allowed.contains(v)
    {
        return Err(format!("{at}: not one of the allowed values"));
    }
    if let Some(text) = v.as_str() {
        let n = text.chars().count() as u64;
        if s.get("maxLength")
            .and_then(Value::as_u64)
            .is_some_and(|m| n > m)
        {
            return Err(format!("{at}: too long"));
        }
        if s.get("minLength")
            .and_then(Value::as_u64)
            .is_some_and(|m| n < m)
        {
            return Err(format!("{at}: too short"));
        }
    }
    if let Some(n) = v.as_f64() {
        if s.get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|m| n < m)
        {
            return Err(format!("{at}: below the minimum"));
        }
        if s.get("maximum")
            .and_then(Value::as_f64)
            .is_some_and(|m| n > m)
        {
            return Err(format!("{at}: above the maximum"));
        }
    }
    if let Some(items) = v.as_array() {
        if s.get("maxItems")
            .and_then(Value::as_u64)
            .is_some_and(|m| items.len() as u64 > m)
        {
            return Err(format!("{at}: too many items"));
        }
        if let Some(item) = s.get("items") {
            for (i, x) in items.iter().enumerate() {
                check(item, x, &format!("{at}[{i}]"), depth + 1)?;
            }
        }
    }
    if let Some(obj) = v.as_object() {
        let props = s.get("properties").and_then(Value::as_object);
        if let Some(required) = s.get("required").and_then(Value::as_array) {
            for key in required.iter().filter_map(Value::as_str) {
                if !obj.contains_key(key) {
                    return Err(format!("{at}: missing {key}"));
                }
            }
        }
        let closed = s.get("additionalProperties") == Some(&Value::Bool(false));
        for (key, x) in obj {
            match props.and_then(|p| p.get(key)) {
                Some(sub) => check(sub, x, &format!("{at}.{}", clip(key)), depth + 1)?,
                None if closed => return Err(format!("{at}: unknown field {}", clip(key))),
                None => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Echo;
    impl Handler for Echo {
        fn tools(&self) -> Vec<ToolSpec> {
            vec![ToolSpec {
                name: "echo".into(),
                description: "echoes".into(),
                input_schema: json!({"type": "object"}),
            }]
        }
        fn call(&self, name: &str, args: Value) -> Result<ToolResult, RpcError> {
            match name {
                "echo" => Ok(ToolResult::ok(args.to_string())),
                _ => Err(RpcError::invalid_params(format!("unknown tool: {name}"))),
            }
        }
    }

    fn req(id: i64, method: &str, params: Value) -> Incoming {
        Incoming::Request {
            id: json!(id),
            method: method.into(),
            params,
        }
    }

    #[test]
    fn frames_split_on_newlines_and_skip_blank_lines() {
        let mut r = Cursor::new(b"{\"a\":1}\r\n\n  \n{\"b\":2}\n{\"c\":3}".to_vec());
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"{\"a\":1}");
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"{\"b\":2}");
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"{\"c\":3}");
        assert!(read_frame(&mut r).unwrap().is_none());
    }

    #[test]
    fn oversize_frame_is_refused_without_newline_or_with_one() {
        let mut big = vec![b'x'; MAX_FRAME + 1];
        assert!(matches!(
            read_frame(&mut Cursor::new(big.clone())),
            Err(FrameError::TooLarge)
        ));
        big.push(b'\n');
        let mut r = io::BufReader::with_capacity(4096, Cursor::new(big));
        assert!(matches!(read_frame(&mut r), Err(FrameError::TooLarge)));
        let mut exact = vec![b'y'; MAX_FRAME];
        exact.push(b'\n');
        assert_eq!(
            read_frame(&mut Cursor::new(exact)).unwrap().unwrap().len(),
            MAX_FRAME
        );
    }

    #[test]
    fn written_frames_are_one_line_and_oversize_replies_become_errors() {
        let mut out = Vec::new();
        write_frame(&mut out, &json!({"id": 1, "t": "a\nb"})).unwrap();
        assert_eq!(out.iter().filter(|b| **b == b'\n').count(), 1);
        let mut out = Vec::new();
        let huge = success(json!(7), json!({"text": "z".repeat(MAX_FRAME)}));
        write_frame(&mut out, &huge).unwrap();
        let back: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(back["id"], 7);
        assert_eq!(back["error"]["code"], INTERNAL_ERROR);
    }

    #[test]
    fn parse_tells_requests_notifications_and_errors_apart() {
        let r = parse(br#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#).unwrap();
        assert_eq!(
            r,
            Incoming::Request {
                id: json!("a"),
                method: "ping".into(),
                params: Value::Null
            }
        );
        let n = parse(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).unwrap();
        assert_eq!(
            n,
            Incoming::Notification {
                method: "notifications/initialized".into()
            }
        );
        assert_eq!(
            parse(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#).unwrap(),
            Incoming::Response
        );
        assert_eq!(parse(b"{nope").unwrap_err()["error"]["code"], PARSE_ERROR);
        assert_eq!(
            parse(b"[1,2]").unwrap_err()["error"]["code"],
            INVALID_REQUEST
        );
        let e = parse(br#"{"jsonrpc":"1.0","id":3,"method":"x"}"#).unwrap_err();
        assert_eq!(
            (e["id"].clone(), e["error"]["code"].clone()),
            (json!(3), json!(INVALID_REQUEST))
        );
        let e = parse(br#"{"jsonrpc":"2.0","id":{"x":1},"method":"x"}"#).unwrap_err();
        assert_eq!(e["id"], Value::Null);
    }

    #[test]
    fn round_trip_initialize_list_call() {
        let mut s = Session::default();
        let before = s.handle(req(1, "tools/list", Value::Null), &Echo).unwrap();
        assert_eq!(before["error"]["code"], INVALID_REQUEST);
        let init = s
            .handle(
                req(2, "initialize", json!({"protocolVersion": "2025-03-26"})),
                &Echo,
            )
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], SERVER_NAME);
        let future = Session::default()
            .handle(
                req(2, "initialize", json!({"protocolVersion": "2099-01-01"})),
                &Echo,
            )
            .unwrap();
        assert_eq!(future["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
        assert!(
            s.handle(
                Incoming::Notification {
                    method: "notifications/initialized".into()
                },
                &Echo
            )
            .is_none()
        );
        let list = s.handle(req(3, "tools/list", json!({})), &Echo).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "echo");
        assert_eq!(list["result"]["tools"][0]["inputSchema"]["type"], "object");
        let called = s
            .handle(
                req(
                    4,
                    "tools/call",
                    json!({"name": "echo", "arguments": {"k": 1}}),
                ),
                &Echo,
            )
            .unwrap();
        assert_eq!(called["id"], 4);
        assert_eq!(called["result"]["content"][0]["text"], "{\"k\":1}");
        assert_eq!(called["result"]["isError"], false);
        let unknown = s
            .handle(req(5, "tools/call", json!({"name": "nope"})), &Echo)
            .unwrap();
        assert_eq!(unknown["error"]["code"], INVALID_PARAMS);
        let bad = s
            .handle(
                req(6, "tools/call", json!({"name": "echo", "arguments": [1]})),
                &Echo,
            )
            .unwrap();
        assert_eq!(bad["error"]["code"], INVALID_PARAMS);
        let missing = s
            .handle(req(7, "resources/list", Value::Null), &Echo)
            .unwrap();
        assert_eq!(missing["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(
            s.handle(req(8, "ping", Value::Null), &Echo).unwrap()["result"],
            json!({})
        );
    }

    #[test]
    fn schema_subset_checks_types_required_closed_objects_and_bounds() {
        let schema = json!({
            "type": "object",
            "required": ["id"],
            "additionalProperties": false,
            "properties": {
                "id": {"type": "string", "minLength": 1, "maxLength": 16},
                "n": {"type": "integer", "minimum": 0, "maximum": 10},
                "status": {"enum": ["queued", "done"]},
                "files": {"type": "array", "maxItems": 2, "items": {"type": "string"}},
            }
        });
        assert!(validate(&schema, &json!({"id": "P2-6", "n": 3, "files": ["a"]})).is_ok());
        let refused = [
            json!({"n": 1}),
            json!({"id": 5}),
            json!({"id": ""}),
            json!({"id": "x".repeat(17)}),
            json!({"id": "a", "n": 1.5}),
            json!({"id": "a", "n": 11}),
            json!({"id": "a", "status": "running"}),
            json!({"id": "a", "files": ["a", "b", "c"]}),
            json!({"id": "a", "files": [1]}),
            json!({"id": "a", "cmd": "rm -rf /"}),
            json!("not an object"),
        ];
        for v in refused {
            assert!(validate(&schema, &v).is_err(), "{v} passed");
        }
        assert!(
            validate(&schema, &json!({"id": "a", "cmd": 1}))
                .unwrap_err()
                .contains("unknown field cmd")
        );
    }

    #[test]
    fn tool_result_shape() {
        let mut r = ToolResult::err("boom");
        r.structured = Some(json!({"handle": "h1"}));
        let v = r.to_json();
        assert_eq!(v["isError"], true);
        assert_eq!(v["content"][0]["type"], "text");
        assert_eq!(v["structuredContent"]["handle"], "h1");
    }
}
