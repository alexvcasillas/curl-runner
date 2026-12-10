//! The tools MCP clients can call: one static list, in `tools/list` order.

use super::{ToolFn, ToolOutcome};
use crate::mcp::protocol::{ToolResult, ToolSpec};
use serde_json::Value;
use std::sync::OnceLock;

mod files;
mod status;
#[cfg(test)]
mod testkit;

/// What a tool says once the window it works in is gone.
const CLOSED: &str = "curl-runner studio's window is closed";

/// Every tool, built once.
pub fn tools() -> &'static [(ToolSpec, ToolFn)] {
    static TOOLS: OnceLock<Vec<(ToolSpec, ToolFn)>> = OnceLock::new();
    TOOLS.get_or_init(all)
}

fn all() -> Vec<(ToolSpec, ToolFn)> {
    let tools = [status::tools(), files::tools()].concat();
    #[cfg(any(test, feature = "mcp-controls"))]
    let tools = [tools, super::controls::tools()].concat();
    #[cfg(test)]
    let tools = [tools, testing::tools()].concat();
    tools
}

fn done(result: Result<Value, String>) -> ToolOutcome {
    ToolOutcome::Done(into_result(result))
}

fn into_result(result: Result<Value, String>) -> ToolResult {
    match result {
        Ok(v) => ToolResult::Ok(v),
        Err(e) => ToolResult::Error(e),
    }
}

/// A string argument that must be there.
fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} must be a non-empty string"))
}

/// Tools that exercise the host: `__echo` answers at once, `__wait` after
/// `ms` milliseconds, counting finished runs in [`testing::Finished`].
#[cfg(test)]
pub mod testing {
    use super::super::{ToolFn, ToolOutcome};
    use crate::mcp::protocol::{ToolResult, ToolSpec};
    use gpui_kit::Global;
    use serde_json::{Value, json};
    use std::time::Duration;

    /// How many `__wait` operations ran to the end.
    #[derive(Default)]
    pub struct Finished(pub usize);

    impl Global for Finished {}

    pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
        let spec = |name| ToolSpec {
            name,
            description: "test",
            input_schema: json!({"type": "object"}),
        };
        vec![
            (spec("__echo"), |args, _, _, _| {
                ToolOutcome::Done(ToolResult::Ok(args.clone()))
            }),
            (spec("__wait"), |args, _, _, cx| {
                let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(0);
                ToolOutcome::Wait(cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                    cx.update(|cx| cx.default_global::<Finished>().0 += 1);
                    ToolResult::Ok(json!({ "waited": ms }))
                }))
            }),
        ]
    }
}
