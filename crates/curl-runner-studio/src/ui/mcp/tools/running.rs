//! Running, history and environment tools: the Run button's run of a
//! request, a file or the collection; the History screen's stored runs;
//! the environment picker and the Environments table's edit. Results hold
//! what the studio shows: run output as the run redacted it, Keychain
//! values masked.

#[cfg(test)]
mod tests;

use super::super::{ToolFn, ToolOutcome};
use super::{NO_COLLECTION, done, into_result, request_file_arg, root_of, shown, str_arg, until};
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::model::collection::TreeNode;
use crate::model::environments::{
    RowSource, UsageIndex, check_var_name, environment_rows, is_secret, plain_copies, write_env_var,
};
use crate::model::history::{EntryKind, History, HistoryEntry};
use crate::model::result_view::Check;
use crate::model::run::RunTarget;
use crate::model::secrets::{SecretStore as _, service_name};
use crate::ui::collection_settings::{keychain_holders, source_label, to_keychain};
use crate::ui::history_view::{entry_title, failure_detail};
use crate::ui::inspector::ResultView;
use crate::ui::run_button::run_state;
use crate::ui::runs::FileRun;
use crate::ui::settings_kit::MASK;
use crate::ui::workspace::{Workspace, edit_notes};
use curl_runner_core::model::{ExecutionResult, Json};
use gpui_kit::{AppContext as _, Context, Window};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// A result's body is cut here; `total_bytes` says how long it was.
const BODY_LIMIT: usize = 64 * 1024;
const RUNNING: &str = "A run is in progress: wait for it, or stop it in the studio.";
const SUPERSEDED: &str = "The run ended and another began before its results were read: \
                          see history for them.";

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    let text = |what: &str| json!({"type": "string", "description": what});
    vec![
        (
            spec(
                "run",
                "Runs a request, a request file or the whole collection in the picked \
                 environment (as Run does: unsaved edits are saved first) and waits for the \
                 results: status, headers, the body's first 64 KiB, checks. Secret values show \
                 masked. While a run is in progress it answers busy.",
                json!({"type": "object", "properties": {
                    "path": text("The request file, relative to the collection's folder; \
                                  default: the whole collection"),
                    "request_index": {"type": "integer", "minimum": 0,
                        "description": "Only this request of the file (zero-based)"},
                    "timeout_secs": {"type": "number",
                        "description": "Default 60, at most 600; the run goes on past it"}}}),
            ),
            run,
        ),
        (
            spec(
                "history",
                "The collection's stored runs, newest first (as the History screen lists them).",
                json!({"type": "object", "properties": {
                    "limit": {"type": "integer", "minimum": 0, "description": "Default 20"},
                    "timeout_secs": {"type": "number", "description": "Default 60, at most 600"}}}),
            ),
            history,
        ),
        (
            spec(
                "history_entry",
                "One stored run: each request's status, time, checks and (redacted) body.",
                json!({"type": "object", "required": ["id"], "properties": {
                    "id": text("The run's id, from history"),
                    "timeout_secs": {"type": "number", "description": "Default 60, at most 600"}}}),
            ),
            history_entry,
        ),
        (
            spec(
                "list_environments",
                "The collection's environments, the picked one, and each one's variables as \
                 the Environments table lists them (secret values masked).",
                json!({"type": "object", "properties": {"timeout_secs": {"type": "number", "description": "Default 60, at most 600"}}}),
            ),
            list_environments,
        ),
        (
            spec(
                "set_environment",
                "Picks the environment runs use (as the environment picker does).",
                json!({"type": "object", "required": ["name"], "properties": {
                    "name": text("An environment list_environments names")}}),
            ),
            |args, ws, window, cx| done(set_environment(args, ws, window, cx)),
        ),
        (
            spec(
                "set_variable",
                "Sets a variable in an environment (as the Environments table's edit does). A \
                 secret (secret: true, SECRET_* names, names already marked secret) goes to the \
                 Keychain and out of the .env files; others into the environment's .env file.",
                json!({"type": "object", "required": ["environment", "name", "value"],
                    "properties": {
                    "environment": text("An environment list_environments names"),
                    "name": text("The variable's name"),
                    "value": text("Its value"),
                    "secret": {"type": "boolean",
                        "description": "Keep it in the Keychain and mark the name secret"}}}),
            ),
            |args, ws, _, cx| done(set_variable(args, ws, cx)),
        ),
    ]
}

// Running.

/// The Run button's run, waited on. The run goes on past the call's
/// timeout; until it ends another call answers busy, as Run is disabled.
fn run(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    if ws.runs.active.is_some() {
        return ToolOutcome::Done(ToolResult::Ok(json!({"busy": true, "message": RUNNING})));
    }
    let target = match target_arg(ws, args) {
        Ok(t) => t,
        Err(e) => return done(Err(e)),
    };
    // A collection run switches to its screen, as Run does, unless a
    // settings page is up: switching would close it (and an unsaved
    // drawer), so the run fills behind it. Either way the focus stays
    // where the user had it.
    let show = !(ws.settings_shown() || ws.app_settings_shown());
    let focus = window.focused(cx);
    ws.run_showing(target.clone(), show, window, cx);
    if let Some(focus) = focus {
        focus.focus(window, cx);
    }
    if ws.runs.active.is_none() {
        return done(Err(not_started(ws, &target)));
    }
    let seq = ws.runs.seq();
    let deadline = cx.background_executor().now() + super::super::timeout(args);
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        into_result(
            until(&this, deadline, cx, |ws, _, _| {
                if ws.runs.seq() != seq {
                    // Ended, and another run began before this looked.
                    return Some(Err(SUPERSEDED.to_string()));
                }
                ws.runs.active.is_none().then(|| Ok(run_json(ws, &target)))
            })
            .await
            .and_then(|r| r),
        )
    }))
}

/// `path` and `request_index`: what to run.
fn target_arg(ws: &Workspace, args: &Value) -> Result<RunTarget, String> {
    root_of(ws)?;
    let index = match args.get("request_index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or("request_index must be a whole number from 0")?,
        ),
    };
    if args.get("path").is_none_or(Value::is_null) {
        return match index {
            Some(_) => Err("request_index needs the path of its file.".into()),
            None => Ok(RunTarget::Collection),
        };
    }
    let file = request_file_arg(ws, args, "path")?;
    if !root_of(ws)?.join(&file).is_file() {
        return Err(format!("{} doesn't exist.", shown(&file)));
    }
    match (index, request_count(ws, &file)) {
        (None, _) => Ok(RunTarget::File(file)),
        (Some(i), Some(n)) if i >= n => Err(format!(
            "{} has {n} {}: request_index {i} is past the last.",
            shown(&file),
            if n == 1 { "request" } else { "requests" }
        )),
        (Some(index), _) => Ok(RunTarget::Request { file, index }),
    }
}

/// How many requests the sidebar lists for `file` (unknown until it does).
fn request_count(ws: &Workspace, file: &Path) -> Option<usize> {
    fn find(nodes: &[TreeNode], file: &Path) -> Option<usize> {
        nodes.iter().find_map(|node| match node {
            TreeNode::Folder { children, .. } => find(children, file),
            TreeNode::File {
                rel_path, requests, ..
            } => (rel_path == file).then(|| requests.len().max(1)),
        })
    }
    find(&ws.state.collection.as_ref()?.tree, file)
}

/// Why `Workspace::run` started nothing: the file's errors, as the Run
/// button's tooltip says, or a save that failed.
fn not_started(ws: &Workspace, target: &RunTarget) -> String {
    let file = match target {
        RunTarget::File(f) | RunTarget::Request { file: f, .. } => Some(f),
        RunTarget::Collection | RunTarget::Files(_) => None,
    };
    file.and_then(|f| {
        let doc = &ws.state.open[ws.state.position(f)?];
        let why = run_state(&doc.diagnostics).err()?;
        Some(format!("{}: {why}.", shown(f)))
    })
    .unwrap_or_else(|| "The run didn't start: a file with unsaved edits couldn't be saved.".into())
}

/// The finished run's results, from the state the studio draws them from.
fn run_json(ws: &Workspace, target: &RunTarget) -> Value {
    let only = match target {
        RunTarget::Request { index, .. } => Some(*index),
        _ => None,
    };
    let (mut requests, mut load_errors) = (Vec::new(), Vec::new());
    for file in ws.runs.ran_files() {
        let Some(run) = ws.runs.last.get(file) else {
            continue;
        };
        // A file that didn't load ran nothing: its results are an
        // earlier run's.
        if let Some(e) = &run.load_error {
            load_errors.push(json!({"file": shown(file), "error": e}));
            continue;
        }
        for (&index, result) in &run.results {
            if only.is_some_and(|i| i != index) {
                continue;
            }
            if let Some(view) = run.views.get(&index) {
                requests.push(request_json(file, index, run, result, view));
            }
        }
    }
    let passed = requests.iter().filter(|r| r["passed"] == true).count();
    let mut out = json!({
        "environment": ws.runs.env(),
        "passed": passed,
        "failed": requests.len() - passed,
        "requests": requests,
    });
    if !load_errors.is_empty() {
        out["load_errors"] = Value::Array(load_errors);
    }
    out
}

/// One result as the inspector shows it (already redacted by the run).
fn request_json(
    file: &Path,
    index: usize,
    run: &FileRun,
    result: &ExecutionResult,
    view: &ResultView,
) -> Value {
    let headers: Map<String, Value> = view
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let (body, total_bytes) = body_json(result.body.as_deref());
    json!({
        "file": shown(file),
        "index": index,
        "name": run.names.get(&index).or(result.request.name.as_ref()),
        "method": view.request.method,
        "url": view.request.url,
        "status": result.status,
        "passed": result.success,
        "duration_ms": result.metrics.as_ref().map(|m| m.duration),
        "headers": headers,
        "body": body,
        "total_bytes": total_bytes,
        "assertions": view.checks.iter().map(check_json).collect::<Vec<_>>(),
        "error": view.error,
    })
}

fn check_json(c: &Check) -> Value {
    let message = if c.passed {
        format!("expected {}", c.expected)
    } else {
        format!(
            "expected {}, got {}",
            c.expected,
            c.actual.as_deref().unwrap_or("nothing")
        )
    };
    json!({"name": c.label, "passed": c.passed, "message": message})
}

/// The body as the inspector shows it (text as is, JSON pretty), cut to
/// [`BODY_LIMIT`] on a char boundary, and its whole length in bytes.
fn body_json(body: Option<&Json>) -> (Value, usize) {
    match body {
        None | Some(Json::Null) => (Value::Null, 0),
        Some(Json::String(s)) => (json!(&s[..s.floor_char_boundary(BODY_LIMIT)]), s.len()),
        Some(other) => {
            let mut head = Head::default();
            // Writing to `Head` can't fail.
            let _ = serde_json::to_writer_pretty(&mut head, other);
            let text = match std::str::from_utf8(&head.kept) {
                Ok(s) => s,
                Err(e) => std::str::from_utf8(&head.kept[..e.valid_up_to()]).unwrap_or_default(),
            };
            (json!(text), head.total)
        }
    }
}

/// Keeps the first [`BODY_LIMIT`] bytes written and counts the rest, so a
/// long body is never held whole.
#[derive(Default)]
struct Head {
    kept: Vec<u8>,
    total: usize,
}

impl std::io::Write for Head {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = BODY_LIMIT.saturating_sub(self.kept.len());
        self.kept.extend_from_slice(&buf[..room.min(buf.len())]);
        self.total += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// History.

fn history_of(ws: &Workspace) -> Result<History, String> {
    let root = root_of(ws)?;
    let base = ws.store.base().ok_or("This studio keeps no history.")?;
    Ok(History::open(base, &root))
}

/// Read off the UI thread: one file per stored run.
fn history(
    args: &Value,
    ws: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let limit = match args.get("limit") {
        None | Some(Value::Null) => 20,
        Some(v) => match v.as_u64().and_then(|n| usize::try_from(n).ok()) {
            Some(n) => n,
            None => return done(Err("limit must be a whole number from 0".into())),
        },
    };
    let history = match history_of(ws) {
        Ok(h) => h,
        Err(e) => return done(Err(e)),
    };
    ToolOutcome::Wait(cx.background_spawn(async move {
        let entries = history.list();
        let runs: Vec<Value> = entries.iter().take(limit).map(entry_json).collect();
        ToolResult::Ok(json!({"runs": runs, "total": entries.len()}))
    }))
}

fn history_entry(
    args: &Value,
    ws: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let checked = str_arg(args, "id").and_then(|id| Ok((id.to_string(), history_of(ws)?)));
    let (id, history) = match checked {
        Ok(v) => v,
        Err(e) => return done(Err(e)),
    };
    ToolOutcome::Wait(cx.background_spawn(async move {
        let Some(e) = history.list().into_iter().find(|e| e.id == id) else {
            return ToolResult::Error(format!("No run {id} in the history."));
        };
        let mut out = entry_json(&e);
        out["results"] = e
            .results
            .iter()
            .map(|r| {
                json!({
                    "file": shown(&r.file),
                    "name": r.name,
                    "method": r.method,
                    "status": r.status,
                    "passed": r.success,
                    "duration_ms": r.duration_ms,
                    "attempts": r.attempts,
                    "checks_passed": r.checks_passed,
                    "checks_total": r.checks_total,
                    "failed_checks": r.failed_checks,
                    "failure": (!r.success).then(|| failure_detail(r)),
                    "body": r.body,
                })
            })
            .collect();
        out["keychain_names"] = json!(e.keychain_names);
        out["version"] = json!(e.version);
        ToolResult::Ok(out)
    }))
}

/// A stored run as the History screen's row shows it.
fn entry_json(e: &HistoryEntry) -> Value {
    let (title, subtitle) = entry_title(e);
    json!({
        "id": e.id,
        "at": e.at.to_rfc3339(),
        "title": title,
        "subtitle": subtitle,
        "target": e.target,
        "kind": match e.kind {
            EntryKind::CollectionRun => "collection_run",
            EntryKind::Request => "request",
        },
        "environment": e.environment,
        "passed": e.passed,
        "total": e.total,
        "duration_ms": e.duration_ms,
        "retries": e.retries,
    })
}

// Environments.

/// Every environment's rows, read off the UI thread (the table scans the
/// request files for the names they use). No Keychain value is read.
fn list_environments(
    _: &Value,
    ws: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let Some(c) = &ws.state.collection else {
        return done(Err(NO_COLLECTION.into()));
    };
    let (root, collection) = (c.root.clone(), c.name.clone());
    let meta = ws.meta(cx);
    let (id, marked) = (meta.id.clone(), meta.secret_names.clone());
    let (environments, current) = (ws.environments.clone(), ws.environment.clone());
    let secrets = ws.secret_cache.clone();
    ToolOutcome::Wait(cx.background_spawn(async move {
        let referenced = UsageIndex::scan(&root).referenced();
        let process_env = |k: &str| std::env::var(k).ok();
        let listed: Vec<Value> = environments
            .iter()
            .map(|env| {
                let keychain = secrets.try_names(&service_name(&collection, env, &id));
                let rows = environment_rows(
                    &root,
                    env,
                    &marked,
                    keychain.as_deref().unwrap_or_default(),
                    &referenced,
                    &[],
                    &process_env,
                );
                let variables: Vec<Value> = rows
                    .iter()
                    .map(|r| {
                        let set = r.source != RowSource::NotSet;
                        json!({
                            "name": r.name,
                            "value": if r.secret { set.then_some(MASK).map(Into::into) }
                                     else { r.value.clone() },
                            "secret": r.secret,
                            "source": set.then(|| source_label(&r.source, &root)),
                        })
                    })
                    .collect();
                let mut out = json!({"name": env, "variables": variables});
                if keychain.is_err() {
                    out["keychain_locked"] = json!(true);
                }
                out
            })
            .collect();
        ToolResult::Ok(json!({"environment": current, "environments": listed}))
    }))
}

/// `args[key]`: one of the collection's environments.
fn environment_arg(ws: &Workspace, args: &Value, key: &str) -> Result<String, String> {
    root_of(ws)?;
    let name = str_arg(args, key)?;
    ws.environments
        .iter()
        .find(|e| *e == name)
        .cloned()
        .ok_or_else(|| {
            format!(
                "No environment {name}: pick one of {}.",
                ws.environments.join(", ")
            )
        })
}

fn set_environment(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let name = environment_arg(ws, args, "name")?;
    ws.pick_environment(&name, window, cx);
    Ok(json!({ "environment": name }))
}

/// The Environments drawer's Save, without its prompts: a secret goes to
/// the Keychain and every plain copy the environment reads is removed
/// (the drawer's Remove); a name already secret, or in the Keychain
/// anywhere, stays secret.
fn set_variable(
    args: &Value,
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let env = environment_arg(ws, args, "environment")?;
    let name = str_arg(args, "name")?.to_string();
    check_var_name(&name).map_err(|e| e.to_string())?;
    let value = args
        .get("value")
        .and_then(Value::as_str)
        .ok_or("value must be a string")?;
    let root = root_of(ws)?;
    let collection = ws
        .state
        .collection
        .as_ref()
        .map(|c| c.name.clone())
        .unwrap_or_default();
    let meta = ws.meta(cx);
    if crate::features::SERVER
        && let Some((org, _)) = meta.shared_by(&name)
    {
        return Err(format!(
            "{name} is shared by {org} and locked: only they set it."
        ));
    }
    let owners = crate::features::SERVER && meta.is_owner_var(&name);
    let id = meta.id.clone();
    let secret = args.get("secret").and_then(Value::as_bool) == Some(true)
        || is_secret(&name, &meta.secret_names)
        || !keychain_holders(&*ws.secret_cache, &collection, &id, &ws.environments, &name)
            .is_empty();
    let (stored_in, leftover) = if secret {
        let copies: Vec<PathBuf> = plain_copies(&root, &env, &name);
        let service = service_name(&collection, &env, &id);
        let left = to_keychain(&root, &env, &name, value, &copies, &*ws.secrets, &service)
            .map_err(|e| format!("Couldn't save {name}: {e}"))?;
        (source_label(&RowSource::Keychain, &root), left)
    } else {
        write_env_var(&root, &env, &name, value)
            .map_err(|e| format!("Couldn't save {name}: {e}"))?;
        let file = crate::model::environments::env_file(&root, &env).map_err(|e| e.to_string())?;
        (source_label(&RowSource::File(file), &root), None)
    };
    // An owner's variable's notes are the owner's: only the value changed.
    if secret && !owners {
        edit_notes(&ws.notes, cx, |meta| meta.set_secret(&name, true));
    }
    ws.invalidate_secrets();
    ws.refresh_vars(cx);
    if let Some(view) = &ws.settings_view {
        view.update(cx, |v, cx| {
            v.reload(cx);
            cx.notify();
        });
    }
    cx.notify();
    let mut out = json!({
        "environment": env,
        "name": name,
        "value": if secret { MASK } else { value },
        "secret": secret,
        "stored_in": stored_in,
    });
    if let Some(e) = leftover {
        out["warning"] = json!(format!("A plain copy could not be removed: {e}"));
    }
    Ok(out)
}
