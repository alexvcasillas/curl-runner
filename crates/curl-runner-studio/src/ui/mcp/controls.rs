//! The `ui_*` tools: read and drive the workspace window as the UI tests do,
//! through GPUI's element registry and `Window::dispatch_event`. Built only
//! with the `mcp-controls` feature (dev and E2E verification builds): the
//! registry exists only with gpui-kit's `test-support`.
//!
//! Each tool acts on the host's workspace window, never on another one (the
//! approval prompt is its own window), and leaves out anything inside
//! `mcp-approval` all the same.

mod elements;
mod screenshot;
#[cfg(test)]
mod tests;

use super::{ToolFn, ToolOutcome};
use crate::mcp::protocol::{ToolResult, ToolSpec};
use crate::ui::workspace::Workspace;
use elements::{Found, Query};
use gpui_kit::base::test_support::snapshots;
use gpui_kit::{
    App, AsyncWindowContext, Context, InputEvent as _, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ScrollDelta, ScrollEvent, Window, point, px,
};
use serde_json::{Value, json};
use std::time::Duration;

const CLOSED: &str = "curl-runner studio's window is closed";
/// How often `ui_wait_for` looks again.
const POLL: Duration = Duration::from_millis(50);
/// How long a click looks for a system dialog it opened: AppKit builds a
/// file picker on a later run-loop turn, never within the click itself.
const PICKER_WAIT: Duration = Duration::from_millis(300);

pub fn tools() -> Vec<(ToolSpec, ToolFn)> {
    let window = json!({"type": "string",
        "description": "\"main\" (default) or an open dialog's name, e.g. \"dialog-0\""});
    let id = json!({"description": "The element's id: a string, a number, or [name, number]"});
    let scope = json!({"type": "array",
        "description": "Ids of ancestors, outermost first, to tell apart elements sharing an id"});
    let timeout_secs = json!({"type": "number", "description": "Default 60, at most 600"});
    let spec = |name, description, schema: Value| ToolSpec {
        name,
        description,
        input_schema: schema,
    };
    vec![
        (
            spec(
                "ui_snapshot",
                "Every element of a window as drawn now: id path, role, label, value, state, bounds.",
                json!({"type": "object", "properties": {
                    "window": window, "scope": scope, "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| on_window(args, window, cx, snapshot),
        ),
        (
            spec(
                "ui_screenshot",
                "A window as drawn now, as a PNG; a dialog's name gives just that dialog.",
                json!({"type": "object", "properties": {
                    "window": window,
                    "scale": {"enum": [1, 2],
                        "description": "Pixels per point: 1 (default) or 2 (a Retina display's own)"},
                    "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| {
                let args = args.clone();
                ToolOutcome::Wait(cx.spawn_in(window, async move |_, cx| {
                    let shot = cx.update(|window, cx| {
                        let shot = screenshot::shoot(&args, window, cx);
                        window.refresh();
                        shot
                    });
                    let shot = match shot {
                        Ok(Ok(shot)) => shot,
                        Ok(Err(e)) => return ToolResult::Error(e),
                        Err(_) => return ToolResult::Error(CLOSED.into()),
                    };
                    match cx
                        .background_executor()
                        .spawn(async move { shot.png() })
                        .await
                    {
                        Ok(png) => ToolResult::Png(png),
                        Err(e) => ToolResult::Error(e),
                    }
                }))
            },
        ),
        (
            spec(
                "ui_click",
                "Clicks an element at its centre. Returns it as drawn after the click, and \
                 whether a system dialog (a file picker) is now open.",
                json!({"type": "object", "required": ["id"], "properties": {
                    "id": id, "scope": scope, "window": window,
                    "button": {"enum": ["left", "right"]},
                    "count": {"enum": [1, 2]},
                    "modifiers": {"type": "array", "items": {"enum": ["cmd", "shift", "alt", "ctrl", "fn"]}},
                    "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| {
                let args = args.clone();
                ToolOutcome::Wait(cx.spawn_in(window, async move |_, cx| {
                    into_result(click_then_look(&args, cx).await)
                }))
            },
        ),
        (
            spec(
                "ui_hover",
                "Moves the pointer over an element.",
                json!({"type": "object", "required": ["id"],
                    "properties": {"id": id, "scope": scope, "window": window,
                        "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| on_window(args, window, cx, hover),
        ),
        (
            spec(
                "ui_scroll",
                "Scrolls over an element by dx, dy pixels (GPUI's sign: positive dy moves the \
                 content down, towards the top).",
                json!({"type": "object", "required": ["id", "dx", "dy"], "properties": {
                    "id": id, "scope": scope, "window": window,
                    "dx": {"type": "number"}, "dy": {"type": "number"},
                    "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| on_window(args, window, cx, scroll),
        ),
        (
            spec(
                "ui_type",
                "Types text into the focused element, one character at a time.",
                json!({"type": "object", "required": ["text"],
                    "properties": {"text": {"type": "string"}, "window": window,
                        "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| on_window(args, window, cx, type_text),
        ),
        (
            spec(
                "ui_press",
                "Presses keys in GPUI's notation, space-separated: \"cmd-s\", \"enter\", \
                 \"cmd-shift-n escape\".",
                json!({"type": "object", "required": ["keys"],
                    "properties": {"keys": {"type": "string"}, "window": window,
                        "timeout_secs": timeout_secs}}),
            ),
            |args, _, window, cx| on_window(args, window, cx, press),
        ),
        (
            spec(
                "ui_wait_for",
                "Waits until a visible element with this id and/or label is drawn, or, with \
                 gone, until none is.",
                json!({"type": "object", "properties": {
                    "id": id, "label": {"type": "string"}, "gone": {"type": "boolean"},
                    "window": window, "timeout_secs": timeout_secs}}),
            ),
            wait_for,
        ),
    ]
}

/// Runs `act` on the window once the workspace is no longer borrowed:
/// drawing and dispatching reach the workspace's own views.
fn on_window(
    args: &Value,
    window: &Window,
    cx: &mut Context<Workspace>,
    act: fn(&Value, &mut Window, &mut App) -> Result<Value, String>,
) -> ToolOutcome {
    let args = args.clone();
    ToolOutcome::Wait(cx.spawn_in(window, async move |_, cx| {
        into_result(act_now(&args, cx, act))
    }))
}

fn act_now(
    args: &Value,
    cx: &mut AsyncWindowContext,
    act: fn(&Value, &mut Window, &mut App) -> Result<Value, String>,
) -> Result<Value, String> {
    cx.update(|window, cx| {
        let result = act(args, window, cx);
        // Our frames were never shown: draw the next one on screen.
        window.refresh();
        result
    })
    .unwrap_or_else(|_| Err(CLOSED.into()))
}

/// Clicks, then gives a system dialog the click opens up to
/// [`PICKER_WAIT`] to show.
async fn click_then_look(args: &Value, cx: &mut AsyncWindowContext) -> Result<Value, String> {
    let mut out = act_now(args, cx, click)?;
    let deadline = cx.background_executor().now() + PICKER_WAIT;
    let open = loop {
        if cx.update(|_, cx| system_dialog_open(cx)).unwrap_or(false) {
            break true;
        }
        if cx.background_executor().now() >= deadline {
            break false;
        }
        cx.background_executor().timer(POLL).await;
    };
    out["system_dialog_open"] = json!(open);
    Ok(out)
}

/// `studio_status`'s view of the windows, from a fresh frame: the names
/// `ui_*` tools take and whether a system dialog holds the keyboard.
pub(super) fn open_windows(window: &mut Window, cx: &mut App) -> Value {
    render_frame(window, cx);
    let windows = elements::window_names(&snapshots(window));
    window.refresh();
    json!({"windows": windows, "system_dialog_open": system_dialog_open(cx)})
}

fn into_result(result: Result<Value, String>) -> ToolResult {
    match result {
        Ok(v) => ToolResult::Ok(v),
        Err(e) => ToolResult::Error(e),
    }
}

/// Lays out and paints a frame, so the registry holds what is drawn now.
fn render_frame(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
}

fn snapshot(args: &Value, window: &mut Window, cx: &mut App) -> Result<Value, String> {
    let query = Query::parse(args, false)?;
    render_frame(window, cx);
    let snaps = snapshots(window);
    query.check_window(&snaps)?;
    Ok(json!({
        "window": query.window_name(),
        "windows": elements::window_names(&snaps),
        "system_dialog_open": system_dialog_open(cx),
        "elements": elements::list(&snaps, &query),
    }))
}

/// The visible element `args` name, from a fresh frame.
fn target(args: &Value, window: &mut Window, cx: &mut App) -> Result<Found, String> {
    let query = Query::parse(args, true)?;
    render_frame(window, cx);
    let snaps = snapshots(window);
    query.check_window(&snaps)?;
    let found = query.find(&snaps)?;
    if !found.snapshot.visible() {
        return Err(format!("{} is not visible", query.id_text()));
    }
    Ok(found)
}

fn click(args: &Value, window: &mut Window, cx: &mut App) -> Result<Value, String> {
    let button = match args.get("button").and_then(Value::as_str) {
        None | Some("left") => MouseButton::Left,
        Some("right") => MouseButton::Right,
        Some(other) => {
            return Err(format!(
                "button must be \"left\" or \"right\", not {other:?}"
            ));
        }
    };
    let count = match args.get("count").and_then(Value::as_u64) {
        None | Some(1) => 1,
        Some(2) => 2,
        Some(n) => return Err(format!("count must be 1 or 2, not {n}")),
    };
    let modifiers = parse_modifiers(args.get("modifiers"))?;
    let found = target(args, window, cx)?;
    let position = found.snapshot.bounds().center();
    let previous = window.modifiers();
    change_modifiers(window, modifiers, cx);
    move_pointer(window, position, modifiers, cx);
    for click_count in 1..=count {
        mouse(window, position, button, click_count, modifiers, true, cx);
        mouse(window, position, button, click_count, modifiers, false, cx);
    }
    change_modifiers(window, previous, cx);
    Ok(json!({ "clicked": found.after(window) }))
}

fn hover(args: &Value, window: &mut Window, cx: &mut App) -> Result<Value, String> {
    let found = target(args, window, cx)?;
    move_pointer(
        window,
        found.snapshot.bounds().center(),
        window.modifiers(),
        cx,
    );
    Ok(json!({ "hovered": found.after(window) }))
}

fn scroll(args: &Value, window: &mut Window, cx: &mut App) -> Result<Value, String> {
    let delta = |k: &str| {
        args.get(k)
            .and_then(Value::as_f64)
            .map(|v| px(v as f32))
            .ok_or_else(|| format!("{k} must be a number of pixels"))
    };
    let (dx, dy) = (delta("dx")?, delta("dy")?);
    let found = target(args, window, cx)?;
    let position = found.snapshot.bounds().center();
    let modifiers = window.modifiers();
    move_pointer(window, position, modifiers, cx);
    window.dispatch_event(
        ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(dx, dy)),
            modifiers,
            ..Default::default()
        }
        .to_platform_input(),
        cx,
    );
    render_frame(window, cx);
    Ok(json!({ "scrolled": found.after(window) }))
}

fn type_text(args: &Value, window: &mut Window, cx: &mut App) -> Result<Value, String> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or("text must be a string")?;
    focus_window(args, window, cx)?;
    let os = cx.platform_info().os;
    for c in text.chars() {
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        let mut key =
            Keystroke::parse_with_os(s, os).map_err(|e| format!("can't type {c:?}: {e}"))?;
        key.key_char = Some(s.to_owned());
        window.dispatch_keystroke(key, cx);
        render_frame(window, cx);
    }
    Ok(json!({ "typed": text.chars().count() }))
}

fn press(args: &Value, window: &mut Window, cx: &mut App) -> Result<Value, String> {
    let keys = args
        .get("keys")
        .and_then(Value::as_str)
        .ok_or("keys must be a string, e.g. \"cmd-s\"")?;
    let os = cx.platform_info().os;
    let keys = keys
        .split_whitespace()
        .map(|k| Keystroke::parse_with_os(k, os).map_err(|e| format!("{k:?}: {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    if keys.is_empty() {
        return Err("keys must name at least one key, e.g. \"cmd-s\"".into());
    }
    focus_window(args, window, cx)?;
    for key in &keys {
        press_key(window, key.clone(), cx);
        render_frame(window, cx);
    }
    Ok(json!({ "pressed": keys.len() }))
}

/// Keys go wherever focus is; `window` only has to name an open one.
fn focus_window(args: &Value, window: &mut Window, cx: &mut App) -> Result<(), String> {
    let query = Query::parse(args, false)?;
    render_frame(window, cx);
    query.check_window(&snapshots(window))
}

fn wait_for(
    args: &Value,
    _: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolOutcome {
    let parsed = Query::parse_wait(args);
    let limit = super::timeout(args);
    ToolOutcome::Wait(cx.spawn_in(window, async move |_, cx| {
        let query = match parsed {
            Ok(q) => q,
            Err(e) => return ToolResult::Error(e),
        };
        into_result(poll(&query, limit, cx).await)
    }))
}

async fn poll(
    query: &Query,
    limit: Duration,
    cx: &mut AsyncWindowContext,
) -> Result<Value, String> {
    // The window must be open when the wait starts; after that, a dialog
    // that closed holds nothing.
    cx.update(|window, cx| {
        render_frame(window, cx);
        query.check_window(&snapshots(window))
    })
    .map_err(|_| CLOSED.to_owned())??;
    let deadline = cx.background_executor().now() + limit;
    loop {
        let seen = cx
            .update(|window, cx| {
                render_frame(window, cx);
                let found = query.first_visible(&snapshots(window));
                window.refresh();
                found
            })
            .map_err(|_| CLOSED.to_owned())?;
        match (seen, query.gone) {
            (Some(element), false) => return Ok(json!({ "found": element })),
            (None, true) => return Ok(json!({ "gone": true })),
            _ => {}
        }
        if cx.background_executor().now() >= deadline {
            return Err(format!("Timed out after {}s", limit.as_secs_f64()));
        }
        cx.background_executor().timer(POLL).await;
    }
}

fn parse_modifiers(v: Option<&Value>) -> Result<Modifiers, String> {
    let mut m = Modifiers::default();
    let Some(v) = v else { return Ok(m) };
    let names = v.as_array().ok_or("modifiers must be an array")?;
    for name in names {
        match name.as_str() {
            Some("cmd" | "command") => m.platform = true,
            Some("shift") => m.shift = true,
            Some("alt" | "option") => m.alt = true,
            Some("ctrl" | "control") => m.control = true,
            Some("fn") => m.function = true,
            _ => {
                return Err(format!(
                    "unknown modifier {name}: use cmd, shift, alt, ctrl or fn"
                ));
            }
        }
    }
    Ok(m)
}

// The input sequences below follow `gpui_kit::test`, on the live window.

fn change_modifiers(window: &mut Window, modifiers: Modifiers, cx: &mut App) {
    if window.modifiers() != modifiers {
        let capslock = window.capslock();
        window.dispatch_event(
            ModifiersChangedEvent {
                modifiers,
                capslock,
            }
            .to_platform_input(),
            cx,
        );
        render_frame(window, cx);
    }
}

fn move_pointer(window: &mut Window, position: Point<Pixels>, modifiers: Modifiers, cx: &mut App) {
    window.dispatch_event(
        MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }
        .to_platform_input(),
        cx,
    );
    render_frame(window, cx);
}

fn mouse(
    window: &mut Window,
    position: Point<Pixels>,
    button: MouseButton,
    click_count: usize,
    modifiers: Modifiers,
    down: bool,
    cx: &mut App,
) {
    let event = if down {
        MouseDownEvent {
            button,
            position,
            modifiers,
            click_count,
            first_mouse: false,
        }
        .to_platform_input()
    } else {
        MouseUpEvent {
            button,
            position,
            modifiers,
            click_count,
        }
        .to_platform_input()
    };
    window.dispatch_event(event, cx);
    render_frame(window, cx);
}

fn press_key(window: &mut Window, key: Keystroke, cx: &mut App) {
    // Enter and Tab run their bindings only: no text on top.
    let key = if matches!(key.key.as_str(), "enter" | "tab") {
        window.dispatch_event(
            KeyDownEvent {
                keystroke: key.clone(),
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input(),
            cx,
        );
        key
    } else {
        let key = key.with_simulated_ime();
        window.dispatch_keystroke(key.clone(), cx);
        key
    };
    // Buttons act on key-up: always finish the pair.
    window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
}

/// A native window (a file picker, an alert) holds the keyboard: the app is
/// frontmost and its key window isn't one of GPUI's.
#[cfg(not(test))]
fn system_dialog_open(_: &App) -> bool {
    native::file_picker_open()
}

/// Test windows have no AppKit behind them: a test opens a "system dialog"
/// at a time of its choosing with [`testing::SystemDialogAt`].
#[cfg(test)]
fn system_dialog_open(cx: &App) -> bool {
    cx.try_global::<testing::SystemDialogAt>()
        .is_some_and(|at| cx.background_executor().now() >= at.0)
}

#[cfg(test)]
pub mod testing {
    /// A system dialog shows from this time on.
    pub struct SystemDialogAt(pub std::time::Instant);

    impl gpui_kit::Global for SystemDialogAt {}
}

#[cfg(not(test))]
mod native {
    use std::ffi::{CStr, c_void};

    type Id = *mut c_void;

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_getClass(name: *const std::ffi::c_char) -> Id;
        fn sel_registerName(name: *const std::ffi::c_char) -> Id;
        fn objc_msgSend();
    }

    /// Whether any of the app's windows is a visible file picker
    /// (`NSOpenPanel` is an `NSSavePanel`). GPUI shows pickers with
    /// `beginWithCompletionHandler`, not modally, and an inactive app has no
    /// key window, so this looks through `[NSApp windows]` rather than at
    /// the key window. Main thread only (tools run there).
    pub fn file_picker_open() -> bool {
        // SAFETY: plain AppKit messages on the main thread, each cast to its
        // exact signature; every pointer is checked before it is messaged.
        unsafe {
            let send: unsafe extern "C" fn(Id, Id) -> Id =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let count: unsafe extern "C" fn(Id, Id) -> usize =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let at: unsafe extern "C" fn(Id, Id, usize) -> Id =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let ask: unsafe extern "C" fn(Id, Id) -> i8 =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let is_kind: unsafe extern "C" fn(Id, Id, Id) -> i8 =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let sel = |name: &CStr| sel_registerName(name.as_ptr());
            let ns_app = objc_getClass(c"NSApplication".as_ptr());
            let panel = objc_getClass(c"NSSavePanel".as_ptr());
            if ns_app.is_null() || panel.is_null() {
                return false;
            }
            let app = send(ns_app, sel(c"sharedApplication"));
            if app.is_null() {
                return false;
            }
            let windows = send(app, sel(c"windows"));
            if windows.is_null() {
                return false;
            }
            (0..count(windows, sel(c"count"))).any(|i| {
                let w = at(windows, sel(c"objectAtIndex:"), i);
                !w.is_null()
                    && is_kind(w, sel(c"isKindOfClass:"), panel) != 0
                    && ask(w, sel(c"isVisible")) != 0
            })
        }
    }
}
