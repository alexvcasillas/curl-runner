//! Asking the user whether a client may control the studio: a small window
//! of its own, one at a time, the rest queue behind it. It is a window, not
//! a dialog, so it is closed by its handle and never touches another flow's
//! dialogs. The answer goes to [`super::McpHost::resolve_approval`], which
//! tells this layer to settle.

use super::{Decision, McpHost, host, one_line};
use crate::mcp::protocol::ClientInfo;
use crate::mcp::socket::Peer;
use crate::ui::color;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::collections::VecDeque;
use std::time::Duration;

/// An unanswered prompt denies after this long.
const TIMEOUT: Duration = Duration::from_secs(120);
/// Allow once and Always allow ignore clicks this long after the prompt
/// opens, so a click meant for another window can't allow a client. Deny
/// answers at once.
pub const ARM_AFTER: Duration = Duration::from_millis(500);
const WIDTH: f32 = 480.;
const HEIGHT: f32 = 190.;

/// A connection waiting on an answer.
#[derive(Clone)]
struct Pending {
    /// The host's server generation: a stale answer is ignored.
    token: u64,
    conn: u64,
    title: String,
    body: String,
    /// Offers Always allow: only a client with a name can be remembered.
    rememberable: bool,
}

struct Showing {
    pending: Pending,
    /// `None` until the window is open (it opens once the current effect
    /// ends).
    window: Option<AnyWindowHandle>,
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
    let program = peer.exe.as_ref().map_or_else(
        || "Unknown program".to_owned(),
        |p| one_line(&p.to_string_lossy()),
    );
    let name = shown_name(&client.name);
    let pending = Pending {
        token,
        conn,
        rememberable: name.is_some(),
        title: format!(
            "Allow {} to control curl-runner studio?",
            name.as_deref().unwrap_or("Unknown client")
        ),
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

/// A client's name as the prompt shows it: one short line, `None` when
/// nothing is left of it.
fn shown_name(name: &str) -> Option<String> {
    Some(one_line(name).trim().to_owned()).filter(|n| !n.is_empty())
}

/// Whether "Always allow" may remember `name`: never a name the prompt
/// shows as Unknown client.
pub fn rememberable(name: &str) -> bool {
    shown_name(name).is_some()
}

/// `conn` is answered or gone: its prompt, shown or queued, goes away and
/// the next one shows. Never touches the workspace, so it is safe while
/// that is borrowed.
pub fn settled(token: u64, conn: u64, cx: &mut App) {
    let a = cx.default_global::<Approvals>();
    a.queue.retain(|p| !(p.token == token && p.conn == conn));
    if let Some(s) = a
        .showing
        .take_if(|s| s.pending.token == token && s.pending.conn == conn)
    {
        close(s.window, cx);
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
    if let Some(s) = a.showing.take() {
        close(s.window, cx);
    }
}

/// Closes the prompt's own window once the current effect ends (this can
/// run inside a window or workspace update).
fn close(window: Option<AnyWindowHandle>, cx: &mut App) {
    let Some(window) = window else { return };
    // Not a `defer`: when the close button asked, the window must outlive
    // the rest of that call.
    cx.spawn(async move |cx| {
        cx.update(|cx| {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        });
    })
    .detach();
}

/// Shows the first queued prompt, with its clock running.
fn show_next(cx: &mut App) {
    let Some(p) = cx.default_global::<Approvals>().queue.pop_front() else {
        return;
    };
    let (token, conn) = (p.token, p.conn);
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(TIMEOUT).await;
        cx.update(|cx| McpHost::resolve_approval(token, conn, Decision::Deny, cx));
    });
    cx.default_global::<Approvals>().showing = Some(Showing {
        pending: p,
        window: None,
        _timer: timer,
    });
    cx.defer(move |cx| open(token, conn, cx));
}

/// Opens the window of the prompt for `conn`, unless it settled meanwhile.
fn open(token: u64, conn: u64, cx: &mut App) {
    let Some(p) = cx
        .default_global::<Approvals>()
        .showing
        .as_ref()
        .filter(|s| s.pending.token == token && s.pending.conn == conn)
        .map(|s| s.pending.clone())
    else {
        return;
    };
    // On the workspace's display.
    let display = host(cx)
        .map(|h| h.window)
        .and_then(|w| {
            w.update(cx, |_, window, cx| window.display(cx))
                .ok()
                .flatten()
        })
        .map(|d| d.id());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display,
            size(px(WIDTH), px(HEIGHT)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(p.title.clone().into()),
            ..Default::default()
        }),
        is_resizable: false,
        is_minimizable: false,
        // Above the workspace, which clicking must not put in front of a
        // question whose clock is running.
        kind: WindowKind::PopUp,
        focus: true,
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        // The title bar's close button answers Deny.
        window.on_window_should_close(cx, move |_, cx| {
            McpHost::resolve_approval(token, conn, Decision::Deny, cx);
            true
        });
        cx.new(|cx| Prompt::new(p, cx))
    });
    match opened {
        Ok((window, _)) => {
            if let Some(s) = cx.default_global::<Approvals>().showing.as_mut() {
                s.window = Some(window);
            }
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        Err(e) => {
            log::warn!("couldn't show the MCP approval prompt: {e}");
            McpHost::resolve_approval(token, conn, Decision::Deny, cx);
        }
    }
}

/// The prompt window's content.
struct Prompt {
    p: Pending,
    /// Set [`ARM_AFTER`] after opening; until then only Deny answers.
    armed: bool,
    _arm: Task<()>,
}

impl Prompt {
    fn new(p: Pending, cx: &mut Context<Self>) -> Self {
        let arm = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ARM_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                this.armed = true;
                cx.notify();
            });
        });
        Self {
            p,
            armed: false,
            _arm: arm,
        }
    }
}

impl Render for Prompt {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (token, conn, armed) = (self.p.token, self.p.conn, self.armed);
        let answer = move |decision| {
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                // Deny is never a risk to answer early.
                if armed || decision == Decision::Deny {
                    McpHost::resolve_approval(token, conn, decision, cx)
                }
            }
        };
        // Only an answer (or the clock, or the close button) ends the
        // question: nothing binds Esc.
        div()
            .id("mcp-approval")
            .test_support()
            .aria_label(format!("{} {}", self.p.title, self.p.body))
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .p(px(20.))
            .bg(color("bg-100"))
            .text_color(color("text-primary"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_size(px(15.)).child(self.p.title.clone()))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(color("text-secondary"))
                            .child(self.p.body.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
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
                    .when(self.p.rememberable, |row| {
                        row.child(
                            Button::new("mcp-allow-always")
                                .primary()
                                .label("Always allow")
                                .on_click(answer(Decision::AlwaysAllow)),
                        )
                    }),
            )
    }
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
