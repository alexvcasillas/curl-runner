use super::super::super::ToolOutcome;
use super::super::tools;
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

const REQUEST: &str = "request:\n  name: A\n  url: https://api.example.com/a\n  method: GET\n";

struct Fixture {
    window: AnyWindowHandle,
    ws: Entity<Workspace>,
    backend: Arc<dyn Backend>,
    dir: tempfile::TempDir,
    state: tempfile::TempDir,
}

/// A signed-in, online workspace window on a folder with `a.yaml`.
fn open(cx: &mut TestAppContext) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.yaml"), REQUEST).unwrap();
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

/// Waits for `slot`'s answer, moving the clock along and drawing frames
/// as the app does (a dialog takes focus as it first draws), at most 5 s.
fn answer(cx: &mut TestAppContext, f: &Fixture, slot: &Slot) -> Option<ToolResult> {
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

fn call(cx: &mut TestAppContext, f: &Fixture, name: &str, args: Value) -> ToolResult {
    let slot = start(cx, f, name, args);
    answer(cx, f, &slot).unwrap_or_else(|| panic!("{name} answered"))
}

fn ok(result: ToolResult) -> Value {
    match result {
        ToolResult::Ok(v) => v,
        ToolResult::Error(e) => panic!("tool failed: {e}"),
    }
}

fn err(result: ToolResult) -> String {
    match result {
        ToolResult::Error(e) => e,
        ToolResult::Ok(v) => panic!("expected an error, got {v}"),
    }
}

fn root(cx: &mut TestAppContext, f: &Fixture) -> Option<PathBuf> {
    f.ws.read_with(cx, |ws, _| {
        ws.state.collection.as_ref().map(|c| c.root.clone())
    })
}

fn path_arg(p: &Path) -> Value {
    json!(p.display().to_string())
}

/// `a.yaml` open in a tab with an edit not saved.
fn edit_unsaved(cx: &mut TestAppContext, f: &Fixture) {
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

#[gpui_kit::test]
fn status_reports_collection_and_sync_line(cx: &mut TestAppContext) {
    let f = open(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.open_file(Path::new("a.yaml"), window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    let status = ok(call(cx, &f, "studio_status", json!({})));
    let name = f.dir.path().file_name().unwrap().to_string_lossy();
    assert_eq!(status["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(status["collection"]["name"], json!(name));
    assert_eq!(status["collection"]["root"], path_arg(f.dir.path()));
    let line =
        f.ws.read_with(cx, |ws, _| ws.sync_line().text(chrono::Utc::now()));
    assert_eq!(status["sync_line"], json!(line));
    assert_eq!(status["environment"], "Default");
    assert_eq!(
        status["open_files"],
        json!([{"path": "a.yaml", "unsaved": false, "active": true}])
    );
    assert_eq!(status["in_progress"], json!([]));
    // The controls' windows, only where the controls are built (and tests).
    assert_eq!(status["windows"], json!(["main"]));
    assert_eq!(status["system_dialog_open"], false);
    if crate::features::SERVER {
        let email = f.backend.account().unwrap().email;
        assert_eq!(status["account"]["email"], json!(email));
        assert_eq!(
            status["account"]["server"],
            json!(f.backend.server().url().trim_end_matches('/'))
        );
        assert_eq!(status["connection"], "online");
        assert!(status["publish_line"].is_string(), "{status}");
    } else {
        assert!(status.get("account").is_none(), "{status}");
    }
}

#[gpui_kit::test]
fn open_collection_switches_folder(cx: &mut TestAppContext) {
    let f = open(cx);
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("b.yaml"), REQUEST).unwrap();
    let out = ok(call(
        cx,
        &f,
        "open_collection",
        json!({"path": path_arg(other.path())}),
    ));
    assert_eq!(root(cx, &f).as_deref(), Some(other.path()));
    assert_eq!(out["collection"]["root"], path_arg(other.path()));
    // Remembered, as Open folder does.
    let recent = f.ws.read_with(cx, |ws, _| ws.store.recent());
    assert_eq!(recent[0].path, other.path());

    let e = err(call(cx, &f, "open_collection", json!({"path": "api"})));
    assert!(e.contains("isn't absolute"), "{e}");
    let gone = other.path().join("gone");
    let e = err(call(
        cx,
        &f,
        "open_collection",
        json!({"path": path_arg(&gone)}),
    ));
    assert!(e.contains("isn't a folder"), "{e}");
    assert_eq!(root(cx, &f).as_deref(), Some(other.path()));
}

#[gpui_kit::test]
fn open_collection_refuses_unsaved_edits(cx: &mut TestAppContext) {
    let f = open(cx);
    edit_unsaved(cx, &f);
    let other = tempfile::tempdir().unwrap();
    let e = err(call(
        cx,
        &f,
        "open_collection",
        json!({"path": path_arg(other.path())}),
    ));
    assert!(e.contains("Unsaved changes in a.yaml"), "{e}");
    // Nor does a new collection's folder get made first.
    let dir = other.path().join("new").join("api");
    let e = err(call(
        cx,
        &f,
        "new_collection",
        json!({"path": path_arg(&dir)}),
    ));
    assert!(e.contains("Unsaved changes in a.yaml"), "{e}");
    assert!(!other.path().join("new").exists());
    assert_eq!(root(cx, &f).as_deref(), Some(f.dir.path()));
}

#[gpui_kit::test]
fn new_collection_creates_and_opens(cx: &mut TestAppContext) {
    let f = open(cx);
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("Orders API");
    let out = ok(call(
        cx,
        &f,
        "new_collection",
        json!({"path": path_arg(&dir)}),
    ));
    assert_eq!(out["file"], "requests.yaml");
    assert_eq!(out["collection"]["name"], "Orders API");
    assert_eq!(root(cx, &f).as_deref(), Some(dir.as_path()));
    let text = std::fs::read_to_string(dir.join("requests.yaml")).unwrap();
    assert!(text.contains("First request"), "{text}");
    // The first file is open, as after the dialog's Create.
    let open = f.ws.read_with(cx, |ws, _| {
        ws.state.active_document().map(|d| d.rel_path.clone())
    });
    assert_eq!(open.as_deref(), Some(Path::new("requests.yaml")));
    // A folder with files in it is refused, as the dialog refuses it.
    let e = err(call(
        cx,
        &f,
        "new_collection",
        json!({"path": path_arg(f.dir.path())}),
    ));
    assert!(e.contains("isn't empty"), "{e}");
    // So is the studio's own folder.
    let e = err(call(
        cx,
        &f,
        "new_collection",
        json!({"path": path_arg(&f.state.path().join("mine"))}),
    ));
    assert!(e.contains("studio's data"), "{e}");
    assert_eq!(root(cx, &f).as_deref(), Some(dir.as_path()));
}

#[gpui_kit::test]
fn collection_settings_marks_secret_names(cx: &mut TestAppContext) {
    let f = open(cx);
    let settings = ok(call(cx, &f, "collection_settings", json!({})));
    assert_eq!(settings["folder"], path_arg(f.dir.path()));
    assert_eq!(settings["environments"], json!(["Default"]));
    assert_eq!(settings["secret_names"], json!([]));
    let out = ok(call(
        cx,
        &f,
        "update_collection_settings",
        json!({"secret_names": ["API_KEY", "TOKEN"]}),
    ));
    assert_eq!(out["secret_names"], json!(["API_KEY", "TOKEN"]));
    let out = ok(call(
        cx,
        &f,
        "update_collection_settings",
        json!({"secret_names": ["TOKEN", "SECRET_X"]}),
    ));
    // `SECRET_*` names are secret by the rule, not by a mark.
    assert_eq!(out["secret_names"], json!(["TOKEN"]));
    // Saved through the notes, as the drawer's marks are.
    let meta = crate::model::collection_meta::CollectionMeta::load(f.state.path(), f.dir.path());
    assert_eq!(meta.secret_names, ["TOKEN"]);
    let e = err(call(
        cx,
        &f,
        "update_collection_settings",
        json!({"name": "Renamed"}),
    ));
    assert!(e.contains("rename or move it in Finder"), "{e}");
}

#[cfg(feature = "server")]
mod server {
    use super::*;
    use crate::model::backend::{
        BundleFile, CollectionKey, CollectionSource, ShareUpdate, SyncFile,
    };
    use crate::ui::open_shared::Step;
    use futures::executor::block_on;

    const SHIPPING_LINK: &str =
        "curl-runner://open?server=https%3A%2F%2Fapi.mock.curl-runner.test&share=crsl_7Kx2Qm";
    const TOKEN: &str = "sk-live-customer-4242";

    fn dialog_open(cx: &mut TestAppContext, f: &Fixture) -> bool {
        use gpui_kit::component::WindowExt as _;
        cx.update_window(f.window, |_, window, cx| window.has_active_dialog(cx))
            .unwrap()
    }

    #[gpui_kit::test]
    fn open_shared_link_adds_a_copy(cx: &mut TestAppContext) {
        let f = open(cx);
        let owner = CollectionKey {
            id: "0a0b0c0d".into(),
            name: "Payments API".into(),
            cloud: None,
        };
        let files = [SyncFile::new("rates.yaml", REQUEST)];
        block_on(f.backend.sync(&owner, &files, &[])).unwrap();
        let dev = f.backend.dev().unwrap();
        let link = block_on(dev.update_share(&owner, ShareUpdate::default()))
            .unwrap()
            .link
            .unwrap();
        let out = ok(call(cx, &f, "open_shared_link", json!({"url": link})));
        let copy = f.state.path().join("shared").join("acme-payments-api");
        assert_eq!(out["added"], true, "{out}");
        assert_eq!(out["name"], "Payments API");
        assert_eq!(out["root"], path_arg(&copy));
        assert_eq!(out["opened"], true);
        assert_eq!(root(cx, &f).as_deref(), Some(copy.as_path()));
        assert!(copy.join("rates.yaml").is_file());
        assert_eq!(f.backend.received().len(), 1);
        // Again: it's already here, and opens.
        let out = ok(call(cx, &f, "open_shared_link", json!({"url": link})));
        assert_eq!(out["already_added"], true, "{out}");
        assert_eq!(out["opened"], true);
        assert_eq!(f.backend.received().len(), 1);
    }

    #[gpui_kit::test]
    fn open_shared_link_asks_for_required_values_and_is_busy_while_adding(cx: &mut TestAppContext) {
        let f = open(cx);
        let e = err(call(
            cx,
            &f,
            "open_shared_link",
            json!({"url": SHIPPING_LINK}),
        ));
        assert!(e.contains("API_TOKEN"), "{e}");
        assert!(e.contains("pass them in variables"), "{e}");
        let e = err(call(
            cx,
            &f,
            "open_shared_link",
            json!({"url": SHIPPING_LINK, "variables": {"NOPE": "x"}}),
        ));
        assert!(e.contains("doesn't ask for NOPE"), "{e}");
        // Failed calls leave their dialog up; the next call took it over.
        assert!(f.ws.read_with(cx, |ws, _| ws.open_shared_view().is_some()));
        assert!(dialog_open(cx, &f));
        // The Add held in flight: a second call answers busy, as the
        // dialog's Add waits.
        f.backend.dev().unwrap().hold_updates(true);
        let first = start(
            cx,
            &f,
            "open_shared_link",
            json!({"url": SHIPPING_LINK, "variables": {"API_TOKEN": TOKEN},
                "timeout_secs": 60}),
        );
        let adding = |cx: &mut TestAppContext| {
            f.ws.read_with(cx, |ws, cx| {
                ws.open_shared_view().is_some_and(|v| v.read(cx).adding())
            })
        };
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            if adding(cx) {
                break;
            }
        }
        assert!(adding(cx), "held in flight");
        let busy = ok(call(
            cx,
            &f,
            "open_shared_link",
            json!({"url": SHIPPING_LINK}),
        ));
        assert_eq!(busy["busy"], true, "{busy}");
        let status = ok(call(cx, &f, "studio_status", json!({})));
        assert_eq!(status["in_progress"], json!(["open_shared_link"]));
        f.backend.dev().unwrap().hold_updates(false);
        let added = ok(answer(cx, &f, &first).expect("added"));
        assert_eq!(added["added"], true, "{added}");
        assert_eq!(added["from"], "Acme");
        // The secret went to the Keychain, never into an answer.
        assert!(!added.to_string().contains(TOKEN));
        let env =
            std::fs::read_to_string(PathBuf::from(added["root"].as_str().unwrap()).join(".env"))
                .unwrap_or_default();
        assert!(!env.contains(TOKEN), "{env}");
    }

    #[gpui_kit::test]
    fn open_shared_link_is_busy_while_the_user_has_the_dialog(cx: &mut TestAppContext) {
        let f = open(cx);
        cx.update_window(f.window, |_, window, cx| {
            f.ws.update(cx, |ws, cx| ws.open_shared(None, window, cx))
        })
        .unwrap();
        let busy = ok(call(
            cx,
            &f,
            "open_shared_link",
            json!({"url": SHIPPING_LINK}),
        ));
        assert_eq!(busy["busy"], true, "{busy}");
        let message = busy["message"].as_str().unwrap();
        assert!(message.contains("finish or close it"), "{message}");
        // Left as the user had it: on the paste step, nothing resolved.
        let view = f.ws.read_with(cx, |ws, _| ws.open_shared_view()).unwrap();
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Paste);
    }

    #[gpui_kit::test]
    fn a_failed_call_leaves_a_dialog_opened_over_it(cx: &mut TestAppContext) {
        use gpui_kit::component::WindowExt as _;
        let f = open(cx);
        let slot = start(cx, &f, "open_shared_link", json!({"url": SHIPPING_LINK}));
        // The user opens another dialog while the link resolves.
        cx.update_window(f.window, |_, window, cx| {
            window.open_dialog(cx, |d, _, _| d.title("Mine"))
        })
        .unwrap();
        let e = err(answer(cx, &f, &slot).expect("answered"));
        assert!(e.contains("API_TOKEN"), "{e}");
        // Both still up: the user's on top, the flow under it, wired.
        cx.update_window(f.window, |_, window, cx| window.close_dialog(cx))
            .unwrap();
        cx.run_until_parked();
        assert!(dialog_open(cx, &f), "the flow is still open");
        assert!(f.ws.read_with(cx, |ws, _| ws.open_shared_view().is_some()));
    }

    #[gpui_kit::test]
    fn open_from_cloud_downloads_into_path(cx: &mut TestAppContext) {
        let f = open(cx);
        let files = vec![BundleFile {
            path: "rates/get.yaml".into(),
            text: REQUEST.into(),
        }];
        let dev = f.backend.dev().unwrap();
        dev.seed_published(
            "acme",
            "rates",
            CollectionSource::Cloud,
            files.clone(),
            "sam@acme.dev",
        );
        dev.seed_published("acme", "pay", CollectionSource::Git, files, "token CI");
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("rates");
        let args = |slug: &str| json!({"team": "acme", "slug": slug, "path": path_arg(&dir)});
        let e = err(call(cx, &f, "open_from_cloud", args("pay")));
        assert!(e.contains("published from files"), "{e}");
        let e = err(call(cx, &f, "open_from_cloud", args("nope")));
        assert!(e.contains("has no collection nope"), "{e}");
        let out = ok(call(cx, &f, "open_from_cloud", args("rates")));
        assert_eq!(out["collection"]["root"], path_arg(&dir), "{out}");
        assert_eq!(root(cx, &f).as_deref(), Some(dir.as_path()));
        // Linked and synced once (the mock keeps synced files by the
        // folder's id, so it sends none of the published ones back).
        let link =
            f.ws.read_with(cx, |ws, cx| ws.meta(cx).cloud.clone())
                .unwrap();
        assert_eq!((link.team.as_str(), link.slug.as_str()), ("acme", "rates"));
        assert!(f.ws.read_with(cx, |ws, _| ws.cloud_synced()));
        assert!(
            out["sync_line"].as_str().unwrap().starts_with("Synced"),
            "{out}"
        );
        assert!(
            dev.recorded()
                .iter()
                .any(|c| c.starts_with("sync(") && c.contains("rates"))
        );
        // The folder syncs with it now: opening it again is fine, files
        // and all; another folder with files isn't.
        std::fs::write(dir.join("x.yaml"), REQUEST).unwrap();
        let again = ok(call(cx, &f, "open_from_cloud", args("rates")));
        assert_eq!(again["collection"]["root"], path_arg(&dir));
        let other = json!({"team": "Acme", "slug": "rates", "path": path_arg(f.dir.path())});
        let e = err(call(cx, &f, "open_from_cloud", other));
        assert!(e.contains("isn't empty"), "{e}");
    }
}

#[gpui_kit::test]
fn update_collection_settings_keeps_keychain_secrets_marked(cx: &mut TestAppContext) {
    let f = open(cx);
    ok(call(
        cx,
        &f,
        "update_collection_settings",
        json!({"secret_names": ["API_TOKEN", "OLD"], "name": null}),
    ));
    // API_TOKEN's value is in the Keychain for Default; OLD's is nowhere.
    f.ws.read_with(cx, |ws, cx| {
        let c = ws.state.collection.as_ref().unwrap();
        let service = crate::model::secrets::service_name(&c.name, "Default", &ws.meta(cx).id);
        ws.secrets.set(&service, "API_TOKEN", "tok-1").unwrap();
    });
    let out = ok(call(
        cx,
        &f,
        "update_collection_settings",
        json!({"secret_names": []}),
    ));
    assert_eq!(out["secret_names"], json!(["API_TOKEN"]), "{out}");
    assert_eq!(
        out["kept_secret"],
        json!([{"name": "API_TOKEN", "reason": "in the Keychain for Default"}])
    );
    assert!(!out.to_string().contains("tok-1"));
}
