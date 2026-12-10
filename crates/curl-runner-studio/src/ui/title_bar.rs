//! The title bar: the app mark, the open collection, the search button
//! (opens the palette), the environment picker, Run collection and Run.

use super::app::{TITLE_BAR_HEIGHT, mono_font};
use super::color;
use super::icons::{self, glyph};
use super::inspector::env_label;
use super::settings_view::AppPage;
use super::workspace::Workspace;
use crate::model::run::RunTarget;
use gpui_kit::component::TitleBar;
use gpui_kit::component::select::Select;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// The SignIn board's title bar: only the window's name, centred.
pub(super) fn render_bare_title_bar() -> impl IntoElement {
    TitleBar::new()
        .h(px(TITLE_BAR_HEIGHT))
        .bg(color("bg-100"))
        .border_color(color("border-100"))
        .child(
            div()
                .flex_1()
                .flex()
                .justify_center()
                // Balances the traffic lights' inset, as the board does.
                .pr(px(TRAFFIC_LIGHTS_INSET))
                .text_size(px(12.))
                .text_color(color("text-secondary"))
                .child("curl-runner studio"),
        )
}

impl Workspace {
    pub(super) fn render_title_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let compact = is_compact(window.viewport_size().width.into());
        let collection = match self.collection_title() {
            Some(name) => div()
                .min_w_0()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .child(name),
            None => div()
                .text_color(color("text-secondary"))
                .child("No collection"),
        };
        TitleBar::new()
            .h(px(TITLE_BAR_HEIGHT))
            .bg(color("bg-100"))
            .border_color(color("border-100"))
            .child(
                // Equal flexible sides keep the search button centred.
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(13.))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .px(px(8.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("curl-runner studio"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(18.))
                            .text_color(color("border-200"))
                            .child("/"),
                    )
                    .child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            .px(px(8.))
                            .child(collection)
                            .children(self.render_shared_by_pill())
                            .children(self.render_shared_pill(cx))
                            .children(self.render_offline_pill())
                            .children(self.render_ai_pill(cx)),
                    ),
            )
            .child(self.render_search_button(cx))
            .child(
                // No `min_w_0`: this side never shrinks below its buttons,
                // the collection name gives way instead.
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(12.))
                    // Mirrors the Kit's traffic-light inset on the left.
                    .pl(px(if compact { 12. } else { TRAFFIC_LIGHTS_INSET }))
                    .pr(px(12.))
                    .children(self.render_environment_picker(!compact))
                    .children(self.render_run_collection(cx))
                    .child(self.render_run_button(cx))
                    .children(self.render_account_chip(cx)),
            )
    }

    /// A published folder's sharing chip (board ShareCloud), while it has
    /// a share. Opens Share.
    fn render_shared_pill(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.publish_applies() {
            return None;
        }
        let (access, people) = self.publish.share?;
        let text = super::share_cloud::chip_text(access, people)?;
        Some(
            pill("title-shared", text, "text-secondary", "border-200")
                .cursor_pointer()
                .hover(|s| s.bg(color("surface-100")))
                .on_click(cx.listener(|this, _, window, cx| this.open_team_share(window, cx)))
                .test_support(),
        )
    }

    /// A received copy's `Shared by Acme`: where it came from (it takes
    /// edits like any collection).
    fn render_shared_by_pill(&self) -> Option<impl IntoElement + use<>> {
        let org = self.shared_by()?;
        let text = format!("Shared by {org}");
        Some(
            pill_frame(
                "title-shared-by",
                text.clone(),
                "text-secondary",
                "border-200",
            )
            .flex()
            .items_center()
            .test_support()
            .child(text),
        )
    }

    /// The SyncConflict board's amber `Offline`, while sync can't reach
    /// the server.
    fn render_offline_pill(&self) -> Option<impl IntoElement + use<>> {
        (self.sync_on() && self.sync.offline).then(|| {
            pill(
                "title-offline",
                "Offline".into(),
                "warning",
                "warning-border",
            )
            .bg(color("warning-subtle"))
            .test_support()
        })
    }

    /// `AI connected`, while an assistant is approved. Opens Settings ›
    /// General, where it can be turned off.
    fn render_ai_pill(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        (super::mcp::approved_count(cx) > 0).then(|| {
            pill(
                "title-ai",
                "AI connected".into(),
                "text-secondary",
                "border-200",
            )
            .cursor_pointer()
            .hover(|s| s.bg(color("surface-100")))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_app_settings(AppPage::General, window, cx)
            }))
            .test_support()
        })
    }

    /// "Environment" and the picker, once a collection is open.
    fn render_environment_picker(&self, labelled: bool) -> Option<impl IntoElement + use<>> {
        let select = self.env_select.clone()?;
        // As wide as the longest name, like the board's native select.
        let longest = self
            .environments
            .iter()
            .map(|e| env_label(e).chars().count())
            .max()
            .unwrap_or(0) as f32;
        let width = (longest * ENV_CHAR_WIDTH + ENV_PICKER_CHROME).clamp(96., 200.);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .text_size(px(13.))
                .text_color(color("text-secondary"))
                .when(labelled, |d| d.child("Environment"))
                .child(
                    div().w(px(width)).text_color(color("text-primary")).child(
                        Select::new(&select)
                            .id("environment")
                            .h(px(32.))
                            .text_size(px(13.))
                            // The board's 12px chevron.
                            .icon(
                                glyph(icons::CHEVRON_DOWN)
                                    .size(px(12.))
                                    .text_color(color("text-secondary")),
                            )
                            .menu_width(px(width.max(160.))),
                    ),
                ),
        )
    }

    /// The board's outlined "Run collection".
    fn render_run_collection(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.state.collection.as_ref()?;
        Some(
            div()
                .id("run-collection")
                .flex()
                .flex_none()
                .items_center()
                .h(px(32.))
                .px(px(12.))
                .border_1()
                .border_color(color("border-200"))
                .rounded(px(6.))
                .bg(color("bg-100"))
                .text_size(px(13.))
                .text_color(color("text-primary"))
                .cursor_pointer()
                .hover(|s| s.bg(color("surface-100")))
                .child("Run collection")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.run(RunTarget::Collection, window, cx);
                })),
        )
    }

    /// "Search requests… ⌘K", opening the command palette.
    fn render_search_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("title-search")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .w(px(SEARCH_WIDTH))
            .h(px(32.))
            .pl(px(10.))
            .pr(px(8.))
            .border_1()
            .border_color(color("border-200"))
            .rounded(px(6.))
            .bg(color("bg-100"))
            .text_size(px(13.))
            .text_color(color("text-secondary"))
            .cursor_pointer()
            .hover(|s| s.bg(color("surface-100")))
            .child(glyph(icons::SEARCH).size(px(14.)).flex_none())
            .child(div().flex_1().child("Search requests…"))
            .child(
                div()
                    .flex_none()
                    .px(px(5.))
                    .border_1()
                    .border_color(color("border-200"))
                    .rounded(px(4.))
                    .font_family(mono_font())
                    .text_size(px(11.))
                    .child("⌘K"),
            )
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_palette(window, cx);
            }))
    }
}

/// A title-bar pill: 11px, fully rounded, `1px 8px`.
fn pill(id: &'static str, text: String, fg: &str, border: &str) -> Stateful<Div> {
    pill_frame(id, text.clone(), fg, border).child(text)
}

/// [`pill`] without its text, labelled `text`.
fn pill_frame(id: &'static str, text: String, fg: &str, border: &str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(text.clone())
        .flex_none()
        .px(px(8.))
        .py(px(1.))
        .border_1()
        .border_color(color(border))
        .rounded_full()
        .text_size(px(11.))
        .font_weight(FontWeight::NORMAL)
        .text_color(color(fg))
}

const SEARCH_WIDTH: f32 = 280.;
/// Below this window width the title bar drops the "Environment" label and
/// the mirrored inset, so Run collection and Run stay on screen.
const COMPACT_BELOW: f32 = 1200.;

pub(super) fn is_compact(width: f32) -> bool {
    width < COMPACT_BELOW
}

/// Geist at 13px averages about 7px a character.
const ENV_CHAR_WIDTH: f32 = 7.;
/// The board's select padding (10 + 28) and border.
const ENV_PICKER_CHROME: f32 = 40.;
/// The Kit title bar's left padding for the traffic lights on macOS.
const TRAFFIC_LIGHTS_INSET: f32 = 80.;

#[cfg(test)]
mod tests {
    #[test]
    fn title_bar_is_compact_in_small_windows() {
        assert!(super::is_compact(960.));
        assert!(!super::is_compact(1440.));
    }
}
