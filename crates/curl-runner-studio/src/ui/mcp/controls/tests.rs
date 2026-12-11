use super::super::ToolOutcome;
use super::super::tools::tools;
use crate::mcp::protocol::ToolResult;
use crate::model::backend::{Backend, CollectionSource, test_backend, testing};
use crate::model::publish::CloudLink;
use crate::ui::state::{Connection, StateStore};
use crate::ui::workspace::{Workspace, test_secrets};
use futures::executor::block_on;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, InteractiveElement as _, ParentElement as _,
    Point, TestAppContext, WindowBounds, WindowOptions, div, px, size,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const REQUEST: &str = "request:\n  name: A\n  url: https://api.example.com/a\n  method: GET\n";

struct Fixture {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    backend: Arc<dyn Backend>,
    dir: tempfile::TempDir,
    _state: tempfile::TempDir,
}

/// A signed-in workspace window on a folder with `a.yaml` (`folder`), or on
/// the welcome screen.
fn open(cx: &mut TestAppContext, folder: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.yaml"), REQUEST).unwrap();
    std::fs::write(
        dir.path().join("curl-runner.yaml"),
        "cloud:\n  collection: pay\n  name: Payments API\n",
    )
    .unwrap();
    let backend = test_backend();
    testing::sign_in(&*backend);
    let state = tempfile::tempdir().unwrap();
    let store = StateStore::at(state.path());
    store.set_connection(Some(Connection::Online));
    let root = folder.then(|| dir.path().to_path_buf());
    let b = backend.clone();
    let (window, ws) = cx.update(|cx| {
        gpui_kit::init(cx);
        super::super::super::app::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1440.), px(900.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Workspace::new(root, store, test_secrets(), b, window, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    Fixture {
        window,
        ws,
        backend,
        dir,
        _state: state,
    }
}

/// [`open`] on a folder published as `acme/pay` and linked to it: the
/// sidebar's foot reads up to date, with Share.
fn open_published(cx: &mut TestAppContext) -> Fixture {
    let f = open(cx, true);
    let dev = f.backend.dev().unwrap();
    dev.seed_published("acme", "pay", CollectionSource::Git, Vec::new(), "token CI");
    f.ws.update(cx, |ws, cx| {
        let server = ws.backend.server().url().to_string();
        ws.notes.update(cx, |m, cx| {
            m.cloud = Some(CloudLink {
                server,
                team: "acme".into(),
                slug: "pay".into(),
            });
            cx.notify();
        });
    });
    cx.run_until_parked();
    let target = curl_runner_cloud_client::publish::check(f.dir.path(), Some("pay"))
        .target
        .unwrap();
    block_on(f.backend.publish("acme", "pay", target.request(None))).unwrap();
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.refresh_publish(false, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    f
}

type Slot = Rc<RefCell<Option<ToolResult>>>;

/// Starts tool `name` as the host does; its answer lands in the slot.
fn start(cx: &mut TestAppContext, f: &Fixture, name: &str, args: Value) -> Slot {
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

/// Runs tool `name` to its answer, moving the clock along (a click looks
/// for a system dialog for a moment), at most 2 s.
fn call(cx: &mut TestAppContext, f: &Fixture, name: &str, args: Value) -> ToolResult {
    let slot = start(cx, f, name, args);
    for _ in 0..40 {
        cx.run_until_parked();
        if let Some(result) = slot.borrow_mut().take() {
            return result;
        }
        cx.executor().advance_clock(Duration::from_millis(50));
    }
    panic!("{name} answered")
}

fn ok(result: ToolResult) -> Value {
    match result {
        ToolResult::Ok(v) => v,
        ToolResult::Error(e) => panic!("tool failed: {e}"),
        other => panic!("expected JSON, got {other:?}"),
    }
}

fn err(result: ToolResult) -> String {
    match result {
        ToolResult::Error(e) => e,
        other => panic!("expected an error, got {other:?}"),
    }
}

/// The snapshot's elements whose id is `id`.
fn elements<'a>(snapshot: &'a Value, id: &str) -> Vec<&'a Value> {
    snapshot["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["id_path"].as_array().unwrap().last() == Some(&json!(id)))
        .collect()
}

fn mentions_approval(v: &Value) -> bool {
    v.to_string().contains("mcp-approval") || v.to_string().contains("mcp-allow")
}

#[gpui_kit::test]
fn snapshot_lists_sidebar_share_with_label(cx: &mut TestAppContext) {
    // The local build's foot always shows Share (disabled, "soon").
    let f = if crate::features::SERVER {
        open_published(cx)
    } else {
        open(cx, true)
    };
    let snapshot = ok(call(cx, &f, "ui_snapshot", json!({})));
    assert_eq!(snapshot["window"], "main");
    assert_eq!(snapshot["windows"], json!(["main"]));
    let share = elements(&snapshot, "sidebar-share");
    assert_eq!(share.len(), 1, "{snapshot}");
    let share = share[0];
    assert_eq!(share["label"], "Share");
    assert_eq!(share["role"], "Button");
    assert_eq!(share["visible"], true);
    let path = share["id_path"].as_array().unwrap();
    assert!(path.contains(&json!("sidebar-sync")), "{path:?}");
    assert!(share["bounds"]["w"].as_f64().unwrap() > 0.);
    // Scoped to the foot: only what's inside it.
    let foot = ok(call(
        cx,
        &f,
        "ui_snapshot",
        json!({"scope": ["sidebar-sync"]}),
    ));
    let all = foot["elements"].as_array().unwrap();
    assert!(!all.is_empty());
    assert!(all.iter().all(|e| {
        let path = e["id_path"].as_array().unwrap();
        path[..path.len() - 1].contains(&json!("sidebar-sync"))
    }));
}

#[cfg(feature = "server")]
#[gpui_kit::test]
fn click_presses_a_button(cx: &mut TestAppContext) {
    // Share in the sidebar's foot: the mock records the share it loads.
    let f = open_published(cx);
    let shares = |f: &Fixture| {
        let dev = f.backend.dev().unwrap();
        dev.recorded()
            .iter()
            .filter(|c| c.starts_with("team_share("))
            .count()
    };
    let before = shares(&f);
    let out = ok(call(
        cx,
        &f,
        "ui_click",
        json!({"id": "sidebar-share", "scope": ["sidebar-sync"]}),
    ));
    assert_eq!(shares(&f), before + 1);
    assert!(f.ws.read_with(cx, |ws, _| ws.team_share_view()).is_some());
    assert_eq!(out["system_dialog_open"], false);
    assert_eq!(
        out["clicked"]["id_path"].as_array().unwrap().last(),
        Some(&json!("sidebar-share"))
    );
}

#[gpui_kit::test]
fn type_and_press_save_a_file(cx: &mut TestAppContext) {
    let f = open(cx, true);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("a.yaml"), window, cx);
            ws.focus_active_editor(window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    let typed = ok(call(cx, &f, "ui_type", json!({"text": "# hi\n"})));
    assert_eq!(typed["typed"], 5);
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("a.yaml")).unwrap(),
        REQUEST,
        "not saved yet"
    );
    ok(call(cx, &f, "ui_press", json!({"keys": "cmd-s"})));
    let saved = std::fs::read_to_string(f.dir.path().join("a.yaml")).unwrap();
    assert!(saved.contains("# hi"), "{saved}");
    assert!(err(call(cx, &f, "ui_press", json!({"keys": " "}))).contains("at least one key"));
    assert!(err(call(cx, &f, "ui_type", json!({"text": 5}))).contains("text must be a string"));
}

#[gpui_kit::test]
fn wait_for_sees_an_element_appear(cx: &mut TestAppContext) {
    let f = open(cx, true);
    let slot = start(
        cx,
        &f,
        "ui_wait_for",
        json!({"id": "probe", "timeout_secs": 5}),
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(slot.borrow().is_none(), "still waiting");
    cx.update_window(f.window, |_, window, cx| {
        window.open_dialog(cx, |d, _, _| {
            d.title("Probe")
                .child(div().id("probe").test_support().child("Here"))
        });
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    // It's in a dialog: the main window never shows it.
    assert!(slot.borrow().is_none(), "main has no probe");
    let found = ok(call(
        cx,
        &f,
        "ui_wait_for",
        json!({"id": "probe", "window": "dialog-0"}),
    ));
    assert_eq!(
        found["found"]["id_path"].as_array().unwrap().last(),
        Some(&json!("probe"))
    );
    let windows = ok(call(cx, &f, "ui_snapshot", json!({"window": "dialog-0"})));
    assert_eq!(windows["windows"], json!(["main", "dialog-0"]));
    assert!(!elements(&windows, "probe").is_empty());
    // The first wait gives up at its own deadline.
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    let timed_out = slot.borrow_mut().take().expect("answered");
    assert!(err(timed_out).contains("Timed out"));
    // Gone: answers once the dialog closes.
    let gone = start(
        cx,
        &f,
        "ui_wait_for",
        json!({"label": "Close", "gone": true, "window": "dialog-0"}),
    );
    cx.update_window(f.window, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let gone = gone.borrow_mut().take().expect("answered");
    assert_eq!(ok(gone), json!({"gone": true}));
}

#[gpui_kit::test]
fn approval_controls_are_hidden_and_refused(cx: &mut TestAppContext) {
    let f = open(cx, true);
    // A stand-in for the prompt inside the workspace window: the real one
    // is its own window, which the tools never reach.
    cx.update_window(f.window, |_, window, cx| {
        window.open_dialog(cx, |d, _, _| {
            d.child(
                div().id("mcp-approval").test_support().child(
                    div()
                        .id("mcp-allow-once")
                        .test_support()
                        .child("Allow once"),
                ),
            )
        });
    })
    .unwrap();
    cx.run_until_parked();
    let snapshot = ok(call(cx, &f, "ui_snapshot", json!({"window": "dialog-0"})));
    assert!(!mentions_approval(&snapshot), "{snapshot}");
    let only_you = "That control is only for you";
    for args in [
        json!({"id": "mcp-allow-once", "window": "dialog-0"}),
        json!({"id": "mcp-approval", "window": "dialog-0"}),
        json!({"id": "mcp-allow-once", "scope": ["mcp-approval"], "window": "dialog-0"}),
    ] {
        assert_eq!(err(call(cx, &f, "ui_click", args.clone())), only_you);
        assert_eq!(err(call(cx, &f, "ui_hover", args)), only_you);
    }
    let missing = err(call(
        cx,
        &f,
        "ui_click",
        json!({"id": "nope", "window": "dialog-0"}),
    ));
    assert!(!missing.contains("mcp-"), "{missing}");
    assert!(
        err(call(
            cx,
            &f,
            "ui_wait_for",
            json!({"id": "mcp-approval", "timeout_secs": 0})
        ))
        .contains(only_you)
    );
}

#[gpui_kit::test]
fn missing_id_lists_known_ids(cx: &mut TestAppContext) {
    let f = open(cx, true);
    let e = err(call(cx, &f, "ui_click", json!({"id": "no-such-thing"})));
    assert!(e.contains("No element \"no-such-thing\" in main"), "{e}");
    assert!(e.contains("\"sidebar-sync\"]"), "{e}");
    assert!(e.contains("\"collection-tree\""), "{e}");
    let e = err(call(cx, &f, "ui_snapshot", json!({"window": "dialog-9"})));
    assert_eq!(e, "No window named \"dialog-9\". Open: main");
}

#[gpui_kit::test]
fn picker_click_returns_without_blocking(cx: &mut TestAppContext) {
    let f = open(cx, false);
    let out = ok(call(
        cx,
        &f,
        "ui_click",
        json!({"id": "welcome-open-folder"}),
    ));
    assert!(cx.did_prompt_for_paths(), "the folder picker is up");
    assert_eq!(out["system_dialog_open"], false, "no AppKit in tests");
    // The next call runs while the picker is still up.
    ok(call(cx, &f, "ui_snapshot", json!({})));
}

#[gpui_kit::test]
fn hover_and_scroll_reach_the_element(cx: &mut TestAppContext) {
    let f = open(cx, true);
    let hovered = ok(call(cx, &f, "ui_hover", json!({"id": "collection-tree"})));
    assert_eq!(hovered["hovered"]["visible"], true);
    let scrolled = ok(call(
        cx,
        &f,
        "ui_scroll",
        json!({"id": "collection-tree", "dx": 0, "dy": -40}),
    ));
    assert_eq!(scrolled["scrolled"]["visible"], true);
    assert!(err(call(cx, &f, "ui_scroll", json!({"id": "collection-tree"}))).contains("dx"));
    // A shift double-click, then the keyboard is as it was.
    let row = json!({"id": ["tree-row", 0], "count": 2, "modifiers": ["shift"]});
    ok(call(cx, &f, "ui_click", row));
    let modifiers = cx
        .update_window(f.window, |_, window, _| window.modifiers())
        .unwrap();
    assert_eq!(modifiers, gpui_kit::Modifiers::default());
    let right = json!({"id": ["tree-row", 0], "button": "right"});
    ok(call(cx, &f, "ui_click", right));
    let bad = json!({"id": "collection-tree", "count": 3});
    assert!(err(call(cx, &f, "ui_click", bad)).contains("count must be 1 or 2"));
    let bad = json!({"id": "collection-tree", "modifiers": ["hyper"]});
    assert!(err(call(cx, &f, "ui_click", bad)).contains("unknown modifier"));
}

#[gpui_kit::test]
fn click_sees_a_picker_that_opens_later(cx: &mut TestAppContext) {
    let f = open(cx, false);
    // The picker shows 100 ms after the click, as AppKit's does a run-loop
    // turn later.
    cx.update(|cx| {
        let at = cx.background_executor().now() + Duration::from_millis(100);
        cx.set_global(super::testing::SystemDialogAt(at));
    });
    let out = ok(call(
        cx,
        &f,
        "ui_click",
        json!({"id": "welcome-open-folder"}),
    ));
    assert!(cx.did_prompt_for_paths());
    assert_eq!(out["system_dialog_open"], true, "{out}");
    let snapshot = ok(call(cx, &f, "ui_snapshot", json!({})));
    assert_eq!(snapshot["system_dialog_open"], true);
}

#[gpui_kit::test]
fn wait_for_an_unknown_window_fails_at_once(cx: &mut TestAppContext) {
    let f = open(cx, true);
    for gone in [false, true] {
        let slot = start(
            cx,
            &f,
            "ui_wait_for",
            json!({"id": "x", "gone": gone, "window": "dialog-7", "timeout_secs": 60}),
        );
        cx.run_until_parked();
        let answer = slot.borrow_mut().take().expect("answered without waiting");
        assert_eq!(err(answer), "No window named \"dialog-7\". Open: main");
    }
}

#[gpui_kit::test]
fn missing_id_lists_at_most_fifty_ids(cx: &mut TestAppContext) {
    let f = open(cx, true);
    cx.update_window(f.window, |_, window, cx| {
        window.open_dialog(cx, |d, _, _| {
            d.child(
                div().children(
                    (0..70usize).map(|i| div().id(("row", i)).test_support().child("row")),
                ),
            )
        });
    })
    .unwrap();
    cx.run_until_parked();
    let e = err(call(
        cx,
        &f,
        "ui_click",
        json!({"id": "nope", "window": "dialog-0"}),
    ));
    let listed = e.matches("[\"row\",").count();
    assert!(listed <= 50, "{listed}: {e}");
    assert!(e.contains(" more"), "{e}");
    let more: usize = e
        .rsplit("…and ")
        .next()
        .and_then(|t| t.strip_suffix(" more"))
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert!(more >= 20, "{e}");
}
