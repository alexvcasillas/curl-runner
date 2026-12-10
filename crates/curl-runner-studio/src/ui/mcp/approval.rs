//! Asking the user whether a client may control the studio: one dialog at a
//! time, the rest queue behind it. The answer goes to
//! [`super::McpHost::resolve_approval`], which tells this layer to settle.

use super::{Decision, McpHost, host};
use crate::mcp::protocol::ClientInfo;
use crate::mcp::socket::Peer;
use crate::ui::color;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::VecDeque;
use std::time::Duration;

/// An unanswered prompt denies after this long.
const TIMEOUT: Duration = Duration::from_secs(120);

/// A connection waiting on an answer.
struct Pending {
    /// The host's server generation: a stale answer is ignored.
    token: u64,
    conn: u64,
    title: String,
    body: String,
}

struct Showing {
    token: u64,
    conn: u64,
    /// Dropped with the prompt, which stops the clock.
    _timer: Task<()>,
}

#[derive(Default)]
struct Approvals {
    queue: VecDeque<Pending>,
    showing: Option<Showing>,
}

impl Global for Approvals {}

/// `conn` sent `initialize` as `client` and isn't always allowed: ask, now
/// or when the prompts ahead of it are answered.
pub fn request(token: u64, conn: u64, client: &ClientInfo, peer: &Peer, cx: &mut App) {
    #[cfg(test)]
    cx.default_global::<testing::Log>().asked.push(conn);
    let program = peer
        .exe
        .as_ref()
        .map_or_else(|| "Unknown program".to_owned(), |p| p.display().to_string());
    let pending = Pending {
        token,
        conn,
        title: format!("Allow {} to control curl-runner studio?", client.name),
        body: format!(
            "{program} wants full control: it can run requests, edit files, sync, \
             publish and share as you."
        ),
    };
    let a = cx.default_global::<Approvals>();
    a.queue.push_back(pending);
    if a.showing.is_none() {
        show_next(cx);
    }
}

/// `conn` is answered or gone: its prompt, shown or queued, goes away and
/// the next one shows. Never touches the workspace, so it is safe while
/// that is borrowed.
pub fn settled(token: u64, conn: u64, cx: &mut App) {
    let a = cx.default_global::<Approvals>();
    a.queue.retain(|p| !(p.token == token && p.conn == conn));
    if a.showing
        .take_if(|s| s.token == token && s.conn == conn)
        .is_some()
    {
        close_dialog(cx);
        show_next(cx);
    }
}

/// The setting went off: no question stays open.
pub fn dismiss(cx: &mut App) {
    #[cfg(test)]
    {
        cx.default_global::<testing::Log>().dismissed += 1;
    }
    let a = cx.default_global::<Approvals>();
    a.queue.clear();
    if a.showing.take().is_some() {
        close_dialog(cx);
    }
}

/// Closes the open prompt once the current effect ends: this can run inside
/// a window or workspace update.
fn close_dialog(cx: &mut App) {
    let Some(window) = host(cx).map(|h| h.window) else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| window.close_dialog(cx));
    });
}

/// Shows the first queued prompt, with its clock running.
fn show_next(cx: &mut App) {
    let Some(p) = cx.default_global::<Approvals>().queue.pop_front() else {
        return;
    };
    let Some(window) = host(cx).map(|h| h.window) else {
        return;
    };
    let (token, conn) = (p.token, p.conn);
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(TIMEOUT).await;
        cx.update(|cx| McpHost::resolve_approval(token, conn, Decision::Deny, cx));
    });
    cx.default_global::<Approvals>().showing = Some(Showing {
        token,
        conn,
        _timer: timer,
    });
    cx.defer(move |cx| {
        let opened = window.update(cx, |_, window, cx| open(p, window, cx));
        if opened.is_err() {
            McpHost::resolve_approval(token, conn, Decision::Deny, cx);
        }
    });
}

fn open(p: Pending, window: &mut Window, cx: &mut App) {
    let (token, conn) = (p.token, p.conn);
    let answer = move |decision| {
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            McpHost::resolve_approval(token, conn, decision, cx)
        }
    };
    window.open_dialog(cx, move |dialog, _, _| {
        // No Esc, backdrop or close button: only an answer (or the clock)
        // ends the question.
        dialog
            .w(px(480.))
            .keyboard(false)
            .overlay_closable(false)
            .close_button(false)
            .title(p.title.clone())
            .child(
                div()
                    .id("mcp-approval")
                    .test_support()
                    .aria_label(format!("{} {}", p.title, p.body))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .text_color(color("text-secondary"))
                            .child(p.body.clone()),
                    )
                    .child(
                        DialogFooter::new()
                            .child(
                                Button::new("mcp-deny")
                                    .ghost()
                                    .label("Deny")
                                    .on_click(answer(Decision::Deny)),
                            )
                            .child(
                                Button::new("mcp-allow-once")
                                    .label("Allow once")
                                    .on_click(answer(Decision::AllowOnce)),
                            )
                            .child(
                                Button::new("mcp-allow-always")
                                    .primary()
                                    .label("Always allow")
                                    .on_click(answer(Decision::AlwaysAllow)),
                            ),
                    ),
            )
    });
}

#[cfg(test)]
pub mod testing {
    /// What the host asked for.
    #[derive(Default)]
    pub struct Log {
        pub asked: Vec<u64>,
        pub dismissed: usize,
    }

    impl gpui_kit::Global for Log {}
}
