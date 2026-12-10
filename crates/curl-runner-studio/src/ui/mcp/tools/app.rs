//! Account and app-settings tools: signing in and out as Settings and the
//! sign-in screen do (without showing them), and the app settings as the
//! Settings pages change them. The assistant settings are the user's own:
//! never read, never written here.

#[cfg(test)]
mod tests;

use super::super::{ToolFn, ToolOutcome};
use super::done;
use crate::mcp::protocol::ToolSpec;
use crate::model::settings::{FONT_SIZES, Settings, TAB_SIZES, Theme};
use crate::ui::workspace::Workspace;
use gpui_kit::{Context, Window};
use serde_json::{Value, json};

#[cfg(feature = "server")]
use {
    super::{CLOSED, into_result, until},
    crate::mcp::protocol::ToolResult,
    crate::model::backend::Server,
    crate::ui::sign_in::{AssistantSignIn, begin_sign_in, sign_in_error},
    std::time::Duration,
};

/// The sections `update_app_settings` takes (the assistant's is the user's).
const SECTIONS: [&str; 4] = ["general", "editor", "appearance", "sync"];

pub const MCP_REFUSED: &str = "Only you can change AI assistant settings";

/// How long a sign-in waits for the browser, past which it stops waiting
/// (a callback after that still signs in, as it does without the tool).
#[cfg(feature = "server")]
const SIGN_IN_LIMIT: Duration = Duration::from_secs(600);

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    let section = |what: &str| json!({"type": "object", "description": what});
    #[allow(unused_mut)]
    let mut tools: Vec<(ToolSpec, ToolFn)> = vec![
        (
            spec(
                "app_settings",
                "The app settings as the Settings pages show them: general, editor, \
                 appearance and sync.",
                json!({"type": "object", "properties": {}}),
            ),
            |_, ws, _, _| done(Ok(settings_json(&ws.settings))),
        ),
        (
            spec(
                "update_app_settings",
                "Changes app settings as the Settings pages do, and answers as app_settings. \
                 Give only what changes, by section: general {reopen_last_collection}, \
                 editor {font_size 10-20, tab_size 2|4|8, word_wrap}, appearance {theme: dark}, \
                 sync {automatic, metered, check: one_minute|five_minutes|fifteen_minutes|\
                 on_open}. Unknown keys and wrong types are refused, and nothing is saved. \
                 AI assistant settings are only the user's to change.",
                json!({"type": "object", "properties": {
                    "general": section("{reopen_last_collection}"),
                    "editor": section("{font_size, tab_size, word_wrap}"),
                    "appearance": section("{theme}"),
                    "sync": section("{automatic, metered, check}")}}),
            ),
            update_app_settings,
        ),
    ];
    #[cfg(feature = "server")]
    {
        let timeout = |what: &str| {
            json!({"type": "number",
                "description": format!("Default 60, at most 600; {what} goes on past it")})
        };
        tools.push((
            spec(
                "sign_in",
                "Signs in to Cloud or a self-hosted server as Continue in browser does: the \
                 sign-in page opens in the system browser, and this waits until the person \
                 finishes there. server is \"cloud\" or the current server's URL (the current \
                 server by default; switching to another is only the person's). While a sign-in is in progress it answers busy.",
                json!({"type": "object", "properties": {
                    "server": {"type": "string",
                        "description": "\"cloud\", or the current server's URL"},
                    "timeout_secs": timeout("the sign-in")}}),
            ),
            sign_in,
        ));
        tools.push((
            spec(
                "sign_out",
                "Signs out of the current server, as Settings' Sign out does. Collections \
                 stay as they are; they stop syncing until you sign in again.",
                json!({"type": "object", "properties": {
                    "timeout_secs": timeout("the sign-out")}}),
            ),
            sign_out,
        ));
    }
    tools
}

/// The settings a client may see: everything but the assistant section.
fn settings_json(settings: &Settings) -> Value {
    let mut v = serde_json::to_value(settings).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("mcp");
    }
    v
}

/// An `mcp` key anywhere in what a client sent.
fn mentions_mcp(v: &Value) -> bool {
    match v {
        Value::Object(o) => o
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("mcp") || mentions_mcp(v)),
        Value::Array(a) => a.iter().any(mentions_mcp),
        _ => false,
    }
}

/// `current` with the partial `args` merged in, every key and type
/// checked and every value in the range the pages offer.
fn merged(current: &Settings, args: &Value) -> Result<Settings, String> {
    if mentions_mcp(args) {
        return Err(MCP_REFUSED.into());
    }
    let given = args.as_object().ok_or("Give the settings to change.")?;
    if let Some(key) = given.keys().find(|k| !SECTIONS.contains(&k.as_str())) {
        return Err(format!(
            "Unknown setting {key}. Sections: {}.",
            SECTIONS.join(", ")
        ));
    }
    let mut value = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let mut changed = false;
    for section in SECTIONS {
        let Some(change) = given.get(section) else {
            continue;
        };
        let change = change
            .as_object()
            .ok_or_else(|| format!("{section} must be an object"))?;
        let known = value[section].as_object().cloned().unwrap_or_default();
        for (key, new) in change {
            if !known.contains_key(key) {
                let names: Vec<&str> = known.keys().map(String::as_str).collect();
                return Err(format!(
                    "Unknown setting {section}.{key}. {section}: {}.",
                    names.join(", ")
                ));
            }
            value[section][key] = new.clone();
            // The key that doesn't fit is named, not serde's whole path.
            serde_json::from_value::<Settings>(value.clone())
                .map_err(|e| format!("{section}.{key}: {e}"))?;
            changed = true;
        }
    }
    if !changed {
        return Err("Give a setting to change.".into());
    }
    let settings: Settings = serde_json::from_value(value).map_err(|e| e.to_string())?;
    in_range(&settings)?;
    Ok(settings)
}

/// What the pages offer: values outside it would be clamped without a word.
fn in_range(s: &Settings) -> Result<(), String> {
    if !FONT_SIZES.contains(&s.editor.font_size) {
        return Err(format!(
            "editor.font_size must be {} to {}",
            FONT_SIZES.start(),
            FONT_SIZES.end()
        ));
    }
    if !TAB_SIZES.contains(&s.editor.tab_size) {
        return Err("editor.tab_size must be 2, 4 or 8".into());
    }
    if s.appearance.theme != Theme::Dark {
        return Err("appearance.theme must be dark: it's the only theme for now".into());
    }
    Ok(())
}

/// Saves through the Settings path, which feeds an open Settings page and
/// applies what changed. The assistant section is kept as it is.
fn update_app_settings(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let new = match merged(&ws.settings, args) {
        Ok(s) => s,
        Err(e) => return done(Err(e)),
    };
    ws.update_app_settings(
        move |s| {
            s.general = new.general;
            s.editor = new.editor;
            s.appearance = new.appearance;
            s.sync = new.sync;
        },
        window,
        cx,
    );
    done(Ok(settings_json(&ws.settings)))
}

/// `args.server`: the server to sign in to. Only the one the app uses or
/// curl-runner Cloud: choosing any other is the person's, on the sign-in
/// screen (the choice is saved at once).
#[cfg(feature = "server")]
fn server_arg(ws: &Workspace, args: &Value) -> Result<Server, String> {
    let current = ws.backend.server();
    if args.get("server").is_none_or(Value::is_null) {
        return Ok(current);
    }
    let text = super::str_arg(args, "server")?;
    let wanted = match text.eq_ignore_ascii_case("cloud") {
        true => Server::Cloud,
        false => Server::for_url(text),
    };
    match wanted == current || wanted == Server::Cloud {
        true => Ok(wanted),
        false => Err("Only you can switch servers: use the sign-in screen.".into()),
    }
}

#[cfg(feature = "server")]
fn signed_in_json(ws: &Workspace, already: bool) -> Value {
    let account = ws.backend.account();
    json!({
        "signed_in": account.is_some(),
        "already": already,
        "server": ws.backend.server().url().trim_end_matches('/'),
        "email": account.map(|a| a.email),
    })
}

/// Continue in browser, without the screen: the server is chosen, its
/// page opens in the browser and the callback finishes it. It goes on past
/// the call's timeout; until it ends another call answers busy.
#[cfg(feature = "server")]
fn sign_in(
    args: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let server = match server_arg(ws, args) {
        Ok(s) => s,
        Err(e) => return done(Err(e)),
    };
    if ws.assistant_sign_in.is_some() {
        return ToolOutcome::Done(ToolResult::Ok(json!({
            "busy": true,
            "message": "A sign-in is in progress: finish it in the browser.",
        })));
    }
    if ws.sign_in_shown() {
        return done(Err(
            "The sign-in screen is open: finish signing in there.".into()
        ));
    }
    if ws.backend.server() == server && ws.backend.account().is_some() {
        return done(Ok(signed_in_json(ws, true)));
    }
    ws.assistant_sign_in = Some(AssistantSignIn::Waiting);
    let begin = begin_sign_in(cx, &ws.backend, server);
    let deadline = cx.background_executor().now() + SIGN_IN_LIMIT;
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        let result: Result<Value, String> = async {
            let url = begin.await.map_err(|e| sign_in_error(&e))?;
            this.update_in(cx, |ws, window, cx| ws.open_sign_in_page(&url, window, cx))
                .map_err(|_| CLOSED.to_string())?
                .map_err(|e| sign_in_error(&e))?;
            until(&this, deadline, cx, |ws, _, _| {
                match &ws.assistant_sign_in {
                    Some(AssistantSignIn::Signed) => Some(Ok(signed_in_json(ws, false))),
                    Some(AssistantSignIn::Failed(e)) => Some(Err(e.clone())),
                    _ => None,
                }
            })
            .await
            .map_err(|_| "Timed out waiting for the browser: sign-in didn't finish.".to_string())?
        }
        .await;
        this.update(cx, |ws, _| ws.assistant_sign_in = None).ok();
        into_result(result)
    }))
}

/// Settings' Sign out: the session ends, sync and the chrome follow.
#[cfg(feature = "server")]
fn sign_out(
    _: &Value,
    ws: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    if ws.backend.account().is_none() {
        return done(Err("You're not signed in.".into()));
    }
    let server = ws.backend.server();
    let call = crate::ui::backend_call(cx, &ws.backend, {
        let server = server.clone();
        move |b| b.sign_out(server.url())
    });
    ToolOutcome::Wait(cx.spawn_in(window, async move |this, cx| {
        let result = call.await;
        let signed_out = this.update_in(cx, |ws, window, cx| {
            if result.is_ok() {
                ws.account_changed(window, cx);
                if let Some(view) = &ws.app_settings {
                    view.update(cx, |_, cx| cx.notify());
                }
            }
        });
        match (result, signed_out) {
            (_, Err(_)) => ToolResult::Error(CLOSED.into()),
            (Ok(()), Ok(())) => ToolResult::Ok(json!({
                "signed_out": true,
                "server": server.url().trim_end_matches('/'),
            })),
            (Err(e), Ok(())) => ToolResult::Error(format!("Couldn't sign out: {e}")),
        }
    }))
}
