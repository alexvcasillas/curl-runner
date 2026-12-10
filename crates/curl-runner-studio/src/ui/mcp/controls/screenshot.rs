//! `ui_screenshot`: the workspace window, or one of its dialogs, as a PNG.
//! GPUI renders the frame's scene into one of the window's own Metal
//! drawables and reads it back without presenting it
//! (`Window::render_to_image`, gpui `test-support`): no screen capture, so
//! no Screen Recording permission.

use super::elements::{self, ONLY_YOU, Query};
use super::render_frame;
use base64::Engine as _;
use gpui_kit::base::test_support::snapshots;
use gpui_kit::{App, Bounds, Pixels, Window};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder as _, RgbaImage};
use serde_json::Value;

/// The window (or the dialog `window` names) as drawn now: a base64 PNG
/// at the display's pixel density.
pub fn shoot(args: &Value, window: &mut Window, cx: &mut App) -> Result<String, String> {
    let query = Query::parse(args, false)?;
    render_frame(window, cx);
    let snaps = snapshots(window);
    query.check_window(&snaps)?;
    if elements::shows_approval(&snaps) {
        return Err(ONLY_YOU.into());
    }
    let image = window
        .render_to_image()
        .map_err(|e| format!("Couldn't capture the window: {e}"))?;
    let image = match query.area(&snaps) {
        Some(area) => crop(&image, area, window.scale_factor()),
        None => image,
    };
    encode(&image)
}

/// `area`, in window points, cut out of a frame drawn at `scale`.
fn crop(image: &RgbaImage, area: Bounds<Pixels>, scale: f32) -> RgbaImage {
    let edge = |v: Pixels, max: u32| ((f32::from(v) * scale).round().max(0.) as u32).min(max);
    let (w, h) = image.dimensions();
    let x = edge(area.origin.x, w);
    let y = edge(area.origin.y, h);
    let right = edge(area.origin.x + area.size.width, w);
    let bottom = edge(area.origin.y + area.size.height, h);
    image::imageops::crop_imm(image, x, y, right - x, bottom - y).to_image()
}

fn encode(image: &RgbaImage) -> Result<String, String> {
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Couldn't encode the screenshot: {e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(png))
}

#[cfg(test)]
mod tests {
    use super::super::super::ToolOutcome;
    use super::super::super::tools::tools;
    use crate::mcp::protocol::ToolResult;
    use crate::model::backend::test_backend;
    use crate::ui::state::StateStore;
    use crate::ui::workspace::{Workspace, test_secrets};
    use base64::Engine as _;
    use gpui_kit::base::TestSupportExt as _;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::{
        AppContext as _, Bounds, HeadlessAppContext, InteractiveElement as _, NoopTextSystem,
        ParentElement as _, Point, WindowBounds, WindowOptions, div, px, size,
    };
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    /// Width and height from a PNG's IHDR chunk.
    fn png_size(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
        assert_eq!(&png[12..16], b"IHDR");
        let word = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        (word(16), word(20))
    }

    #[test]
    fn screenshot_is_a_png_of_the_window_size() {
        // A test platform whose windows draw through Metal, offscreen.
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(NoopTextSystem::new()),
            Arc::new(()),
            gpui_kit::platform::current_headless_renderer,
        );
        let state = tempfile::tempdir().unwrap();
        let store = StateStore::at(state.path());
        let (window, ws) = cx.update(|cx| {
            gpui_kit::init(cx);
            super::super::super::super::app::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(800.), px(500.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Workspace::new(None, store, test_secrets(), test_backend(), window, cx))
            })
            .unwrap()
        });
        cx.run_until_parked();

        let call = |cx: &mut HeadlessAppContext, args: Value| {
            let tool = tools()
                .iter()
                .find(|(spec, _)| spec.name == "ui_screenshot")
                .expect("ui_screenshot is registered")
                .1;
            let slot = Rc::new(RefCell::new(None));
            let outcome = cx
                .update_window(window, |_, window, cx| {
                    ws.update(cx, |ws, cx| tool(&args, ws, window, cx))
                })
                .unwrap();
            match outcome {
                ToolOutcome::Done(r) => *slot.borrow_mut() = Some(r),
                ToolOutcome::Wait(task) => {
                    let s = slot.clone();
                    cx.update(|cx| cx.spawn(async move |_| *s.borrow_mut() = Some(task.await)))
                        .detach();
                }
            }
            cx.run_until_parked();
            slot.take().expect("ui_screenshot answered")
        };

        let (want_w, want_h) = cx
            .update_window(window, |_, window, _| {
                let scale = window.scale_factor();
                let s = window.viewport_size();
                (
                    (f32::from(s.width) * scale) as u32,
                    (f32::from(s.height) * scale) as u32,
                )
            })
            .unwrap();
        assert_eq!((want_w, want_h), (1600, 1000), "a 2x display");
        let shoot = |cx: &mut HeadlessAppContext, args: Value| match call(cx, args) {
            ToolResult::Png(data) => base64::engine::general_purpose::STANDARD
                .decode(data)
                .unwrap(),
            other => panic!("expected a PNG, got {other:?}"),
        };
        let png = shoot(&mut cx, json!({}));
        assert_eq!(png_size(&png), (want_w, want_h));
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        let first = decoded.get_pixel(0, 0);
        assert!(
            decoded.pixels().any(|p| p != first),
            "the window drew something, not one flat colour"
        );

        assert_eq!(
            call(&mut cx, json!({"window": "dialog-3"})),
            ToolResult::Error("No window named \"dialog-3\". Open: main".into())
        );
        assert_eq!(
            call(&mut cx, json!({"window": "mcp-approval"})),
            ToolResult::Error(super::ONLY_YOU.into())
        );

        // A dialog's name gives just the dialog.
        cx.update_window(window, |_, window, cx| {
            window.open_dialog(cx, |d, _, _| d.title("Probe").child("Here"));
        })
        .unwrap();
        cx.run_until_parked();
        let dialog = png_size(&shoot(&mut cx, json!({"window": "dialog-0"})));
        assert_eq!(dialog, (896, 156), "the 448x78 panel at 2x");

        // A frame that draws any of the approval prompt is never captured.
        cx.update_window(window, |_, window, cx| {
            window.close_dialog(cx);
            window.open_dialog(cx, |d, _, _| {
                d.child(div().id("mcp-approval").test_support().child("Allow once"))
            });
        })
        .unwrap();
        cx.run_until_parked();
        for args in [json!({}), json!({"window": "dialog-1"})] {
            assert_eq!(
                call(&mut cx, args),
                ToolResult::Error(super::ONLY_YOU.into())
            );
        }
    }
}
