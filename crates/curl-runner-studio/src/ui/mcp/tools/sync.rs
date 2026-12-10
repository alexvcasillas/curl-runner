//! Cloud sync tools: Sync now, the footer's sync state, and the conflict
//! screen's Keep mine, Take theirs and Keep both, without opening the
//! screen (one that is open follows). Conflict paths are relative to the
//! collection, as the other tools' are.

#[cfg(test)]
mod tests;

use super::super::{ToolFn, ToolOutcome};
use super::{done, into_result, rel_arg, root_of, shown, str_arg, until};
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::model::backend::Conflict;
use crate::model::conflict::Choice;
use crate::ui::sync::SyncLine;
use crate::ui::workspace::Workspace;
use gpui_kit::{Context, Window};
use serde_json::{Value, json};

const SYNCING: &str = "A sync is in progress: wait for it.";
const CHOICES: [(&str, Choice); 3] = [
    ("keep_mine", Choice::KeepMine),
    ("take_theirs", Choice::TakeTheirs),
    ("keep_both", Choice::KeepBoth),
];

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    let timeout = json!({"type": "number", "description": "Default 60, at most 600; the sync \
                                                           goes on past it"});
    vec![
        (
            spec(
                "sync_now",
                "Syncs the open collection with Cloud at once (as Sync now does) and waits for \
                 it, then answers as sync_state. While a sync is in progress it answers busy. \
                 When every synced file was removed here, it refuses unless confirm_deletions \
                 is true, which deletes them on the server.",
                json!({"type": "object", "properties": {
                    "confirm_deletions": {"type": "boolean",
                        "description": "When every synced file was removed here (emptied in \
                                        sync_state), delete them all on the server too"},
                    "timeout_secs": timeout.clone()}}),
            ),
            sync_now,
        ),
        (
            spec(
                "sync_state",
                "The open collection's sync as the sidebar's footer shows it: its line, the \
                 changes waiting, when it last synced, the conflicts to resolve, and whether \
                 every synced file was removed here (emptied).",
                json!({"type": "object", "properties": {}}),
            ),
            |_, ws, _, _| done(Ok(state_json(ws))),
        ),
        (
            spec(
                "resolve_conflict",
                "Resolves a sync conflict as the conflict screen's buttons do: keep_mine pushes \
                 your version, take_theirs writes the server's over yours (or removes yours when \
                 the server deleted it), keep_both keeps yours and saves theirs next to it as \
                 <name>.server.yaml. Refuses a file with unsaved edits in the editor.",
                json!({"type": "object", "required": ["path", "choice"], "properties": {
                    "path": {"type": "string",
                        "description": "The conflict's file, relative to the collection's folder"},
                    "choice": {"type": "string", "enum": ["keep_mine", "take_theirs", "keep_both"]},
                    "timeout_secs": timeout}}),
            ),
            resolve_conflict,
        ),
    ]
}

/// The footer's state; conflicts by path, with what each offers.
fn state_json(ws: &Workspace) -> Value {
    let conflicts: Vec<Value> = ws.sync.conflicts.iter().map(conflict_json).collect();
    let mut out = json!({
        "line": ws.sync_line().text(chrono::Utc::now()),
        "pending": ws.sync.pending,
        "last_synced": ws.last_synced().map(|at| at.to_rfc3339()),
        "conflicts": conflicts,
        "emptied": ws.sync.emptied,
    });
    if let Some(e) = ws.sync_failed() {
        out["error"] = json!(e);
    }
    out
}

fn conflict_json(c: &Conflict) -> Value {
    let kind = if c.local_deleted {
        "deleted_here"
    } else if c.server_deleted {
        "deleted_on_server"
    } else {
        "changed_on_both_sides"
    };
    let choices: Vec<&str> = CHOICES
        .iter()
        .filter(|(_, choice)| choice.offered(c))
        .map(|(name, _)| *name)
        .collect();
    json!({
        "path": shown(&c.rel),
        "kind": kind,
        "by": c.server_author,
        "choices": choices,
    })
}

/// Refuses a collection that doesn't sync both ways, as the footer says.
fn check_syncs(ws: &Workspace) -> Result<(), String> {
    root_of(ws)?;
    match ws.sync_line() {
        SyncLine::LocalOnly => Err(
            "This collection doesn't sync: sign in, go online, and open \
                                    one synced with Cloud."
                .into(),
        ),
        SyncLine::NotLinked => {
            Err("This shared copy isn't linked to a share: it doesn't sync.".into())
        }
        _ => Ok(()),
    }
}

fn busy() -> ToolOutcome {
    ToolOutcome::Done(ToolResult::Ok(json!({"busy": true, "message": SYNCING})))
}

/// Sync now, waited on until nothing is in flight. The sync goes on past
/// the call's timeout; until it ends another call answers busy.
fn sync_now(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    if let Err(e) = check_syncs(ws) {
        return done(Err(e));
    }
    if ws.sync.running {
        return busy();
    }
    // The footer's gate before every synced file is deleted on the server.
    if ws.sync.emptied && args.get("confirm_deletions").and_then(Value::as_bool) != Some(true) {
        return done(Err(format!(
            "{}: pass confirm_deletions: true to delete them on the server.",
            SyncLine::AllRemoved.text(chrono::Utc::now())
        )));
    }
    ws.sync_now(window, cx);
    if !ws.sync.running {
        return done(Err(format!(
            "The sync didn't start: {}.",
            ws.sync_line().text(chrono::Utc::now())
        )));
    }
    let deadline = cx.background_executor().now() + super::super::timeout(args);
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        into_result(
            until(&this, deadline, cx, |ws, _, _| {
                ws.sync_settled().then(|| state_json(ws))
            })
            .await,
        )
    }))
}

/// The conflict screen's choice on `path`'s conflict, without its
/// prompts: an explicit call is the answer to Take theirs' delete
/// question; unsaved edits are refused rather than asked about.
fn resolve_conflict(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let checked = (|| {
        check_syncs(ws)?;
        let rel = rel_arg(ws, args, "path")?;
        let name = str_arg(args, "choice")?;
        let choice = CHOICES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, c)| *c)
            .ok_or("choice must be keep_mine, take_theirs or keep_both")?;
        Ok((rel, name.to_string(), choice))
    })();
    let (rel, name, choice) = match checked {
        Ok(v) => v,
        Err(e) => return done(Err(e)),
    };
    if ws.sync.running {
        return busy();
    }
    let path = shown(&rel);
    let Some(c) = ws.sync.conflicts.iter().find(|c| c.rel == rel).cloned() else {
        let listed: Vec<String> = ws.sync.conflicts.iter().map(|c| shown(&c.rel)).collect();
        return done(Err(match listed.is_empty() {
            true => format!("No conflict on {path}: there are none."),
            false => format!("No conflict on {path}. Conflicts: {}.", listed.join(", ")),
        }));
    };
    if !choice.offered(&c) {
        return done(Err(format!(
            "{} deleted {path} on the server: keep_mine or take_theirs.",
            c.server_author
        )));
    }
    if let Some(ix) = ws.state.position(&rel)
        && ws.state.open[ix].is_dirty()
    {
        return done(Err(format!(
            "{path} has unsaved changes in the editor: save or discard them first."
        )));
    }
    // Writing the file reloads its tab; the focus stays where it is.
    let resolved = ws.resolve_sync_conflict(c, choice, true, window, cx);
    let deadline = cx.background_executor().now() + super::super::timeout(args);
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        if let Err(e) = resolved.await {
            return ToolResult::Error(e);
        }
        // The sync the last resolution starts, and the base written.
        into_result(
            until(&this, deadline, cx, |ws, _, _| {
                ws.sync_settled()
                    .then(|| json!({"path": path, "choice": name, "sync": state_json(ws)}))
            })
            .await,
        )
    }))
}
