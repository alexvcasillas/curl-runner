//! The tools MCP clients can call: one static list, in `tools/list` order.

use super::{ToolFn, ToolOutcome};
use crate::mcp::paths;
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::ui::workspace::Workspace;
use gpui_kit::{AsyncWindowContext, Context, WeakEntity, Window};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

mod app;
#[cfg(feature = "server")]
mod cloud;
mod files;
mod running;
mod status;
#[cfg(feature = "server")]
mod sync;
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
    let tools = [
        status::tools(),
        files::tools(),
        running::tools(),
        app::tools(),
    ]
    .concat();
    #[cfg(feature = "server")]
    let tools = [tools, sync::tools(), cloud::tools()].concat();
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

const NO_COLLECTION: &str = "No collection is open.";

/// The open collection's root, as the workspace holds it.
fn root_of(ws: &Workspace) -> Result<PathBuf, String> {
    ws.state
        .collection
        .as_ref()
        .map(|c| c.root.clone())
        .ok_or_else(|| NO_COLLECTION.to_string())
}

/// `args[key]`: a path in the open collection, relative to its root, as
/// named (`""` is the root itself). [`paths::resolve`] confines it; the
/// entry itself is what the tools act on, so a symlink is renamed or
/// deleted as the sidebar does, not its target.
fn rel_arg(ws: &Workspace, args: &Value, key: &str) -> Result<PathBuf, String> {
    let text = str_arg(args, key)?;
    paths::resolve(&root_of(ws)?, text)?;
    Ok(Path::new(text)
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect())
}

fn is_request_file(rel: &Path) -> bool {
    rel.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"))
}

/// `args[key]`: a request file's path (it may not exist yet).
fn request_file_arg(ws: &Workspace, args: &Value, key: &str) -> Result<PathBuf, String> {
    let rel = rel_arg(ws, args, key)?;
    if !is_request_file(&rel) {
        return Err(format!(
            "{} isn't a request file: give a .yaml or .yml path.",
            str_arg(args, key)?
        ));
    }
    if root_of(ws)?.join(&rel).is_dir() {
        return Err(format!("{} is a folder.", shown(&rel)));
    }
    Ok(rel)
}

fn shown(rel: &Path) -> String {
    rel.display().to_string()
}

/// How often a waiting tool looks again.
const POLL: Duration = Duration::from_millis(50);

/// Polls `check` on the workspace until it answers, at most until
/// `deadline` (the caller's timeout: past it nobody waits, so the
/// polling stops too).
async fn until<T>(
    ws: &WeakEntity<Workspace>,
    deadline: Instant,
    cx: &mut AsyncWindowContext,
    mut check: impl FnMut(&mut Workspace, &mut Window, &mut Context<Workspace>) -> Option<T>,
) -> Result<T, String> {
    let deadline = deadline + POLL * 2;
    loop {
        if let Some(answer) = ws
            .update_in(cx, |ws, window, cx| check(ws, window, cx))
            .map_err(|_| CLOSED.to_string())?
        {
            return Ok(answer);
        }
        if cx.background_executor().now() >= deadline {
            return Err("Timed out".into());
        }
        cx.background_executor().timer(POLL).await;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Tools in every build (the test-only `__echo` and `__wait` aside).
    const LOCAL: &[&str] = &[
        "app_settings",
        "collection_settings",
        "delete",
        "duplicate",
        "history",
        "history_entry",
        "import",
        "list_environments",
        "list_files",
        "new_collection",
        "new_folder",
        "new_request",
        "open_collection",
        "problems",
        "read_file",
        "rename",
        "run",
        "set_environment",
        "set_variable",
        "studio_status",
        "ui_click",
        "ui_hover",
        "ui_press",
        "ui_screenshot",
        "ui_scroll",
        "ui_snapshot",
        "ui_type",
        "ui_wait_for",
        "update_app_settings",
        "update_collection_settings",
        "write_file",
    ];

    /// Cloud, sharing and account tools: the `server` feature only.
    #[cfg(feature = "server")]
    const SERVER: &[&str] = &[
        "open_from_cloud",
        "open_shared_link",
        "publish",
        "received_updates",
        "resolve_conflict",
        "share_status",
        "sign_in",
        "sign_out",
        "sync_now",
        "sync_state",
        "take_update",
        "update_share",
    ];
    #[cfg(not(feature = "server"))]
    const SERVER: &[&str] = &[];

    /// Every tool that returns `ToolOutcome::Wait`: each takes a `timeout_secs`.
    const TIMED: &[&str] = &[
        "history",
        "history_entry",
        "list_environments",
        "studio_status",
        "import",
        "open_from_cloud",
        "open_shared_link",
        "problems",
        "publish",
        "resolve_conflict",
        "run",
        "share_status",
        "sign_in",
        "sign_out",
        "sync_now",
        "take_update",
        "ui_click",
        "ui_hover",
        "ui_press",
        "ui_screenshot",
        "ui_scroll",
        "ui_snapshot",
        "ui_type",
        "ui_wait_for",
        "update_share",
    ];

    fn real() -> impl Iterator<Item = &'static ToolSpec> {
        tools()
            .iter()
            .map(|(s, _)| s)
            .filter(|s| !s.name.starts_with("__"))
    }

    #[test]
    fn tools_list_has_every_tool() {
        let mut want: Vec<&str> = LOCAL.iter().chain(SERVER).copied().collect();
        want.sort_unstable();
        let mut got: Vec<&str> = real().map(|s| s.name).collect();
        got.sort_unstable();
        assert_eq!(got, want);
    }

    #[test]
    fn every_tool_has_an_object_schema() {
        for spec in real() {
            let schema = &spec.input_schema;
            assert_eq!(schema["type"], "object", "{}", spec.name);
            assert!(schema["properties"].is_object(), "{}", spec.name);
        }
        for name in TIMED.iter().filter(|n| real().any(|s| s.name == **n)) {
            let spec = real().find(|s| s.name == *name).unwrap();
            assert!(
                spec.input_schema["properties"]["timeout_secs"].is_object(),
                "{name} waits but has no timeout_secs"
            );
        }
        assert_eq!(
            TIMED
                .iter()
                .filter(|n| real().any(|s| s.name == **n))
                .count(),
            real()
                .filter(|s| s.input_schema["properties"]["timeout_secs"].is_object())
                .count(),
            "a tool declares timeout_secs but isn't in TIMED"
        );
    }
}
