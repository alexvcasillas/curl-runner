//! Cloud tools: publishing the open folder as the foot's Publish does once
//! it was published, its team sharing as the Share dialog changes it, and
//! received copies' updates as the banner's Update takes them. No dialog
//! opens; one that is open follows.

#[cfg(test)]
mod tests;

use super::super::{ToolFn, ToolOutcome};
use super::{done, root_of, str_arg};
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::model::backend::{Backend, BackendError, LinkAccess, ShareChange, TeamShare};
use crate::model::publish::CloudLink;
use crate::ui::publish::{CHECKS_NOTE, NO_TEAM_BODY, Published, changes_line, problems_title};
use crate::ui::share_cloud::{
    ENTRY_HELP, OFFLINE, RESTRICT_WARNING, ShareSetup, restricted_needs_team, valid_entry,
};
use crate::ui::update_banner::local_changes_text;
use crate::ui::workspace::Workspace;
use curl_runner_cloud_proto::{Plan, PublishStatus};
use futures::channel::oneshot;
use gpui_kit::{App, AsyncWindowContext, Context, Window};
use serde_json::{Value, json};
use std::sync::Arc;

const PUBLISHING: &str = "A publish is in progress: wait for it.";
const SHARING: &str = "A change to the sharing is in progress: wait for it.";
const UPDATING: &str = "An update is in progress: wait for it.";

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    let timeout = |what: &str| {
        json!({"type": "number",
            "description": format!("Default 60, at most 600; {what} goes on past it")})
    };
    let people =
        |what: &str| json!({"type": "array", "items": {"type": "string"}, "description": what});
    vec![
        (
            spec(
                "publish",
                "Publishes the open folder as a new version on Cloud (as Publish in the \
                 sidebar does once it was published), and waits for it. The same checks as \
                 curl-runner publish run first: when they find problems (YAML errors, a \
                 secret's value in a file), nothing is sent and the problems are listed. The \
                 first publish, which picks a team and a name, is the Publish dialog's. While \
                 a publish is in progress it answers busy.",
                json!({"type": "object", "properties": {
                    "timeout_secs": timeout("the publish")}}),
            ),
            publish,
        ),
        (
            spec(
                "share_status",
                "Who can open the published collection, as the Share dialog shows it: its \
                 access (off, public or restricted), link, and the people on its list.",
                json!({"type": "object", "properties": {
                    "timeout_secs": timeout("the request")}}),
            ),
            share_status,
        ),
        (
            spec(
                "update_share",
                "Changes the published collection's sharing as the Share dialog does: access \
                 first, then add_people, then remove_people; answers as share_status. People \
                 are added to a restricted share only (a Team plan's). Going from public to \
                 restricted cuts off anyone using the link who isn't on the list: it refuses \
                 unless confirm is true. While a change is in progress it answers busy.",
                json!({"type": "object", "properties": {
                    "access": {"type": "string", "enum": ["off", "public", "restricted"]},
                    "add_people": people(
                        "Emails (jane@globex.com) or domains (*@globex.com) to invite"),
                    "remove_people": people("Entries on the list to take off"),
                    "confirm": {"type": "boolean",
                        "description": "Make a public share restricted, cutting off people \
                                        who aren't on the list"},
                    "timeout_secs": timeout("the change")}}),
            ),
            update_share,
        ),
        (
            spec(
                "received_updates",
                "Every received (shared with you) copy: its name, who it's from, the version \
                 it holds, its folder, whether it's open, and the newer version offered, if \
                 one was found (with how many of its files you changed).",
                json!({"type": "object", "properties": {}}),
            ),
            |_, ws, _, _| done(Ok(received_json(ws))),
        ),
        (
            spec(
                "take_update",
                "Updates the open received copy to the version offered (as the banner's \
                 Update does) and waits for it: its files become the owner's; saved values \
                 stay. Refuses unsaved edits in the editor, and files you changed unless \
                 replace_changes is true. While an update is in progress it answers busy.",
                json!({"type": "object", "required": ["collection"], "properties": {
                    "collection": {"type": "string",
                        "description": "The copy's name or folder, as received_updates gives it"},
                    "replace_changes": {"type": "boolean",
                        "description": "Replace the files you changed in the copy"},
                    "timeout_secs": timeout("the update")}}),
            ),
            take_update,
        ),
    ]
}

fn busy(message: &str) -> ToolOutcome {
    ToolOutcome::Done(ToolResult::Ok(json!({"busy": true, "message": message})))
}

/// Where the open folder publishes, or why it doesn't, as the foot says.
fn publish_target(ws: &Workspace, cx: &App) -> Result<CloudLink, String> {
    root_of(ws)?;
    if ws.pull_only() {
        return Err(
            "A shared copy doesn't publish: Duplicate to my workspace makes one of your own."
                .into(),
        );
    }
    if !ws.publish_applies() {
        return Err("This server doesn't take publishes.".into());
    }
    let account = ws.backend.account().ok_or("Sign in to publish.")?;
    if account.teams.is_empty() {
        return Err(format!("You're not in a team yet. {NO_TEAM_BODY}"));
    }
    if ws.cloud_synced() {
        return Err("This collection syncs from the studio: sync_now sends its changes.".into());
    }
    ws.publish_link(cx).ok_or_else(|| {
        "This folder isn't on Cloud yet: its first publish picks a team and a name in the \
         Publish dialog."
            .into()
    })
}

/// Publish, the checks first; their problems come back instead of the
/// `Fix N problems` dialog. The upload goes on past the call's timeout.
fn publish(
    _: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let link = match publish_target(ws, cx) {
        Ok(link) => link,
        Err(e) => return done(Err(e)),
    };
    if ws.publish.publishing.is_some() || ws.publish.checking {
        return busy(PUBLISHING);
    }
    let (report, outcome) = oneshot::channel();
    let collection = format!("{}/{}", link.team, link.slug);
    ws.publish_linked(link, Some(report), window, cx);
    ToolOutcome::Wait(cx.spawn(async move |_, _| match outcome.await {
        Ok(Published::Done(r)) => ToolResult::Ok(json!({
            "published": true,
            "collection": collection,
            "version": r.version,
            "status": match r.status {
                PublishStatus::Created => "created",
                PublishStatus::Unchanged => "unchanged",
            },
            "message": match r.status {
                PublishStatus::Created => changes_line(&r),
                PublishStatus::Unchanged => format!("The folder matches version {}.", r.version),
            },
        })),
        Ok(Published::Problems(rows)) => {
            let problems: Vec<Value> = rows
                .iter()
                .map(|r| json!({"file": r.file, "text": r.text}))
                .collect();
            ToolResult::Ok(json!({
                "published": false,
                "message": format!("{}. {CHECKS_NOTE}", problems_title(rows.len())),
                "problems": problems,
            }))
        }
        Ok(Published::Failed(e)) => ToolResult::Error(format!("Couldn't publish: {e}")),
        Err(_) => ToolResult::Error("The publish stopped: the collection closed.".into()),
    }))
}

/// The open folder's sharing setup, or why there's none.
fn share_target(ws: &Workspace, cx: &App) -> Result<ShareSetup, String> {
    root_of(ws)?;
    ws.share_setup(cx)
        .ok_or_else(|| "This collection isn't published here: publish it before sharing it.".into())
}

fn access_name(access: LinkAccess) -> &'static str {
    match access {
        LinkAccess::Off => "off",
        LinkAccess::Public => "public",
        LinkAccess::Restricted => "restricted",
    }
}

fn share_json(link: &CloudLink, s: &TeamShare) -> Value {
    let people: Vec<Value> = s
        .entries
        .iter()
        .map(|e| {
            json!({
                "entry": e.entry,
                "kind": e.kind,
                "opened": e.opened,
                "invited_at": e.invited_at.to_rfc3339(),
            })
        })
        .collect();
    json!({
        "collection": format!("{}/{}", link.team, link.slug),
        "access": access_name(s.access),
        "link": s.link,
        "link_disabled": s.link_disabled,
        "expires_at": s.expires_at.map(|at| at.to_rfc3339()),
        "people": people,
        "listed": s.listed,
        "description": s.description,
    })
}

/// One backend call, off the UI thread.
async fn call<T: Send + 'static>(
    cx: &AsyncWindowContext,
    backend: &Arc<dyn Backend>,
    f: impl for<'b> FnOnce(&'b dyn Backend) -> crate::model::backend::BoxFut<'b, T> + Send + 'static,
) -> Result<T, BackendError> {
    let backend = backend.clone();
    cx.background_executor()
        .spawn(async move { f(&*backend).await })
        .await
}

/// The title bar's chip, and an open Share dialog, take `share`.
fn shared_as(ws: &mut Workspace, share: TeamShare, cx: &mut Context<Workspace>) {
    ws.publish.share = Some((share.access, share.entries.len()));
    if let Some(view) = ws.team_share_view() {
        view.update(cx, |v, cx| v.took(Ok(share), cx));
    }
    cx.notify();
}

fn share_status(
    _: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let setup = match share_target(ws, cx) {
        Ok(s) => s,
        Err(e) => return done(Err(e)),
    };
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        let (team, slug) = (setup.link.team.clone(), setup.link.slug.clone());
        match call(cx, &setup.backend, move |b| b.team_share(&team, &slug)).await {
            Ok(share) => {
                let out = share_json(&setup.link, &share);
                this.update(cx, |ws, cx| {
                    ws.publish.share = Some((share.access, share.entries.len()));
                    cx.notify();
                })
                .ok();
                ToolResult::Ok(out)
            }
            Err(e) => ToolResult::Error(format!("Couldn't read the sharing: {e}")),
        }
    }))
}

/// `args[key]`: a list of strings, if given.
fn list_arg(args: &Value, key: &str) -> Result<Vec<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.trim().to_lowercase())
                    .ok_or_else(|| format!("{key} must be a list of strings"))
            })
            .collect(),
        Some(_) => Err(format!("{key} must be a list of strings")),
    }
}

/// What `update_share` asks for, checked before anything is sent.
struct Wanted {
    access: Option<LinkAccess>,
    add: Vec<String>,
    remove: Vec<String>,
    confirm: bool,
}

fn wanted(args: &Value, setup: &ShareSetup) -> Result<Wanted, String> {
    let access = match args.get("access") {
        None | Some(Value::Null) => None,
        Some(_) => Some(match str_arg(args, "access")? {
            "off" => LinkAccess::Off,
            "public" => LinkAccess::Public,
            "restricted" => LinkAccess::Restricted,
            _ => return Err("access must be off, public or restricted".into()),
        }),
    };
    let add = list_arg(args, "add_people")?
        .into_iter()
        .map(|raw| valid_entry(&raw).ok_or_else(|| format!("{raw}: {ENTRY_HELP}")))
        .collect::<Result<Vec<_>, _>>()?;
    let remove = list_arg(args, "remove_people")?;
    if access.is_none() && add.is_empty() && remove.is_empty() {
        return Err("Give access, add_people or remove_people.".into());
    }
    // The dialog's Restricted is locked on a Free team.
    if access == Some(LinkAccess::Restricted) && setup.plan == Plan::Free {
        return Err(restricted_needs_team(&setup.team_name));
    }
    Ok(Wanted {
        access,
        add,
        remove,
        confirm: args.get("confirm").and_then(Value::as_bool) == Some(true),
    })
}

/// The changes, in the dialog's order: access, then people in, then
/// people out. What was done before a failure stays done.
async fn change_share(
    cx: &AsyncWindowContext,
    setup: &ShareSetup,
    want: Wanted,
) -> Result<(), String> {
    let (team, slug) = (setup.link.team.clone(), setup.link.slug.clone());
    let backend = &setup.backend;
    let (t, s) = (team.clone(), slug.clone());
    let current = call(cx, backend, move |b| b.team_share(&t, &s))
        .await
        .map_err(|e| format!("Couldn't read the sharing: {e}"))?;
    let access = want.access.filter(|a| *a != current.access);
    // The dialog's warning, with its Make restricted.
    if access == Some(LinkAccess::Restricted)
        && current.access == LinkAccess::Public
        && !want.confirm
    {
        return Err(format!(
            "{RESTRICT_WARNING} Pass confirm: true to make it restricted."
        ));
    }
    if !want.add.is_empty() && access.unwrap_or(current.access) != LinkAccess::Restricted {
        return Err(format!(
            "{slug} isn't restricted: people are added to a restricted share. Pass access: \
             restricted too."
        ));
    }
    let listed: Vec<&str> = current.entries.iter().map(|e| e.entry.as_str()).collect();
    if let Some(gone) = want.remove.iter().find(|r| !listed.contains(&r.as_str())) {
        return Err(match listed.is_empty() {
            true => format!("{gone} isn't on the list: it's empty."),
            false => format!("{gone} isn't on the list. On it: {}.", listed.join(", ")),
        });
    }
    if let Some(access) = access {
        let (t, s) = (team.clone(), slug.clone());
        let change = ShareChange {
            access: Some(access),
            ..Default::default()
        };
        call(cx, backend, move |b| b.change_team_share(&t, &s, change))
            .await
            .map_err(|e| format!("Couldn't change the access: {e}"))?;
    }
    for entry in want.add {
        let (t, s, e) = (team.clone(), slug.clone(), entry.clone());
        // Invited as the dialog invites, with an email.
        call(cx, backend, move |b| b.add_share_entry(&t, &s, &e, true))
            .await
            .map_err(|e| format!("Couldn't add {entry}: {e}"))?;
    }
    for entry in want.remove {
        let (t, s, e) = (team.clone(), slug.clone(), entry.clone());
        call(cx, backend, move |b| b.remove_share_entry(&t, &s, &e))
            .await
            .map_err(|e| format!("Couldn't remove {entry}: {e}"))?;
    }
    Ok(())
}

/// The Share dialog's changes, without it: an open one follows. One
/// change at a time, the dialog's included.
fn update_share(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let checked = share_target(ws, cx).and_then(|setup| {
        if setup.offline {
            return Err(OFFLINE.to_string());
        }
        let want = wanted(args, &setup)?;
        Ok((setup, want))
    });
    let (setup, want) = match checked {
        Ok(v) => v,
        Err(e) => return done(Err(e)),
    };
    let dialog_busy = ws.team_share_view().is_some_and(|v| v.read(cx).busy());
    if ws.publish.share_changing || dialog_busy {
        return busy(SHARING);
    }
    ws.publish.share_changing = true;
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        let changed = change_share(cx, &setup, want).await;
        // The sharing as it is now, whatever went through.
        let (team, slug) = (setup.link.team.clone(), setup.link.slug.clone());
        let now = call(cx, &setup.backend, move |b| b.team_share(&team, &slug)).await;
        this.update(cx, |ws, cx| {
            ws.publish.share_changing = false;
            if let Ok(share) = &now {
                shared_as(ws, share.clone(), cx);
            }
        })
        .ok();
        match (changed, now) {
            (Err(e), _) => ToolResult::Error(e),
            (Ok(()), Ok(share)) => ToolResult::Ok(share_json(&setup.link, &share)),
            (Ok(()), Err(e)) => {
                ToolResult::Error(format!("Changed, but couldn't read the sharing back: {e}"))
            }
        }
    }))
}

/// Every received copy, with the offer found for it.
fn received_json(ws: &Workspace) -> Value {
    let copies: Vec<Value> = ws
        .received_all
        .iter()
        .map(|r| {
            let token = r.share.link.key();
            let offer = ws.update_offers.get(&token).map(|o| {
                json!({
                    "version": o.version,
                    "published_at": o.published_at.to_rfc3339(),
                    "requests_changed": o.requests_changed,
                    "local_changes": o.local_changes,
                })
            });
            json!({
                "name": r.share.name,
                "from": r.share.team,
                "version": r.share.version,
                "root": r.root.display().to_string(),
                "open": is_open(ws, &token),
                "update": offer,
                "updating": ws.updating.as_deref() == Some(token.as_str()),
            })
        })
        .collect();
    json!({ "copies": copies })
}

/// The copy of `token` is the open collection.
fn is_open(ws: &Workspace, token: &str) -> bool {
    ws.received
        .as_ref()
        .is_some_and(|r| r.share.link.key() == token)
}

/// The banner's Update on the open copy, without its prompts: unsaved
/// edits are refused rather than asked about, files changed here need
/// `replace_changes`. The update goes on past the call's timeout.
fn take_update(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let checked = (|| {
        let wanted = str_arg(args, "collection")?;
        let found: Vec<_> = ws
            .received_all
            .iter()
            .filter(|r| r.share.name == wanted || r.root.display().to_string() == wanted)
            .collect();
        let copy = match found.as_slice() {
            [one] => (*one).clone(),
            [] => {
                let names: Vec<&str> = ws
                    .received_all
                    .iter()
                    .map(|r| r.share.name.as_str())
                    .collect();
                return Err(match names.is_empty() {
                    true => "There are no received copies.".to_string(),
                    false => format!(
                        "No received copy is {wanted}. Copies: {}.",
                        names.join(", ")
                    ),
                });
            }
            many => {
                let roots: Vec<String> =
                    many.iter().map(|r| r.root.display().to_string()).collect();
                return Err(format!(
                    "More than one copy is {wanted}: name its folder ({}).",
                    roots.join(", ")
                ));
            }
        };
        Ok(copy)
    })();
    let copy = match checked {
        Ok(c) => c,
        Err(e) => return done(Err(e)),
    };
    if ws.updating.is_some() {
        return busy(UPDATING);
    }
    let (name, token) = (copy.share.name.clone(), copy.share.link.key());
    if !ws
        .received
        .as_ref()
        .is_some_and(|r| r.share.link.key() == token && r.root == copy.root)
    {
        return done(Err(format!(
            "{name} isn't open: open it first (open_collection {}).",
            copy.root.display()
        )));
    }
    let Some(version) = ws.update_offers.get(&token).map(|o| o.version) else {
        return done(Err(format!(
            "No update is offered for {name}: it holds version {}.",
            copy.share.version
        )));
    };
    if ws.state.open.iter().any(|d| d.is_dirty()) {
        return done(Err(format!(
            "{name} has unsaved changes in the editor: save or discard them first."
        )));
    }
    // Counted again now, as Update does: the disk as it is.
    let changed = ws.recount_local_changes(&token);
    if let Some(text) = local_changes_text(changed)
        && args.get("replace_changes").and_then(Value::as_bool) != Some(true)
    {
        cx.notify();
        return done(Err(format!(
            "{text} Pass replace_changes: true to replace them."
        )));
    }
    let (report, outcome) = oneshot::channel();
    ws.apply_offer_now(&token, Some(report), window, cx);
    let from = copy.share.team.clone();
    ToolOutcome::Wait(cx.spawn(async move |_, _| match outcome.await {
        Ok(Ok(missing)) => ToolResult::Ok(json!({
            "collection": name,
            "from": from,
            "version": version,
            "needs_values": missing,
        })),
        Ok(Err(e)) => ToolResult::Error(format!("Couldn't update {name}: {e}")),
        Err(_) => ToolResult::Error(format!("The update of {name} didn't start.")),
    }))
}
