//! Status and collection tools: what the studio shows, and opening,
//! creating and setting up a collection through the flows its buttons use.
//! Folder arguments are absolute (the user's folders, not paths inside a
//! collection); no tool opens a file picker.

#[cfg(test)]
mod tests;

use super::super::{ToolFn, ToolOutcome};
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::model::shared_copy::{STATE_FOLDER_TEXT, holds_studio_state};
use crate::ui::collection_settings::keychain_holders;
use crate::ui::inspector::env_label;
use crate::ui::workspace::{Workspace, edit_notes};
use gpui_kit::{App, Context, Window};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[cfg(any(test, feature = "server", feature = "mcp-controls"))]
const CLOSED: &str = "curl-runner studio's window is closed";
/// The settings page's own words: the name is the folder's.
const NAME_IS_FOLDER: &str = "The collection is the folder: rename or move it in Finder.";

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    let folder = |what: &str| json!({"type": "string", "description": what});
    #[cfg_attr(not(feature = "server"), allow(unused_mut))]
    let mut tools: Vec<(ToolSpec, ToolFn)> = vec![
        (
            spec(
                "studio_status",
                "The studio now: version, open collection, account, sync and publish lines, \
                 environment, open files and what is in progress.",
                json!({"type": "object", "properties": {}}),
            ),
            studio_status,
        ),
        (
            spec(
                "open_collection",
                "Opens a folder as the collection, replacing the open one (as Open folder does).",
                json!({"type": "object", "required": ["path"], "properties": {
                    "path": folder("The folder's absolute path")}}),
            ),
            |args, ws, window, cx| done(open_collection(args, ws, window, cx)),
        ),
        (
            spec(
                "new_collection",
                "Creates a collection in an empty (or new) folder with a first request in \
                 requests.yaml, and opens it (as New collection does). Its name is the folder's.",
                json!({"type": "object", "required": ["path"], "properties": {
                    "path": folder("The folder's absolute path; made if missing")}}),
            ),
            |args, ws, window, cx| done(new_collection(args, ws, window, cx)),
        ),
        (
            spec(
                "collection_settings",
                "The open collection's settings: name, folder, environments, the names marked \
                 secret (SECRET_* names always are) and its Cloud source.",
                json!({"type": "object", "properties": {}}),
            ),
            |_, ws, _, cx| done(collection_settings(ws, cx)),
        ),
        (
            spec(
                "update_collection_settings",
                "Sets which names the open collection marks secret (beyond SECRET_*): their \
                 values show masked. Values stay where they are stored.",
                json!({"type": "object", "properties": {
                    "secret_names": {"type": "array", "items": {"type": "string"},
                        "description": "Every name to mark secret; names left out are unmarked"},
                    "name": {"type": "string", "description": "Not settable: the name is the folder's"}}}),
            ),
            |args, ws, _, cx| done(update_collection_settings(args, ws, cx)),
        ),
    ];
    #[cfg(feature = "server")]
    tools.extend(server::tools());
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

fn studio_status(
    _: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let status = status_json(ws, cx);
    // The controls' window names need a frame drawn, which reaches the
    // workspace: once it is no longer borrowed.
    #[cfg(any(test, feature = "mcp-controls"))]
    return ToolOutcome::Wait(cx.spawn_in(window, async move |_, cx| {
        let mut status = status;
        match cx.update(super::super::controls::open_windows) {
            Ok(Value::Object(windows)) => {
                if let Value::Object(s) = &mut status {
                    s.extend(windows);
                }
                ToolResult::Ok(status)
            }
            _ => ToolResult::Error(CLOSED.into()),
        }
    }));
    #[cfg(not(any(test, feature = "mcp-controls")))]
    {
        let _ = window;
        ToolOutcome::Done(ToolResult::Ok(status))
    }
}

fn status_json(ws: &Workspace, cx: &App) -> Value {
    let open_files: Vec<Value> = ws
        .state
        .open
        .iter()
        .enumerate()
        .map(|(ix, d)| {
            json!({
                "path": d.rel_path.display().to_string(),
                "unsaved": d.is_dirty(),
                "active": ws.state.active == Some(ix),
            })
        })
        .collect();
    let open_shared_busy = shared_link_busy(ws, cx);
    let in_progress: Vec<&str> = [
        ("run", ws.runs.active.is_some()),
        ("sync", ws.sync.running),
        ("publish", ws.publish.publishing.is_some()),
        ("open_shared_link", open_shared_busy),
        ("update", ws.updating.is_some()),
    ]
    .into_iter()
    .filter_map(|(what, on)| on.then_some(what))
    .collect();
    let open = ws.state.collection.is_some();
    #[cfg_attr(not(feature = "server"), allow(unused_mut))]
    let mut status = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "collection": collection_json(ws),
        "environment": open.then(|| ws.environment.clone()),
        "sync_line": ws.sync_line().text(chrono::Utc::now()),
        "open_files": open_files,
        "in_progress": in_progress,
    });
    #[cfg(feature = "server")]
    {
        use crate::ui::state::Connection;
        let server = ws.backend.server().url().trim_end_matches('/').to_string();
        status["account"] = ws
            .backend
            .account()
            .map_or(Value::Null, |a| json!({"email": a.email, "server": server}));
        status["connection"] = match ws.connection() {
            Some(Connection::Online) => json!("online"),
            Some(Connection::Offline) => json!("offline"),
            None => Value::Null,
        };
        status["publish_line"] = open
            .then(|| ws.publish_line(cx).text())
            .map_or(Value::Null, Value::String);
    }
    status
}

#[cfg(feature = "server")]
fn shared_link_busy(ws: &Workspace, cx: &App) -> bool {
    ws.open_shared_view().is_some_and(|v| v.read(cx).busy())
}

#[cfg(not(feature = "server"))]
fn shared_link_busy(_: &Workspace, _: &App) -> bool {
    false
}

fn collection_json(ws: &Workspace) -> Value {
    match &ws.state.collection {
        Some(c) => json!({
            "name": ws.collection_title(),
            "root": c.root.display().to_string(),
        }),
        None => Value::Null,
    }
}

/// `args.path`: a folder's absolute path.
fn folder_arg(args: &Value) -> Result<PathBuf, String> {
    let text = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("path must be the folder's absolute path, e.g. /Users/me/payments-api")?;
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err(format!(
            "{text} isn't absolute: give the folder's full path, e.g. /Users/me/payments-api"
        ));
    }
    if path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(format!("{text}: give the folder's path without \"..\"."));
    }
    Ok(path)
}

/// A string argument that must be there.
#[cfg_attr(not(feature = "server"), allow(dead_code))]
fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} must be a non-empty string"))
}

/// Switching collections asks about unsaved edits first; a tool can't
/// answer that prompt, so it doesn't start it.
fn refuse_unsaved(ws: &Workspace) -> Result<(), String> {
    let dirty: Vec<String> = ws
        .state
        .open
        .iter()
        .filter(|d| d.is_dirty())
        .map(|d| d.rel_path.display().to_string())
        .collect();
    if dirty.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Unsaved changes in {}: save or discard them in the studio first.",
            dirty.join(", ")
        ))
    }
}

fn is_open(ws: &Workspace, dir: &Path) -> bool {
    ws.state.collection.as_ref().is_some_and(|c| c.root == dir)
}

fn open_collection(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let dir = folder_arg(args)?;
    if !dir.is_dir() {
        return Err(format!("{} isn't a folder on this Mac.", dir.display()));
    }
    refuse_unsaved(ws)?;
    // The sidebar's switch: open, then remember it as Open folder does.
    ws.switch_to(dir.clone(), window, cx);
    if !is_open(ws, &dir) {
        return Err(format!("Couldn't open {}.", dir.display()));
    }
    Ok(json!({ "collection": collection_json(ws) }))
}

fn new_collection(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    let dir = folder_arg(args)?;
    if holds_studio_state(ws.store.base(), &dir) {
        return Err(STATE_FOLDER_TEXT.into());
    }
    if dir.exists() && !dir.is_dir() {
        return Err(format!("{} isn't a folder.", dir.display()));
    }
    refuse_unsaved(ws)?;
    // The dialog's picker can make a folder; so does this. What this call
    // made goes again if the collection isn't made.
    let made = dir
        .ancestors()
        .take_while(|d| !d.exists())
        .last()
        .map(Path::to_path_buf);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    let created = crate::ui::new_dialog::starter_collection(&dir).and_then(|(file, text)| {
        ws.create_collection(dir.clone(), file.clone(), text, window, cx);
        match is_open(ws, &dir) {
            true => Ok(file),
            false => Err(format!(
                "Couldn't create a collection in {}.",
                dir.display()
            )),
        }
    });
    let file = match created {
        Ok(file) => file,
        Err(e) => {
            if let Some(made) = made {
                let _ = std::fs::remove_dir_all(made);
            }
            return Err(e);
        }
    };
    Ok(json!({
        "collection": collection_json(ws),
        "file": file.display().to_string(),
    }))
}

fn collection_settings(ws: &Workspace, cx: &App) -> Result<Value, String> {
    let c = ws
        .state
        .collection
        .as_ref()
        .ok_or("No collection is open.")?;
    let meta = ws.meta(cx);
    #[cfg_attr(not(feature = "server"), allow(unused_mut))]
    let mut out = json!({
        "name": ws.collection_title(),
        "folder": c.root.display().to_string(),
        "environment": ws.environment,
        "environments": ws.environments,
        "secret_names": meta.secret_names,
    });
    #[cfg(feature = "server")]
    {
        use crate::model::backend::CollectionSource;
        out["shared_by"] = json!(ws.shared_by());
        out["cloud"] = match (ws.cloud_source(cx), ws.publish_link(cx)) {
            (Some(s), _) => json!({
                "team": s.link.team,
                "slug": s.link.slug,
                "server": s.link.server,
                "source": match s.source {
                    CollectionSource::Cloud => "sync",
                    CollectionSource::Git => "publish",
                },
                "version": s.version,
                "owner": s.owner,
                "url": s.url,
            }),
            // Linked, the server not asked yet.
            (None, Some(link)) => json!({
                "team": link.team, "slug": link.slug, "server": link.server, "source": null,
            }),
            (None, None) => Value::Null,
        };
    }
    Ok(out)
}

fn update_collection_settings(
    args: &Value,
    ws: &mut Workspace,
    cx: &mut Context<Workspace>,
) -> Result<Value, String> {
    if ws.state.collection.is_none() {
        return Err("No collection is open.".into());
    }
    if args.get("name").is_some_and(|n| !n.is_null()) {
        return Err(NAME_IS_FOLDER.into());
    }
    let Some(names) = args.get("secret_names").filter(|n| !n.is_null()) else {
        return collection_settings(ws, cx);
    };
    let names: Vec<String> = names
        .as_array()
        .and_then(|a| {
            a.iter()
                .map(|n| n.as_str().map(|s| s.trim().to_string()))
                .collect()
        })
        .ok_or("secret_names must be an array of variable names")?;
    if let Some(bad) = names.iter().find(|n| n.is_empty()) {
        return Err(format!("{bad:?} isn't a variable name"));
    }
    // A name some environment keeps in the Keychain stays secret, as the
    // drawer keeps it: unmarked, its value would show.
    let collection = ws.state.collection.as_ref().map(|c| c.name.clone());
    let id = ws.meta(cx).id.clone();
    let kept: Vec<Value> = ws
        .meta(cx)
        .secret_names
        .iter()
        .filter(|n| !names.contains(n))
        .filter_map(|n| {
            let holders = keychain_holders(
                &*ws.secret_cache,
                collection.as_deref().unwrap_or_default(),
                &id,
                &ws.environments,
                n,
            );
            (!holders.is_empty()).then(|| {
                let envs: Vec<String> = holders.iter().map(|e| env_label(e)).collect();
                json!({"name": n, "reason": format!("in the Keychain for {}", envs.join(", "))})
            })
        })
        .collect();
    // Through the notes, as the drawer marks one: the workspace saves them
    // and every view re-reads its secret marks.
    edit_notes(&ws.notes, cx, |meta| {
        for gone in meta.secret_names.clone() {
            let keep = kept.iter().any(|k| k["name"] == gone.as_str());
            if !names.contains(&gone) && !keep {
                meta.set_secret(&gone, false);
            }
        }
        for name in &names {
            meta.set_secret(name, true);
        }
    });
    let mut out = collection_settings(ws, cx)?;
    if !kept.is_empty() {
        out["kept_secret"] = Value::Array(kept);
    }
    Ok(out)
}

/// The tools that need the server: Open from Cloud and shared links.
#[cfg(feature = "server")]
mod server {
    use super::*;
    use crate::model::backend::{CollectionSource, SharedCollection};
    use crate::model::collection_meta::CollectionMeta;
    use crate::model::publish::{CloudLink, PublishLine};
    use crate::ui::open_shared::{Step, sign_in_text};
    use crate::ui::sync::SyncLine;
    use gpui_kit::{AsyncWindowContext, WeakEntity};
    use std::time::{Duration, Instant};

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

    pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
        let timeout =
            json!({"type": "integer", "description": "Seconds to wait: default 60, at most 600"});
        vec![
            (
                ToolSpec {
                    name: "open_from_cloud",
                    description: "Opens one of your team's synced collections into a folder on \
                                  this Mac (empty or new; or the folder it already syncs to) and \
                                  waits for the first sync to fill it.",
                    input_schema: json!({"type": "object", "required": ["team", "slug", "path"],
                        "properties": {
                            "team": {"type": "string", "description": "The team's slug or name"},
                            "slug": {"type": "string", "description": "The collection's slug"},
                            "path": {"type": "string", "description": "The folder's absolute path"},
                            "timeout_secs": timeout.clone()}}),
                },
                open_from_cloud,
            ),
            (
                ToolSpec {
                    name: "open_shared_link",
                    description: "Adds your own copy of a shared collection from its link (as \
                                  Open a shared link does) and opens it. Shared copies live in \
                                  the studio's own folder. Pass the values the link asks for in \
                                  variables; secret ones go to the Keychain.",
                    input_schema: json!({"type": "object", "required": ["url"], "properties": {
                        "url": {"type": "string",
                            "description": "curl-runner://open?… or https://…/s/…"},
                        "variables": {"type": "object", "additionalProperties": {"type": "string"},
                            "description": "Values for the link's variables, by name"},
                        "timeout_secs": timeout}}),
                },
                open_shared_link,
            ),
        ]
    }

    fn open_from_cloud(
        args: &Value,
        ws: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> ToolOutcome {
        let checked = (|| {
            let (team, slug, dir) = (
                str_arg(args, "team")?,
                str_arg(args, "slug")?,
                folder_arg(args)?,
            );
            let account = ws
                .backend
                .account()
                .ok_or("Sign in first: Open from Cloud lists your teams' collections.")?;
            let teams: Vec<&str> = account.teams.iter().map(|t| t.slug.as_str()).collect();
            let team = account
                .teams
                .iter()
                .find(|t| t.slug == team || t.name == team)
                .ok_or_else(|| match teams.is_empty() {
                    true => "You're not in a team yet.".to_string(),
                    false => format!("You're not in {team}. Your teams: {}.", teams.join(", ")),
                })?
                .clone();
            if holds_studio_state(ws.store.base(), &dir) {
                return Err(STATE_FOLDER_TEXT.to_string());
            }
            if dir.exists() && !dir.is_dir() {
                return Err(format!("{} isn't a folder.", dir.display()));
            }
            refuse_unsaved(ws)?;
            Ok((team, slug.to_string(), dir))
        })();
        let (team, slug, dir) = match checked {
            Ok(v) => v,
            Err(e) => return ToolOutcome::Done(ToolResult::Error(e)),
        };
        let server = ws.backend.server().url().trim_end_matches('/').to_string();
        let team_slug = team.slug.clone();
        let listed =
            crate::ui::backend_call(cx, &ws.backend, move |b| b.team_collections(&team_slug));
        let limit = super::super::super::timeout(args);
        ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
            let deadline = cx.background_executor().now() + limit;
            let rows = match listed.await {
                Ok(rows) => rows,
                Err(e) => {
                    return ToolResult::Error(format!(
                        "Couldn't list {}'s collections: {e}",
                        team.name
                    ));
                }
            };
            let Some(row) = rows.iter().find(|c| c.slug == slug) else {
                let slugs: Vec<&str> = rows.iter().map(|c| c.slug.as_str()).collect();
                return ToolResult::Error(format!(
                    "{} has no collection {slug}. It has: {}.",
                    team.name,
                    if slugs.is_empty() {
                        "none".into()
                    } else {
                        slugs.join(", ")
                    }
                ));
            };
            if row.source == CollectionSource::Git {
                return ToolResult::Error(format!(
                    "{} is published from files: get it from its repo.",
                    row.name
                ));
            }
            let link = CloudLink {
                server,
                team: team.slug.clone(),
                slug,
            };
            let name = row.name.clone();
            let opened = this.update_in(cx, |ws, window, cx| {
                // Empty or new; or the folder that already syncs with it.
                let linked = ws
                    .store
                    .base()
                    .is_some_and(|b| CollectionMeta::load(b, &dir).cloud.as_ref() == Some(&link));
                let empty = std::fs::read_dir(&dir).map_or(true, |mut d| d.next().is_none());
                if !empty && !linked {
                    return Err(format!(
                        "{} isn't empty: choose an empty or new folder.",
                        dir.display()
                    ));
                }
                refuse_unsaved(ws)?;
                let parent = dir.parent().map_or_else(|| dir.clone(), Path::to_path_buf);
                ws.open_synced(link, name, Some(dir.clone()), parent, window, cx);
                match is_open(ws, &dir) {
                    true => Ok(()),
                    false => Err(format!("Couldn't open {}.", dir.display())),
                }
            });
            match opened {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return ToolResult::Error(e),
                Err(_) => return ToolResult::Error(CLOSED.into()),
            }
            // The first sync fills the folder.
            let line = until(&this, deadline, cx, |ws, _, _| {
                let line = ws.sync_line();
                let settled = if !ws.sync_on() {
                    true
                } else if !ws.cloud_synced() {
                    // Until the server says it syncs, unless it can't say.
                    matches!(
                        ws.publish.line,
                        Some(PublishLine::Unchecked(_) | PublishLine::SignIn)
                    )
                } else {
                    match line {
                        SyncLine::Syncing => false,
                        SyncLine::NotSynced => !ws.settings.sync.automatic,
                        _ => true,
                    }
                };
                settled.then(|| line.text(chrono::Utc::now()))
            })
            .await;
            into_result(line.and_then(|line| {
                this.update(
                    cx,
                    |ws, _| json!({"collection": collection_json(ws), "sync_line": line}),
                )
                .map_err(|_| CLOSED.to_string())
            }))
        }))
    }

    /// Where the flow stands once the link is resolved.
    enum Resolved {
        Failed(String),
        Existing(PathBuf),
        Review(Box<SharedCollection>, Vec<String>),
    }

    fn open_shared_link(
        args: &Value,
        ws: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> ToolOutcome {
        let url = match str_arg(args, "url") {
            Ok(url) => url.to_string(),
            Err(e) => return ToolOutcome::Done(ToolResult::Error(e)),
        };
        let values: Vec<(String, String)> = match args.get("variables") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Object(m)) => {
                let mut values = Vec::new();
                for (k, v) in m {
                    let Some(v) = v.as_str() else {
                        return ToolOutcome::Done(ToolResult::Error(format!(
                            "variables.{k} must be a string"
                        )));
                    };
                    values.push((k.clone(), v.to_string()));
                }
                values
            }
            Some(_) => {
                return ToolOutcome::Done(ToolResult::Error(
                    "variables must be an object of names to values".into(),
                ));
            }
        };
        // As the dialog's buttons: nothing new while one resolves or adds;
        // and a dialog the user is filling in isn't replaced.
        if let Some(view) = ws.open_shared_view() {
            let message = if view.read(cx).busy() {
                "A shared link is still opening or being added."
            } else {
                "The Open a shared link dialog is open in the studio: finish or close it first."
            };
            return ToolOutcome::Done(ToolResult::Ok(json!({"busy": true, "message": message})));
        }
        if let Err(e) = refuse_unsaved(ws) {
            return ToolOutcome::Done(ToolResult::Error(e));
        }
        let view = ws.open_shared(Some(url), window, cx).downgrade();
        let limit = super::super::super::timeout(args);
        ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
            let deadline = cx.background_executor().now() + limit;
            let added = add_link(&this, view.clone(), values, deadline, cx).await;
            // A failed call takes its dialog away if it is still the one on
            // top, unless an Add is still in flight or the link waits for
            // the user to sign in. (A landed Add closes it itself.)
            if added.is_err() {
                let _ = this.update_in(cx, |_, window, cx| {
                    if let Some(view) = view.upgrade() {
                        let v = view.read(cx);
                        let on_top =
                            v.focus.contains_focused(window, cx) || window.focused(cx).is_none();
                        if on_top && !v.busy() && v.needs_sign_in().is_none() {
                            view.update(cx, |v, cx| v.close(cx));
                        }
                    }
                });
            }
            into_result(added)
        }))
    }

    async fn add_link(
        ws: &WeakEntity<Workspace>,
        view: WeakEntity<crate::ui::open_shared::OpenSharedView>,
        values: Vec<(String, String)>,
        deadline: Instant,
        cx: &mut AsyncWindowContext,
    ) -> Result<Value, String> {
        const GONE: &str = "The Open a shared link dialog was closed.";
        let resolved = until(ws, deadline, cx, |_, window, cx| {
            let Some(view) = view.upgrade() else {
                return Some(Resolved::Failed(GONE.into()));
            };
            if view.read(cx).busy() {
                return None;
            }
            // Resolved, off the link field: the dialog holds the focus, as a
            // deep link's review does.
            if view.read(cx).step() != Step::Paste {
                view.read(cx).focus.clone().focus(window, cx);
            }
            let v = view.read(cx);
            Some(if let Some(e) = v.error() {
                Resolved::Failed(e.to_string())
            } else if let Some(link) = v.needs_sign_in() {
                Resolved::Failed(sign_in_text(link))
            } else if let Some(root) = v.existing() {
                Resolved::Existing(root.to_path_buf())
            } else if let (Some(shared), Step::Review) = (v.shared(), v.step()) {
                Resolved::Review(Box::new(shared.clone()), v.inputs())
            } else {
                Resolved::Failed("Couldn't open the link.".into())
            })
        })
        .await?;
        let (shared, inputs) = match resolved {
            Resolved::Failed(e) => return Err(e),
            // Already here: its `Open it`.
            Resolved::Existing(root) => {
                ws.update(cx, |_, cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |v, cx| v.open_existing(cx));
                    }
                })
                .map_err(|_| CLOSED.to_string())?;
                return ws
                    .update(cx, |ws, _| {
                        json!({
                            "already_added": true,
                            "opened": is_open(ws, &root),
                            "collection": collection_json(ws),
                        })
                    })
                    .map_err(|_| CLOSED.to_string());
            }
            Resolved::Review(shared, inputs) => (shared, inputs),
        };
        let unknown: Vec<&str> = values
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| !inputs.iter().any(|name| name == k))
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "{} doesn't ask for {}. It asks for: {}.",
                shared.name,
                unknown.join(", "),
                if inputs.is_empty() {
                    "nothing".into()
                } else {
                    inputs.join(", ")
                }
            ));
        }
        // Continue, fill the fields as typed, Add.
        let missing = ws
            .update_in(cx, |_, window, cx| {
                let view = view.upgrade()?;
                view.update(cx, |v, cx| {
                    v.continue_to_credentials(window, cx);
                    for (name, value) in &values {
                        v.fill(name, value, window, cx);
                    }
                });
                // As Add would wait for them.
                let missing = view.read(cx).missing(cx);
                if missing.is_empty() {
                    view.update(cx, |v, cx| v.add(window, cx));
                }
                Some(missing)
            })
            .map_err(|_| CLOSED.to_string())?
            .ok_or(GONE)?;
        if !missing.is_empty() {
            return Err(format!(
                "{} needs values for {}: pass them in variables.",
                shared.name,
                missing.join(", ")
            ));
        }
        // Added (the copy is recorded), or why not.
        let link = shared.link.clone();
        let root = until(ws, deadline, cx, |ws, _, cx| {
            let alive = view.upgrade();
            if let Some(view) = &alive {
                let v = view.read(cx);
                if v.busy() {
                    return None;
                }
                if let Some(e) = v.error() {
                    return Some(Err(e.to_string()));
                }
            }
            let base = ws.store.base().map(Path::to_path_buf);
            Some(
                crate::model::shared_copy::already_added(&*ws.backend, base.as_deref(), &link)
                    .ok_or_else(|| match alive {
                        Some(_) => "Couldn't add the copy.".to_string(),
                        None => GONE.to_string(),
                    }),
            )
        })
        .await??;
        ws.update(cx, |ws, _| {
            json!({
                "added": true,
                "name": shared.name,
                "from": shared.owner_org,
                "root": root.display().to_string(),
                "opened": is_open(ws, &root),
                "collection": collection_json(ws),
            })
        })
        .map_err(|_| CLOSED.to_string())
    }
}
