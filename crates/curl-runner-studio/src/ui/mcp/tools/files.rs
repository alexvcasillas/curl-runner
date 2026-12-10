//! File and tree tools: the sidebar's files, the editor's text and
//! problems, and the New, Rename, Delete and Import flows without their
//! dialogs. Paths are relative to the open collection and never leave it;
//! only request files (`.yaml`, `.yml`) are read or written, as the editor
//! opens nothing else (`.env` values stay behind the environment tables).

#[cfg(test)]
mod tests;

use super::super::{ToolFn, ToolOutcome};
use super::{CLOSED, done, into_result, str_arg};
use crate::mcp::paths;
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::model::collection::TreeNode;
use crate::model::diagnostics::{StudioDiagnostic, diagnose_file, problem_order};
use crate::model::templates::file_name_for;
use crate::ui::diagnostics_view::byte_to_position;
use crate::ui::import_dialog::{ToolSource, read_postman};
use crate::ui::new_dialog::{METHODS, NO_NAME, blank_request};
use crate::ui::workspace::{Workspace, set_editor_text};
use curl_runner_core::lint::Severity;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, Context, Window};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const NO_COLLECTION: &str = "No collection is open.";

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    let path = |what: &str| json!({"type": "string", "description": what});
    let timeout = json!({"type": "number", "description": "Default 60, at most 600"});
    vec![
        (
            spec(
                "list_files",
                "The open collection's request files and folders, as the sidebar lists them, \
                 with each single request's method and each multi-request file's requests.",
                json!({"type": "object", "properties": {}}),
            ),
            |_, ws, _, _| done(list_files(ws)),
        ),
        (
            spec(
                "read_file",
                "A request file's text as saved on disk (the editor's text once saved).",
                json!({"type": "object", "required": ["path"], "properties": {
                    "path": path("The .yaml or .yml file, relative to the collection's folder")}}),
            ),
            |args, ws, _, _| done(read_file(args, ws)),
        ),
        (
            spec(
                "write_file",
                "Replaces a request file's text through the editor and saves it, so problems \
                 and sync see the change; creates the file if needed. Refuses a file with \
                 unsaved edits in the editor unless overwrite is true.",
                json!({"type": "object", "required": ["path", "text"], "properties": {
                    "path": path("The .yaml or .yml file, relative to the collection's folder"),
                    "text": {"type": "string", "description": "The file's whole new text"},
                    "overwrite": {"type": "boolean",
                        "description": "Replace unsaved edits in the editor too"}}}),
            ),
            |args, ws, window, cx| done(write_file(args, ws, window, cx)),
        ),
        (
            spec(
                "new_request",
                "Creates a request file named after the request (as New request does) and opens \
                 it. Never overwrites a file.",
                json!({"type": "object", "required": ["name", "url"], "properties": {
                    "folder": path("Where it goes, relative to the collection's folder; \
                                    default: the collection's folder"),
                    "name": {"type": "string", "description": "The request's name"},
                    "method": {"type": "string", "enum": METHODS, "description": "Default GET"},
                    "url": {"type": "string", "description": "The URL to call"}}}),
            ),
            |args, ws, window, cx| done(new_request(args, ws, window, cx)),
        ),
        (
            spec(
                "new_folder",
                "Makes a folder in the collection. The sidebar shows it once it holds a \
                 request file.",
                json!({"type": "object", "required": ["path"], "properties": {
                    "path": path("The new folder, relative to the collection's folder")}}),
            ),
            |args, ws, _, _| done(new_folder(args, ws)),
        ),
        (
            spec(
                "rename",
                "Renames a request file or folder in place (as the sidebar's Rename does). A \
                 file keeps its .yaml extension when the new name has none.",
                json!({"type": "object", "required": ["path", "new_name"], "properties": {
                    "path": path("The file or folder, relative to the collection's folder"),
                    "new_name": {"type": "string", "description": "The new name, without a folder"}}}),
            ),
            |args, ws, window, cx| done(rename(args, ws, window, cx)),
        ),
        (
            spec(
                "duplicate",
                "Copies a request file to a new path and opens the copy. Never overwrites a file.",
                json!({"type": "object", "required": ["path", "new_path"], "properties": {
                    "path": path("The request file to copy, relative to the collection's folder"),
                    "new_path": path("The copy's .yaml or .yml path")}}),
            ),
            |args, ws, window, cx| done(duplicate(args, ws, window, cx)),
        ),
        (
            spec(
                "delete",
                "Deletes a request file or a folder and everything in it from disk, closing \
                 their tabs (as the sidebar's Delete does). It can't be undone here.",
                json!({"type": "object", "required": ["path"], "properties": {
                    "path": path("The file or folder, relative to the collection's folder")}}),
            ),
            |args, ws, window, cx| done(delete(args, ws, window, cx)),
        ),
        (
            spec(
                "import",
                "Imports requests as the Import dialog does: pasted curl commands, or a Postman \
                 collection file. Each gets its own file; nothing is overwritten. Secret values \
                 go to the Keychain, never into files.",
                json!({"type": "object", "properties": {
                    "curl": {"type": "string", "description": "One or more curl commands"},
                    "postman_file": path("A Postman collection: an absolute path, or one \
                                          relative to the collection's folder"),
                    "folder": path("Where the files go, relative to the collection's folder; \
                                    default: the collection's folder"),
                    "timeout_secs": timeout.clone()}}),
            ),
            import,
        ),
        (
            spec(
                "problems",
                "The editor's problems (errors, warnings, hints with line and column) for a \
                 request file, or for every request file in the collection. Open files are \
                 checked as the editor holds them.",
                json!({"type": "object", "properties": {
                    "path": path("A request file; default: the whole collection"),
                    "timeout_secs": timeout}}),
            ),
            problems,
        ),
    ]
}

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

/// An optional folder argument: the root when it is left out.
fn folder_arg(ws: &Workspace, args: &Value, key: &str) -> Result<PathBuf, String> {
    if args.get(key).is_none_or(Value::is_null) {
        return Ok(PathBuf::new());
    }
    let rel = rel_arg(ws, args, key)?;
    if root_of(ws)?.join(&rel).is_file() {
        return Err(format!("{} is a file, not a folder.", shown(&rel)));
    }
    Ok(rel)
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

/// `args[key]`: what the sidebar can rename or delete, a request file or
/// a folder that exists, never the collection's own folder.
fn entry_arg(ws: &Workspace, args: &Value, key: &str) -> Result<PathBuf, String> {
    let rel = rel_arg(ws, args, key)?;
    if rel.as_os_str().is_empty() {
        return Err(format!(
            "{} is the collection's own folder: rename, move or delete it in Finder.",
            str_arg(args, key)?
        ));
    }
    let full = root_of(ws)?.join(&rel);
    if full.is_dir() || (full.is_file() && is_request_file(&rel)) {
        Ok(rel)
    } else if full.exists() {
        Err(format!(
            "{} isn't a request file or folder the sidebar lists.",
            shown(&rel)
        ))
    } else {
        Err(format!("{} doesn't exist.", shown(&rel)))
    }
}

fn shown(rel: &Path) -> String {
    rel.display().to_string()
}

fn list_files(ws: &Workspace) -> Result<Value, String> {
    let c = ws.state.collection.as_ref().ok_or(NO_COLLECTION)?;
    fn walk(nodes: &[TreeNode], parent: &Path, out: &mut Vec<Value>) {
        for node in nodes {
            match node {
                TreeNode::Folder { name, children } => {
                    let path = parent.join(name);
                    out.push(json!({"path": shown(&path), "kind": "folder"}));
                    walk(children, &path, out);
                }
                TreeNode::File {
                    rel_path,
                    method,
                    requests,
                    ..
                } => {
                    let mut file = json!({"path": shown(rel_path), "kind": "file"});
                    if let Some(method) = method {
                        file["method"] = json!(method);
                    }
                    if !requests.is_empty() {
                        file["requests"] = requests
                            .iter()
                            .map(|r| json!({"method": r.method, "name": r.name}))
                            .collect();
                    }
                    out.push(file);
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(&c.tree, Path::new(""), &mut files);
    Ok(json!({ "files": files }))
}

fn read_file(args: &Value, ws: &Workspace) -> Result<Value, String> {
    let rel = request_file_arg(ws, args, "path")?;
    let text = std::fs::read_to_string(root_of(ws)?.join(&rel))
        .map_err(|e| format!("Couldn't read {}: {e}", shown(&rel)))?;
    let unsaved = ws
        .state
        .position(&rel)
        .is_some_and(|ix| ws.state.open[ix].is_dirty());
    Ok(json!({"path": shown(&rel), "text": text, "unsaved_in_editor": unsaved}))
}

/// Through the editor: open, take the text, save (⌘S's path), so the
/// problems, the tree and sync follow.
fn write_file(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let rel = request_file_arg(ws, args, "path")?;
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or("text must be the file's whole text")?
        .to_string();
    let overwrite = args.get("overwrite").and_then(Value::as_bool) == Some(true);
    let path = shown(&rel);
    if let Some(ix) = ws.state.position(&rel)
        && ws.state.open[ix].is_dirty()
        && !overwrite
    {
        return Err(format!("{path} has unsaved changes in the editor"));
    }
    let created = !root_of(ws)?.join(&rel).exists();
    if created {
        ws.create_request_file(&rel, "")?;
    }
    ws.open_file_from_tool(&rel, window, cx);
    let saved = ws
        .state
        .position(&rel)
        .ok_or_else(|| format!("Couldn't open {path}."))
        .and_then(|ix| {
            ws.state.open[ix].set_text(text);
            // Setting an editor's text focuses it: a dialog that is up
            // keeps its focus.
            let dialog_focus = window
                .has_active_dialog(cx)
                .then(|| window.focused(cx))
                .flatten();
            set_editor_text(&ws.tabs[ix].editor, &ws.state.open[ix].text, window, cx);
            if let Some(focus) = dialog_focus {
                focus.focus(window, cx);
            }
            ws.text_replaced(ix, cx);
            ws.save_tab(ix, window, cx).map(|()| ix)
        });
    let ix = match saved {
        Ok(ix) => ix,
        Err(e) => {
            // The empty file this call made goes again, with its tab.
            if created {
                let _ = ws.try_delete(&rel, window, cx);
            }
            return Err(e);
        }
    };
    let doc = &ws.state.open[ix];
    Ok(json!({
        "path": path,
        "created": created,
        "problems": problems_json(&doc.text, &doc.diagnostics),
    }))
}

/// The New dialog's Blank request, with these fields.
fn new_request(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    root_of(ws)?;
    let text_arg = |key| args.get(key).and_then(Value::as_str).map_or("", str::trim);
    let name = text_arg("name");
    if name.is_empty() {
        return Err(NO_NAME.into());
    }
    let method = match text_arg("method") {
        "" => "GET".to_string(),
        m => METHODS
            .iter()
            .find(|known| known.eq_ignore_ascii_case(m))
            .ok_or_else(|| format!("method must be one of {}", METHODS.join(", ")))?
            .to_string(),
    };
    let folder = folder_arg(ws, args, "folder")?;
    let text = blank_request(name, &method, text_arg("url"))?;
    let rel = folder.join(file_name_for(name));
    ws.create_request_file(&rel, &text)?;
    ws.open_file_from_tool(&rel, window, cx);
    Ok(json!({ "path": shown(&rel) }))
}

fn new_folder(args: &Value, ws: &Workspace) -> Result<Value, String> {
    let rel = rel_arg(ws, args, "path")?;
    let full = root_of(ws)?.join(&rel);
    if rel.as_os_str().is_empty() || full.symlink_metadata().is_ok() {
        return Err(format!("{} already exists.", str_arg(args, "path")?));
    }
    std::fs::create_dir_all(&full).map_err(|e| format!("Couldn't make {}: {e}", shown(&rel)))?;
    Ok(json!({ "path": shown(&rel) }))
}

fn rename(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let rel = entry_arg(ws, args, "path")?;
    let new_name = str_arg(args, "new_name")?;
    if matches!(new_name, "." | "..") {
        return Err(format!("“{new_name}” isn't a name."));
    }
    let to = ws.try_rename(&rel, new_name, window, cx)?;
    Ok(json!({ "path": shown(&to) }))
}

/// The New dialog's Duplicate, to a path: the text copied as it is.
fn duplicate(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let from = request_file_arg(ws, args, "path")?;
    let to = request_file_arg(ws, args, "new_path")?;
    let text = std::fs::read_to_string(root_of(ws)?.join(&from))
        .map_err(|e| format!("Couldn't read {}: {e}", shown(&from)))?;
    ws.create_request_file(&to, &text)?;
    ws.open_file_from_tool(&to, window, cx);
    Ok(json!({ "path": shown(&to) }))
}

/// The sidebar's Delete, past its prompt: the assistant was given control.
fn delete(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let rel = entry_arg(ws, args, "path")?;
    ws.try_delete(&rel, window, cx)?;
    Ok(json!({ "deleted": shown(&rel) }))
}

/// Every request file the sidebar lists.
fn tree_files(ws: &Workspace) -> HashSet<PathBuf> {
    fn walk(nodes: &[TreeNode], out: &mut HashSet<PathBuf>) {
        for node in nodes {
            match node {
                TreeNode::Folder { children, .. } => walk(children, out),
                TreeNode::File { rel_path, .. } => {
                    out.insert(rel_path.clone());
                }
            }
        }
    }
    let mut out = HashSet::new();
    if let Some(c) = &ws.state.collection {
        walk(&c.tree, &mut out);
    }
    out
}

/// What `import` was given, checked.
enum Source {
    Curl(String),
    Postman(PathBuf),
}

/// `postman_file`: inside the collection like any path, or an absolute
/// path to a file anywhere (only read).
fn postman_arg(ws: &Workspace, args: &Value) -> Result<PathBuf, String> {
    let text = str_arg(args, "postman_file")?;
    let path = if Path::new(text).is_absolute() {
        PathBuf::from(text)
    } else {
        root_of(ws)?.join(rel_arg(ws, args, "postman_file")?)
    };
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => Ok(path),
        Ok(_) => Err(format!("{text} isn't a file.")),
        Err(e) => Err(format!("Couldn't read {text}: {e}")),
    }
}

/// An `import` call's work is still running (it goes on past the call's
/// timeout): another waits for it.
#[derive(Default)]
pub(super) struct Importing(pub bool);

impl gpui_kit::Global for Importing {}

/// Whether a tool's import is still running (`studio_status`).
pub(super) fn importing(cx: &gpui_kit::App) -> bool {
    cx.try_global::<Importing>().is_some_and(|i| i.0)
}

/// The Import dialog's Import on a dialog that is never shown. It reaches
/// the workspace, so it runs once the tool's borrow ends.
fn import(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    if importing(cx) {
        return ToolOutcome::Done(ToolResult::Ok(
            json!({"busy": true, "message": "An import is still running."}),
        ));
    }
    let checked = (|| {
        root_of(ws)?;
        let given = |key| args.get(key).is_some_and(|v| !v.is_null());
        let source = match (given("curl"), given("postman_file")) {
            (true, false) => Source::Curl(str_arg(args, "curl")?.to_string()),
            (false, true) => Source::Postman(postman_arg(ws, args)?),
            _ => {
                return Err(
                    "Give either curl (the commands) or postman_file (a Postman \
                            collection file)."
                        .to_string(),
                );
            }
        };
        Ok((source, folder_arg(ws, args, "folder")?))
    })();
    let (source, folder) = match checked {
        Ok(v) => v,
        Err(e) => return ToolOutcome::Done(ToolResult::Error(e)),
    };
    let before = tree_files(ws);
    let dialog = ws.import_dialog(folder.clone(), window, cx);
    cx.set_global(Importing(true));
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        let result = import_in(this.clone(), dialog, source, folder, before, cx).await;
        this.update(cx, |_, cx| cx.set_global(Importing(false)))
            .ok();
        result
    }))
}

async fn import_in(
    this: gpui_kit::WeakEntity<Workspace>,
    dialog: gpui_kit::Entity<crate::ui::import_dialog::ImportDialog>,
    source: Source,
    folder: PathBuf,
    before: HashSet<PathBuf>,
    cx: &mut gpui_kit::AsyncWindowContext,
) -> ToolResult {
    {
        let source = match source {
            Source::Curl(text) => ToolSource::Curl(text),
            Source::Postman(path) => {
                let read = path.clone();
                let pick = cx
                    .background_spawn(async move { read_postman(&read) })
                    .await;
                ToolSource::Postman(path, pick)
            }
        };
        let imported = cx.update(|window, cx| {
            dialog.update(cx, |d, cx| d.import_from(source, folder, window, cx))
        });
        let attention = match imported {
            Ok(Ok(attention)) => attention,
            Ok(Err(e)) => return ToolResult::Error(e),
            Err(_) => return ToolResult::Error(CLOSED.into()),
        };
        into_result(
            this.update(cx, |ws, _| {
                let mut files: Vec<String> = tree_files(ws)
                    .difference(&before)
                    .map(|p| shown(p))
                    .collect();
                files.sort();
                json!({"imported": files, "attention": attention})
            })
            .map_err(|_| CLOSED.to_string()),
        )
    }
}

/// A file to check: its text as the editor holds it (and its problems,
/// when current), or read from disk.
enum Check {
    Open(PathBuf, String, Option<Vec<StudioDiagnostic>>),
    Disk(PathBuf),
}

/// Checked off the UI thread: a collection can hold many files.
fn problems(
    args: &Value,
    ws: &mut Workspace,
    _: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let checked = (|| {
        let root = root_of(ws)?;
        let whole = args.get("path").is_none_or(Value::is_null);
        let mut files: Vec<PathBuf> = if whole {
            tree_files(ws).into_iter().collect()
        } else {
            let rel = request_file_arg(ws, args, "path")?;
            if !root.join(&rel).is_file() && ws.state.position(&rel).is_none() {
                return Err(format!("{} doesn't exist.", shown(&rel)));
            }
            vec![rel]
        };
        files.sort();
        let checks: Vec<Check> = files
            .into_iter()
            .map(|rel| match ws.state.position(&rel) {
                Some(ix) => {
                    let doc = &ws.state.open[ix];
                    let known = (!doc.is_stale()).then(|| doc.diagnostics.clone());
                    Check::Open(rel, doc.text.clone(), known)
                }
                None => Check::Disk(rel),
            })
            .collect();
        Ok((root, whole, checks))
    })();
    let (root, whole, checks) = match checked {
        Ok(v) => v,
        Err(e) => return ToolOutcome::Done(ToolResult::Error(e)),
    };
    ToolOutcome::Wait(cx.background_spawn(async move {
        let (mut errors, mut warnings) = (0, 0);
        let (mut files, mut unreadable) = (Vec::new(), Vec::new());
        for check in checks {
            let (rel, text, found) = match check {
                Check::Open(rel, text, Some(found)) => (rel, text, found),
                Check::Open(rel, text, None) => {
                    let found = diagnose_file(&rel, &text);
                    (rel, text, found)
                }
                Check::Disk(rel) => match std::fs::read_to_string(root.join(&rel)) {
                    Ok(text) => {
                        let found = diagnose_file(&rel, &text);
                        (rel, text, found)
                    }
                    // One file: that is the answer. The collection: the
                    // rest is still checked.
                    Err(e) if !whole => {
                        return ToolResult::Error(format!("Couldn't read {}: {e}", shown(&rel)));
                    }
                    Err(e) => {
                        unreadable.push(json!({"path": shown(&rel), "error": e.to_string()}));
                        continue;
                    }
                },
            };
            errors += found
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            warnings += found
                .iter()
                .filter(|d| d.severity == Severity::Warning)
                .count();
            if !whole || !found.is_empty() {
                files.push(json!({"path": shown(&rel), "problems": problems_json(&text, &found)}));
            }
        }
        let mut out = json!({"files": files, "errors": errors, "warnings": warnings});
        if !unreadable.is_empty() {
            out["unreadable"] = Value::Array(unreadable);
        }
        ToolResult::Ok(out)
    }))
}

/// The Problems panel's rows: errors first, each with its one-based line
/// and column.
fn problems_json(text: &str, found: &[StudioDiagnostic]) -> Vec<Value> {
    problem_order(found)
        .into_iter()
        .map(|i| {
            let d = &found[i];
            let (line, column) = byte_to_position(text, d.range.start);
            let mut row = json!({
                "severity": match d.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::Info => "info",
                },
                "message": d.message,
                "line": line + 1,
                "column": column + 1,
            });
            if !d.path.is_empty() {
                row["field"] = json!(d.path);
            }
            if let Some(fix) = &d.fix {
                row["fix"] = json!(fix);
            }
            row
        })
        .collect()
}
