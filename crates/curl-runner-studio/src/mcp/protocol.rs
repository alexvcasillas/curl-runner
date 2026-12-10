//! MCP framing: newline-delimited JSON-RPC 2.0, protocol `2025-06-18`.

use serde_json::{Value, json};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// The versions the server speaks, oldest first: a client asking for one of
/// them gets it back, any other gets the latest.
pub const SUPPORTED_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", PROTOCOL_VERSION];
pub const SERVER_NAME: &str = "curl-runner-studio";

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;

    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

pub const PARSE_ERROR: i64 = RpcError::PARSE_ERROR;
pub const INVALID_REQUEST: i64 = RpcError::INVALID_REQUEST;
pub const METHOD_NOT_FOUND: i64 = RpcError::METHOD_NOT_FOUND;
pub const INVALID_PARAMS: i64 = RpcError::INVALID_PARAMS;

/// A tool advertised through `tools/list`.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

/// Outcome of a tool call.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolResult {
    Ok(Value),
    Error(String),
    /// A PNG, base64-encoded: `ui_screenshot`'s answer.
    #[cfg(any(test, feature = "mcp-controls"))]
    Png(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

/// One parsed client message.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Initialize {
        id: Value,
        client: ClientInfo,
        /// The `protocolVersion` the client asked for; empty when missing.
        protocol: String,
    },
    Initialized,
    ListTools {
        id: Value,
    },
    CallTool {
        id: Value,
        name: String,
        args: Value,
    },
    Cancelled {
        request_id: Value,
    },
    Ping {
        id: Value,
    },
    Invalid {
        id: Option<Value>,
        error: RpcError,
    },
}

fn invalid(id: Option<Value>, code: i64, msg: impl Into<String>) -> Incoming {
    Incoming::Invalid {
        id,
        error: RpcError::new(code, msg),
    }
}

/// Parse one line of input. Never panics.
pub fn parse_line(line: &str) -> Incoming {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return invalid(None, PARSE_ERROR, "parse error");
    };
    let Some(obj) = v.as_object() else {
        return invalid(None, INVALID_REQUEST, "request must be an object");
    };
    let id = obj.get("id").filter(|i| !i.is_null()).cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return invalid(id, INVALID_REQUEST, "missing method");
    };
    let params = obj.get("params");
    // Requests need an id; notifications must not get a response.
    let need_id = |id: Option<Value>| id.ok_or(());
    match method {
        "notifications/initialized" => Incoming::Initialized,
        "notifications/cancelled" => match params.and_then(|p| p.get("requestId")).cloned() {
            Some(request_id) => Incoming::Cancelled { request_id },
            None => invalid(None, INVALID_PARAMS, "missing requestId"),
        },
        "initialize" => {
            let Ok(id) = need_id(id) else {
                return invalid(None, INVALID_REQUEST, "missing id");
            };
            let info = params.and_then(|p| p.get("clientInfo"));
            let field = |k: &str| {
                info.and_then(|i| i.get(k))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Incoming::Initialize {
                id,
                client: ClientInfo {
                    name: field("name"),
                    version: field("version"),
                },
                protocol: params
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }
        }
        "tools/list" => match need_id(id) {
            Ok(id) => Incoming::ListTools { id },
            Err(()) => invalid(None, INVALID_REQUEST, "missing id"),
        },
        "ping" => match need_id(id) {
            Ok(id) => Incoming::Ping { id },
            Err(()) => invalid(None, INVALID_REQUEST, "missing id"),
        },
        "tools/call" => {
            let Ok(id) = need_id(id) else {
                return invalid(None, INVALID_REQUEST, "missing id");
            };
            let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
                return invalid(Some(id), INVALID_PARAMS, "missing tool name");
            };
            let args = params
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            Incoming::CallTool {
                id,
                name: name.to_owned(),
                args,
            }
        }
        other => invalid(id, METHOD_NOT_FOUND, format!("method not found: {other}")),
    }
}

fn response(id: &Value, result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

/// The `initialize` answer, in the client's `requested` version when the
/// server speaks it.
pub fn initialize_result(id: &Value, requested: &str) -> String {
    let version = SUPPORTED_VERSIONS
        .into_iter()
        .find(|v| *v == requested)
        .unwrap_or(PROTOCOL_VERSION);
    response(
        id,
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
        }),
    )
}

pub fn tools_list_result(id: &Value, tools: &[ToolSpec]) -> String {
    let tools: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.input_schema,
            })
        })
        .collect();
    response(id, json!({ "tools": tools }))
}

pub fn tool_call_result(id: &Value, r: &ToolResult) -> String {
    let result = match r {
        ToolResult::Ok(v) => {
            let text = serde_json::to_string_pretty(v).unwrap_or_default();
            json!({"content": [{"type": "text", "text": text}]})
        }
        ToolResult::Error(msg) => {
            json!({"content": [{"type": "text", "text": msg}], "isError": true})
        }
        #[cfg(any(test, feature = "mcp-controls"))]
        ToolResult::Png(data) => {
            json!({"content": [{"type": "image", "data": data, "mimeType": "image/png"}]})
        }
    };
    response(id, result)
}

pub fn error_response(id: Option<&Value>, e: &RpcError) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id.cloned().unwrap_or(Value::Null),
        "error": {"code": e.code, "message": e.message},
    })
    .to_string()
}

pub fn pong(id: &Value) -> String {
    response(id, json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_initialize_with_client_info() {
        let line = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"Claude Code","version":"2.1.0"}}}"#;
        assert_eq!(
            parse_line(line),
            Incoming::Initialize {
                id: json!(1),
                client: ClientInfo {
                    name: "Claude Code".into(),
                    version: "2.1.0".into()
                },
                protocol: "2025-06-18".into(),
            }
        );
    }

    #[test]
    fn unknown_method_is_method_not_found() {
        let Incoming::Invalid { id, error } =
            parse_line(r#"{"jsonrpc":"2.0","id":7,"method":"nope"}"#)
        else {
            panic!("expected Invalid");
        };
        assert_eq!(error.code, -32601);
        assert_eq!(id, Some(json!(7)));
    }

    #[test]
    fn garbage_is_parse_error() {
        let Incoming::Invalid { id, error } = parse_line("{not json") else {
            panic!("expected Invalid");
        };
        assert_eq!(error.code, -32700);
        assert_eq!(id, None);
    }

    #[test]
    fn tool_call_carries_name_and_args() {
        let line = r#"{"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"x","arguments":{"k":1}}}"#;
        assert_eq!(
            parse_line(line),
            Incoming::CallTool {
                id: json!("a"),
                name: "x".into(),
                args: json!({"k": 1})
            }
        );
        let line = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"y"}}"#;
        let Incoming::CallTool { args, .. } = parse_line(line) else {
            panic!()
        };
        assert_eq!(args, json!({}));
    }

    #[test]
    fn cancelled_notification_carries_request_id() {
        let line = r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":5,"reason":"x"}}"#;
        assert_eq!(
            parse_line(line),
            Incoming::Cancelled {
                request_id: json!(5)
            }
        );
    }

    #[test]
    fn initialized_list_ping_parse() {
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Incoming::Initialized
        );
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#),
            Incoming::ListTools { id: json!(3) }
        );
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#),
            Incoming::Ping { id: json!(4) }
        );
    }

    #[test]
    fn initialize_result_names_server_and_protocol() {
        let s = initialize_result(&json!(1), "2025-06-18");
        assert!(s.contains("2025-06-18"));
        assert!(s.contains("curl-runner-studio"));
        assert!(s.contains(env!("CARGO_PKG_VERSION")));
        assert!(s.contains(r#""tools":{}"#));
    }

    #[test]
    fn initialize_echoes_a_supported_version_else_the_latest() {
        let answered = |requested: &str| {
            let v: Value = serde_json::from_str(&initialize_result(&json!(1), requested)).unwrap();
            v["result"]["protocolVersion"].as_str().unwrap().to_owned()
        };
        for v in ["2024-11-05", "2025-03-26", "2025-06-18"] {
            assert_eq!(answered(v), v);
        }
        for v in ["2099-01-01", "", "2024-10-07"] {
            assert_eq!(answered(v), "2025-06-18");
        }
        let line = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        assert!(
            matches!(parse_line(line), Incoming::Initialize { protocol, .. } if protocol.is_empty())
        );
    }

    #[test]
    fn tool_error_sets_is_error() {
        let v: Value = serde_json::from_str(&tool_call_result(
            &json!(1),
            &ToolResult::Error("bad".into()),
        ))
        .unwrap();
        assert_eq!(v["result"]["isError"], json!(true));
        assert_eq!(v["result"]["content"][0]["text"], "bad");
        let v: Value = serde_json::from_str(&tool_call_result(
            &json!(1),
            &ToolResult::Ok(json!({"a": 1})),
        ))
        .unwrap();
        assert!(v["result"].get("isError").is_none());
        assert_eq!(v["result"]["content"][0]["type"], "text");
    }

    #[test]
    fn png_is_image_content() {
        let v: Value = serde_json::from_str(&tool_call_result(
            &json!(1),
            &ToolResult::Png("iVBORw0KGgo=".into()),
        ))
        .unwrap();
        assert_eq!(
            v["result"],
            json!({"content": [{"type": "image", "data": "iVBORw0KGgo=", "mimeType": "image/png"}]})
        );
    }

    #[test]
    fn responses_are_single_lines() {
        let spec = ToolSpec {
            name: "t",
            description: "d\nmulti",
            input_schema: json!({"type": "object"}),
        };
        let outs = [
            initialize_result(&json!(1), PROTOCOL_VERSION),
            tools_list_result(&json!(1), &[spec]),
            tool_call_result(
                &json!(1),
                &ToolResult::Ok(json!({"a": [1, 2], "b": "x\ny"})),
            ),
            tool_call_result(&json!(1), &ToolResult::Error("a\nb".into())),
            error_response(
                None,
                &RpcError {
                    code: PARSE_ERROR,
                    message: "m\nn".into(),
                },
            ),
            pong(&json!(1)),
        ];
        for o in outs {
            assert!(!o.contains('\n'), "{o}");
        }
    }
}
