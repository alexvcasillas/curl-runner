//! The tool tests' window: a workspace on a temporary collection, and
//! calling tools on it as the host does.

use super::super::ToolOutcome;
use super::tools;
use crate::mcp::protocol::ToolResult;
use crate::model::backend::{Backend, test_backend, testing};
use crate::ui::state::{Connection, StateStore};
use crate::ui::workspace::{Workspace, test_secrets};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub(super) use ::testkit::{Response, TestServer};

pub(super) const REQUEST: &str =
    "request:\n  name: A\n  url: https://api.example.com/a\n  method: GET\n";

pub(super) struct Fixture {
    pub window: AnyWindowHandle,
    pub ws: Entity<Workspace>,
    pub backend: Arc<dyn Backend>,
    pub dir: tempfile::TempDir,
    pub state: tempfile::TempDir,
}

/// A signed-in, online workspace window on a folder with `a.yaml`.
pub(super) fn open(cx: &mut TestAppContext) -> Fixture {
    open_with(cx, &[("a.yaml", REQUEST)])
}

/// [`open`] on a folder holding `files` (path, text) instead.
pub(super) fn open_with(cx: &mut TestAppContext, files: &[(&str, &str)]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in files {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let backend = test_backend();
    testing::sign_in(&*backend);
    let state = tempfile::tempdir().unwrap();
    let store = StateStore::at(state.path());
    store.set_connection(Some(Connection::Online));
    let (root, b) = (dir.path().to_path_buf(), backend.clone());
    let (window, ws) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::ui::app::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1440.), px(900.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Workspace::new(Some(root), store, test_secrets(), b, window, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    Fixture {
        window,
        ws,
        backend,
        dir,
        state,
    }
}

pub(super) type Slot = Rc<RefCell<Option<ToolResult>>>;

/// Starts tool `name` as the host does; its answer lands in the slot.
pub(super) fn start(cx: &mut TestAppContext, f: &Fixture, name: &str, args: Value) -> Slot {
    let tool = tools()
        .iter()
        .find(|(spec, _)| spec.name == name)
        .unwrap_or_else(|| panic!("{name} is registered"))
        .1;
    let outcome = cx
        .update_window(f.window, |_, window, cx| {
            f.ws.update(cx, |ws, cx| tool(&args, ws, window, cx))
        })
        .unwrap();
    let slot = Slot::default();
    match outcome {
        ToolOutcome::Done(result) => *slot.borrow_mut() = Some(result),
        ToolOutcome::Wait(task) => {
            let s = slot.clone();
            cx.update(|cx| {
                cx.spawn(async move |_| *s.borrow_mut() = Some(task.await))
                    .detach()
            });
        }
    }
    slot
}

/// Waits for `slot`'s answer, moving the clock along and drawing frames
/// as the app does (a dialog takes focus as it first draws), at most 5 s.
pub(super) fn answer(cx: &mut TestAppContext, f: &Fixture, slot: &Slot) -> Option<ToolResult> {
    for _ in 0..100 {
        cx.run_until_parked();
        cx.update_window(f.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        if let Some(result) = slot.borrow_mut().take() {
            return Some(result);
        }
        cx.executor().advance_clock(Duration::from_millis(50));
    }
    None
}

pub(super) fn call(cx: &mut TestAppContext, f: &Fixture, name: &str, args: Value) -> ToolResult {
    let slot = start(cx, f, name, args);
    answer(cx, f, &slot).unwrap_or_else(|| panic!("{name} answered"))
}

pub(super) fn ok(result: ToolResult) -> Value {
    match result {
        ToolResult::Ok(v) => v,
        ToolResult::Error(e) => panic!("tool failed: {e}"),
        other => panic!("expected JSON, got {other:?}"),
    }
}

pub(super) fn err(result: ToolResult) -> String {
    match result {
        ToolResult::Error(e) => e,
        other => panic!("expected an error, got {other:?}"),
    }
}

pub(super) fn root(cx: &mut TestAppContext, f: &Fixture) -> Option<PathBuf> {
    f.ws.read_with(cx, |ws, _| {
        ws.state.collection.as_ref().map(|c| c.root.clone())
    })
}

pub(super) fn path_arg(p: &Path) -> Value {
    json!(p.display().to_string())
}

/// `a.yaml` open in a tab with an edit not saved.
pub(super) fn edit_unsaved(cx: &mut TestAppContext, f: &Fixture) {
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("a.yaml"), window, cx);
            ws.state.open[0].set_buffer("request:\n  url: https://b.test\n".into());
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |ws, _| ws.state.open[0].is_dirty()));
}
