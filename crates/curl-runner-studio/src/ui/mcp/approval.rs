//! Asking the user whether a client may control the studio: one dialog at a
//! time, the rest queue behind it. The answer goes to
//! [`super::McpHost::resolve_approval`], which tells this layer to settle.

use super::{Decision, McpHost, host};
use crate::mcp::protocol::ClientInfo;
use crate::mcp::socket::Peer;
use crate::ui::color;
use futures::channel::oneshot;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::prelude::*;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// An unanswered prompt denies after this long.
const TIMEOUT: Duration = Duration::from_secs(120);

/// A connection waiting on an answer.
#[derive(Clone)]
struct Pending {
    /// The host's server generation: a stale answer is ignored.
    token: u64,
    conn: u64,
    title: String,
    body: String,
}

/// The shown prompt's dialog. The dialog stack closes only its newest
/// dialog, so closing ours means checking it is that one.
#[derive(Clone)]
struct Slot {
    /// Tracks focus inside our dialog, to tell whether it is on top.
    focus: FocusHandle,
    /// A close was issued: never issue a second, it would hit another dialog.
    closed: Rc<Cell<bool>>,
}

impl Slot {
    /// The window's focus sits on our dialog (or above it), not on a dialog
    /// opened over it.
    fn on_top(&self, window: &Window, cx: &App) -> bool {
        window
            .focused(cx)
            .is_some_and(|f| f.contains(&self.focus, window))
    }

    /// Closes our dialog if it is the newest, once; otherwise leaves it for
    /// its inert builder to close when it becomes the newest.
    fn close_if_top(&self, window: &mut Window, cx: &mut App) {
        if !self.closed.get() && self.on_top(window, cx) {
            self.closed.set(true);
            window.close_dialog(cx);
        }
    }
}

struct Showing {
    /// Tells this prompt's dialog from an older one still on screen.
    serial: u64,
    pending: Pending,
    slot: Slot,
    /// Dropped with the prompt, which stops the clock.
    _timer: Task<()>,
}

#[derive(Default)]
struct Approvals {
    queue: VecDeque<Pending>,
    showing: Option<Showing>,
    serial: u64,
}

impl Global for Approvals {}

/// Sends when dropped: the dialog's builder is gone, however it went.
struct Gone(Option<oneshot::Sender<()>>);

impl Drop for Gone {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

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
    if let Some(s) = a
        .showing
        .take_if(|s| s.pending.token == token && s.pending.conn == conn)
    {
        retire(s.slot.clone(), cx);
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
        retire(s.slot, cx);
    }
}

/// Takes the prompt's dialog down once the current effect ends (this can
/// run inside a window or workspace update), without closing a dialog that
/// isn't ours.
fn retire(slot: Slot, cx: &mut App) {
    let Some(window) = host(cx).map(|h| h.window) else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| slot.close_if_top(window, cx));
    });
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
    let a = cx.default_global::<Approvals>();
    a.serial += 1;
    let serial = a.serial;
    let slot = Slot {
        focus: cx.focus_handle(),
        closed: Rc::new(Cell::new(false)),
    };
    cx.default_global::<Approvals>().showing = Some(Showing {
        serial,
        pending: p,
        slot,
        _timer: timer,
    });
    open(serial, cx);
}

/// Opens the dialog of the prompt `serial` once the current effect ends. If
/// another flow closes it while it is still the question, it opens again.
fn open(serial: u64, cx: &mut App) {
    let Some(window) = host(cx).map(|h| h.window) else {
        return;
    };
    cx.defer(move |cx| {
        let Some((p, slot)) = cx
            .default_global::<Approvals>()
            .showing
            .as_ref()
            .filter(|s| s.serial == serial)
            .map(|s| (s.pending.clone(), s.slot.clone()))
        else {
            return;
        };
        let (token, conn) = (p.token, p.conn);
        let (tx, gone) = oneshot::channel();
        let guard = Rc::new(Gone(Some(tx)));
        let opened = window.update(cx, |_, window, cx| {
            build(serial, p, slot, guard, window, cx)
        });
        if opened.is_err() {
            return McpHost::resolve_approval(token, conn, Decision::Deny, cx);
        }
        cx.spawn(async move |cx| {
            let _ = gone.await;
            cx.update(|cx| {
                let current = cx
                    .default_global::<Approvals>()
                    .showing
                    .as_ref()
                    .is_some_and(|s| s.serial == serial && !s.slot.closed.get());
                if current {
                    open(serial, cx);
                }
            });
        })
        .detach();
    });
}

fn build(serial: u64, p: Pending, slot: Slot, guard: Rc<Gone>, window: &mut Window, cx: &mut App) {
    let (token, conn) = (p.token, p.conn);
    let answer = move |decision| {
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            McpHost::resolve_approval(token, conn, decision, cx)
        }
    };
    window.open_dialog(cx, move |dialog, window, cx| {
        let _alive = &guard;
        let current = cx
            .try_global::<Approvals>()
            .and_then(|a| a.showing.as_ref())
            .is_some_and(|s| s.serial == serial);
        if !current {
            // Settled while another dialog sat on top: nothing to see or
            // press, gone as soon as it is the newest.
            if slot.on_top(window, cx) {
                let slot = slot.clone();
                window.defer(cx, move |window, cx| slot.close_if_top(window, cx));
            }
            return dialog
                .overlay(false)
                .keyboard(false)
                .overlay_closable(false)
                .close_button(false)
                .w(px(0.))
                .invisible();
        }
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
                    .track_focus(&slot.focus)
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
