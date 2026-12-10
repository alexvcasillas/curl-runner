use super::super::testkit::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};
use serde_json::{Value, json};
use std::path::Path;

/// A request with no URL: the editor flags it.
const NO_URL: &str = "request:\n  name: Get user\n  method: GET\n";
const GET_USER: &str = "request:\n  name: Get user\n  url: https://api.example.com/users/1\n";

fn disk(f: &Fixture, rel: &str) -> Option<String> {
    std::fs::read_to_string(f.dir.path().join(rel)).ok()
}

/// The open tabs, by path, with whether each has unsaved edits.
fn tabs(cx: &mut TestAppContext, f: &Fixture) -> Vec<(String, bool)> {
    f.ws.read_with(cx, |ws, _| {
        ws.state
            .open
            .iter()
            .map(|d| (d.rel_path.display().to_string(), d.is_dirty()))
            .collect()
    })
}

fn listed(cx: &mut TestAppContext, f: &Fixture) -> Vec<String> {
    let out = ok(call(cx, f, "list_files", json!({})));
    out["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap().to_string())
        .collect()
}

fn editor_text(cx: &mut TestAppContext, f: &Fixture, rel: &str) -> String {
    f.ws.read_with(cx, |ws, cx| {
        let ix = ws.state.position(Path::new(rel)).unwrap();
        ws.tabs[ix].editor.read(cx).value().to_string()
    })
}

#[gpui_kit::test]
fn write_file_saves_through_the_editor(cx: &mut TestAppContext) {
    let f = open(cx);
    #[cfg(feature = "server")]
    crate::ui::sync::link_cloud(cx, f.window, &f.ws, &f.backend);
    #[cfg(feature = "server")]
    let pending = |cx: &mut TestAppContext| f.ws.read_with(cx, |ws, _| ws.sync.pending);
    #[cfg(feature = "server")]
    let before = pending(cx);

    let out = ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "users/get.yaml", "text": NO_URL}),
    ));
    assert_eq!(out["path"], "users/get.yaml");
    assert_eq!(out["created"], true);
    assert_eq!(disk(&f, "users/get.yaml").as_deref(), Some(NO_URL));
    // Saved in its tab, the editor showing it.
    assert!(tabs(cx, &f).contains(&("users/get.yaml".into(), false)));
    assert_eq!(editor_text(cx, &f, "users/get.yaml"), NO_URL);
    // The editor's problems, recomputed.
    let found = out["problems"].as_array().unwrap();
    assert!(found.iter().any(|p| p["severity"] == "error"), "{found:?}");
    let checked = ok(call(cx, &f, "problems", json!({"path": "users/get.yaml"})));
    assert_eq!(checked["files"][0]["problems"], out["problems"]);
    assert!(checked["errors"].as_u64().unwrap() >= 1, "{checked}");
    // The whole collection: only files with problems.
    let all = ok(call(cx, &f, "problems", json!({})));
    let paths: Vec<&Value> = all["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["path"])
        .collect();
    assert_eq!(paths, [&json!("users/get.yaml")]);
    // The tree shows it, as after ⌘S.
    assert!(listed(cx, &f).contains(&"users/get.yaml".to_string()));
    #[cfg(feature = "server")]
    {
        cx.run_until_parked();
        assert_eq!(pending(cx), before + 1, "sync sees the new file");
    }

    let out = ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "users/get.yaml", "text": GET_USER}),
    ));
    assert_eq!(out["created"], false);
    assert_eq!(out["problems"], json!([]));
    assert_eq!(disk(&f, "users/get.yaml").as_deref(), Some(GET_USER));
    assert_eq!(editor_text(cx, &f, "users/get.yaml"), GET_USER);
    let checked = ok(call(cx, &f, "problems", json!({})));
    assert_eq!(checked["files"], json!([]));
    let read = ok(call(cx, &f, "read_file", json!({"path": "users/get.yaml"})));
    assert_eq!(read["text"], GET_USER);
    assert_eq!(read["unsaved_in_editor"], false);
}

#[gpui_kit::test]
fn write_file_refuses_unsaved_edits(cx: &mut TestAppContext) {
    let f = open(cx);
    edit_unsaved(cx, &f);
    let e = err(call(
        cx,
        &f,
        "write_file",
        json!({"path": "a.yaml", "text": GET_USER}),
    ));
    assert_eq!(e, "a.yaml has unsaved changes in the editor");
    assert_eq!(disk(&f, "a.yaml").as_deref(), Some(REQUEST));
    assert_eq!(tabs(cx, &f), [("a.yaml".to_string(), true)]);
    // Reading says the editor holds more.
    let read = ok(call(cx, &f, "read_file", json!({"path": "a.yaml"})));
    assert_eq!(read["text"], REQUEST);
    assert_eq!(read["unsaved_in_editor"], true);
}

#[gpui_kit::test]
fn write_file_overwrites_unsaved_edits_when_told(cx: &mut TestAppContext) {
    let f = open(cx);
    edit_unsaved(cx, &f);
    let out = ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "a.yaml", "text": GET_USER, "overwrite": true}),
    ));
    assert_eq!(out["created"], false);
    assert_eq!(disk(&f, "a.yaml").as_deref(), Some(GET_USER));
    assert_eq!(tabs(cx, &f), [("a.yaml".to_string(), false)]);
    assert_eq!(editor_text(cx, &f, "a.yaml"), GET_USER);
}

#[gpui_kit::test]
fn write_file_refuses_symlink_escape(cx: &mut TestAppContext) {
    let f = open(cx);
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.yaml"), REQUEST).unwrap();
    std::os::unix::fs::symlink(outside.path(), f.dir.path().join("out")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("new.yaml"),
        f.dir.path().join("dangling.yaml"),
    )
    .unwrap();
    for path in ["out/new.yaml", "out/secret.yaml", "dangling.yaml"] {
        let e = err(call(
            cx,
            &f,
            "write_file",
            json!({"path": path, "text": GET_USER}),
        ));
        assert!(e.contains("outside"), "{path}: {e}");
    }
    let e = err(call(
        cx,
        &f,
        "write_file",
        json!({"path": "../x.yaml", "text": GET_USER}),
    ));
    assert!(e.contains(".."), "{e}");
    let abs = outside.path().join("abs.yaml");
    let e = err(call(
        cx,
        &f,
        "write_file",
        json!({"path": path_arg(&abs), "text": GET_USER}),
    ));
    assert!(e.contains("absolute"), "{e}");
    // Nothing landed outside; the file there is as it was.
    let names: Vec<_> = std::fs::read_dir(outside.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["secret.yaml"]);
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.yaml")).unwrap(),
        REQUEST
    );
    // Nor is it read through the link.
    let e = err(call(
        cx,
        &f,
        "read_file",
        json!({"path": "out/secret.yaml"}),
    ));
    assert!(e.contains("outside"), "{e}");
    // Only request files: `.env` values stay behind the environment tables.
    std::fs::write(f.dir.path().join(".env"), "TOKEN=sk-live-1\n").unwrap();
    let e = err(call(cx, &f, "read_file", json!({"path": ".env"})));
    assert!(e.contains("isn't a request file"), "{e}");
    let e = err(call(
        cx,
        &f,
        "write_file",
        json!({"path": ".env", "text": "x"}),
    ));
    assert!(e.contains("isn't a request file"), "{e}");
    assert!(tabs(cx, &f).is_empty());
}

#[gpui_kit::test]
fn new_request_creates_yaml(cx: &mut TestAppContext) {
    let f = open(cx);
    let out = ok(call(
        cx,
        &f,
        "new_request",
        json!({"folder": "users", "name": "Get user", "method": "post",
               "url": "https://api.example.com/users"}),
    ));
    assert_eq!(out["path"], "users/get-user.yaml");
    let text = disk(&f, "users/get-user.yaml").unwrap();
    assert_eq!(
        text,
        crate::model::templates::request_template(
            "Get user",
            "POST",
            "https://api.example.com/users"
        )
    );
    // Opened, as after the dialog's Create.
    let active = f.ws.read_with(cx, |ws, _| {
        ws.state.active_document().map(|d| d.rel_path.clone())
    });
    assert_eq!(active.as_deref(), Some(Path::new("users/get-user.yaml")));
    let files = ok(call(cx, &f, "list_files", json!({})));
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .contains(&json!({"path": "users/get-user.yaml", "kind": "file", "method": "POST"})),
        "{files}"
    );
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .contains(&json!({"path": "users", "kind": "folder"})),
        "{files}"
    );
    // The dialog's own refusals.
    let e = err(call(
        cx,
        &f,
        "new_request",
        json!({"folder": "users", "name": "Get user", "url": "https://x.test"}),
    ));
    assert_eq!(e, "A file named get-user.yaml already exists");
    let e = err(call(
        cx,
        &f,
        "new_request",
        json!({"name": " ", "url": "https://x.test"}),
    ));
    assert_eq!(e, "Give the request a name.");
    let e = err(call(cx, &f, "new_request", json!({"name": "B"})));
    assert_eq!(e, "Enter the URL to call.");
    let e = err(call(
        cx,
        &f,
        "new_request",
        json!({"name": "B", "method": "FETCH", "url": "https://x.test"}),
    ));
    assert!(e.contains("method must be one of GET"), "{e}");
    // No folder: the collection's folder, GET by default.
    let out = ok(call(
        cx,
        &f,
        "new_request",
        json!({"name": "B", "url": "https://x.test"}),
    ));
    assert_eq!(out["path"], "b.yaml");
    assert!(disk(&f, "b.yaml").unwrap().contains("method: GET"));
}

#[gpui_kit::test]
fn rename_and_delete_follow_the_sidebar(cx: &mut TestAppContext) {
    let f = open(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.open_file(Path::new("a.yaml"), window, cx))
    })
    .unwrap();
    // Rename keeps the extension; the tab follows.
    let out = ok(call(
        cx,
        &f,
        "rename",
        json!({"path": "a.yaml", "new_name": "first"}),
    ));
    assert_eq!(out["path"], "first.yaml");
    assert!(disk(&f, "a.yaml").is_none());
    assert_eq!(disk(&f, "first.yaml").as_deref(), Some(REQUEST));
    assert_eq!(tabs(cx, &f), [("first.yaml".to_string(), false)]);
    assert_eq!(listed(cx, &f), ["first.yaml"]);
    let e = err(call(
        cx,
        &f,
        "rename",
        json!({"path": "first.yaml", "new_name": "x/y"}),
    ));
    assert!(e.contains("isn't a name"), "{e}");

    // A folder, a copy into it, then the folder renamed and deleted.
    ok(call(cx, &f, "new_folder", json!({"path": "users"})));
    assert!(f.dir.path().join("users").is_dir());
    let e = err(call(cx, &f, "new_folder", json!({"path": "users"})));
    assert!(e.contains("already exists"), "{e}");
    let out = ok(call(
        cx,
        &f,
        "duplicate",
        json!({"path": "first.yaml", "new_path": "users/copy.yaml"}),
    ));
    assert_eq!(out["path"], "users/copy.yaml");
    assert_eq!(disk(&f, "users/copy.yaml").as_deref(), Some(REQUEST));
    let e = err(call(
        cx,
        &f,
        "duplicate",
        json!({"path": "first.yaml", "new_path": "users/copy.yaml"}),
    ));
    assert!(e.contains("already exists"), "{e}");
    ok(call(
        cx,
        &f,
        "rename",
        json!({"path": "users", "new_name": "people"}),
    ));
    assert_eq!(
        tabs(cx, &f),
        [
            ("first.yaml".to_string(), false),
            ("people/copy.yaml".to_string(), false)
        ]
    );
    let out = ok(call(cx, &f, "delete", json!({"path": "people"})));
    assert_eq!(out["deleted"], "people");
    assert!(!f.dir.path().join("people").exists());
    assert_eq!(tabs(cx, &f), [("first.yaml".to_string(), false)]);
    // No confirm prompt: the assistant was given control.
    cx.update_window(f.window, |_, window, cx| {
        use gpui_kit::component::WindowExt as _;
        assert!(!window.has_active_dialog(cx));
    })
    .unwrap();

    // Never the collection's own folder, nor a path out of it.
    for path in [".", "./"] {
        let e = err(call(cx, &f, "delete", json!({"path": path})));
        assert!(e.contains("collection's own folder"), "{e}");
    }
    let e = err(call(cx, &f, "delete", json!({"path": "../"})));
    assert!(e.contains(".."), "{e}");
    let e = err(call(cx, &f, "delete", json!({"path": "gone.yaml"})));
    assert!(e.contains("doesn't exist"), "{e}");
    assert!(f.dir.path().exists());

    ok(call(cx, &f, "delete", json!({"path": "first.yaml"})));
    assert!(disk(&f, "first.yaml").is_none());
    assert!(tabs(cx, &f).is_empty());
    assert!(listed(cx, &f).is_empty());
}

#[gpui_kit::test]
fn import_curl_creates_requests(cx: &mut TestAppContext) {
    const TOKEN: &str = concat!("sk_", "test_51HxAbCdEfGhIjKlMnOpQrSt");
    let f = open(cx);
    let curl = format!(
        "curl -X POST https://api.example.com/v1/customers -H 'Authorization: Bearer {TOKEN}'\n\n\
         curl https://api.example.com/v1/customers/cus_1"
    );
    let out = ok(call(
        cx,
        &f,
        "import",
        json!({"curl": curl, "folder": "customers"}),
    ));
    let imported: Vec<&str> = out["imported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(imported.len(), 2, "{out}");
    for rel in &imported {
        assert!(rel.starts_with("customers/"), "{rel}");
        let text = disk(&f, rel).unwrap();
        assert!(!text.contains(TOKEN), "{rel}: {text}");
    }
    // The value went to the Keychain; it is nowhere in the answer.
    assert!(!out.to_string().contains(TOKEN), "{out}");
    // The first opens, as after the dialog's Import; no dialog shows.
    let active = f.ws.read_with(cx, |ws, _| {
        ws.state
            .active_document()
            .map(|d| d.rel_path.display().to_string())
    });
    assert!(active.is_some_and(|a| imported.contains(&a.as_str())));
    cx.update_window(f.window, |_, window, cx| {
        use gpui_kit::component::WindowExt as _;
        assert!(!window.has_active_dialog(cx));
    })
    .unwrap();

    // A Postman collection from anywhere on this Mac.
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("api.postman_collection.json");
    std::fs::write(
        &file,
        include_str!("../../../../../../curl-runner-core/tests/fixtures/postman/sample.postman_collection.json"),
    )
    .unwrap();
    let out = ok(call(
        cx,
        &f,
        "import",
        json!({"postman_file": path_arg(&file)}),
    ));
    assert_eq!(out["imported"].as_array().unwrap().len(), 5, "{out}");
    assert!(!out["attention"].as_array().unwrap().is_empty(), "{out}");
    assert!(disk(&f, "documents/health.yaml").is_some());

    let e = err(call(cx, &f, "import", json!({})));
    assert!(e.contains("Give either curl"), "{e}");
    let e = err(call(
        cx,
        &f,
        "import",
        json!({"postman_file": path_arg(src.path())}),
    ));
    assert!(e.contains("isn't a file"), "{e}");
    let e = err(call(cx, &f, "import", json!({"curl": "not a command"})));
    assert_eq!(e, "Paste a curl command to import.");
}

#[gpui_kit::test]
fn delete_refuses_unsaved_edits_under_the_path(cx: &mut TestAppContext) {
    let f = open_with(cx, &[("users/get.yaml", REQUEST)]);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("users/get.yaml"), window, cx);
            ws.state.open[0].set_buffer(GET_USER.into());
        })
    })
    .unwrap();
    cx.run_until_parked();
    let unsaved = "users/get.yaml has unsaved changes in the editor: save or discard them first.";
    for path in ["users", "users/get.yaml"] {
        let e = err(call(cx, &f, "delete", json!({ "path": path })));
        assert_eq!(e, unsaved);
    }
    assert_eq!(disk(&f, "users/get.yaml").as_deref(), Some(REQUEST));
    assert_eq!(tabs(cx, &f), [("users/get.yaml".to_string(), true)]);
}

#[gpui_kit::test]
fn rename_and_delete_act_on_a_symlink_not_its_target(cx: &mut TestAppContext) {
    let f = open(cx);
    let root = f.dir.path();
    std::os::unix::fs::symlink(root.join("a.yaml"), root.join("link.yaml")).unwrap();
    std::fs::create_dir(root.join("users")).unwrap();
    std::fs::write(root.join("users/get.yaml"), REQUEST).unwrap();
    std::os::unix::fs::symlink(root.join("users"), root.join("people")).unwrap();
    let is_link = |p: &str| {
        root.join(p)
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    };

    // Never over the file it points to.
    let e = err(call(
        cx,
        &f,
        "rename",
        json!({"path": "link.yaml", "new_name": "a"}),
    ));
    assert!(e.contains("already exists"), "{e}");
    assert!(is_link("link.yaml"));
    assert_eq!(disk(&f, "a.yaml").as_deref(), Some(REQUEST));
    assert!(!is_link("a.yaml"));

    let out = ok(call(
        cx,
        &f,
        "rename",
        json!({"path": "link.yaml", "new_name": "alias"}),
    ));
    assert_eq!(out["path"], "alias.yaml");
    assert!(is_link("alias.yaml"));
    assert!(!is_link("link.yaml") && !root.join("link.yaml").exists());
    assert_eq!(disk(&f, "a.yaml").as_deref(), Some(REQUEST));

    ok(call(cx, &f, "delete", json!({"path": "alias.yaml"})));
    assert!(root.join("alias.yaml").symlink_metadata().is_err());
    assert_eq!(disk(&f, "a.yaml").as_deref(), Some(REQUEST));

    ok(call(cx, &f, "delete", json!({"path": "people"})));
    assert!(root.join("people").symlink_metadata().is_err());
    assert_eq!(disk(&f, "users/get.yaml").as_deref(), Some(REQUEST));
}

#[gpui_kit::test]
fn tools_leave_an_open_dialog_its_focus(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let f = open(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.new_request(None, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let focused = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| {
            assert!(window.has_active_dialog(cx));
            window.focused(cx)
        })
        .unwrap()
    };
    let before = focused(cx);
    assert!(before.is_some());
    // Drawn again: the dialog's first build focused its name field.
    cx.update_window(f.window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    assert_eq!(focused(cx), before, "settled before the calls");
    ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "b.yaml", "text": GET_USER}),
    ));
    assert_eq!(focused(cx), before, "write_file");
    ok(call(
        cx,
        &f,
        "new_request",
        json!({"name": "C", "url": "https://x.test"}),
    ));
    assert_eq!(focused(cx), before, "new_request");
    ok(call(
        cx,
        &f,
        "duplicate",
        json!({"path": "a.yaml", "new_path": "d.yaml"}),
    ));
    assert_eq!(focused(cx), before, "duplicate");
    ok(call(
        cx,
        &f,
        "import",
        json!({"curl": "curl https://api.example.com/v1/e"}),
    ));
    assert_eq!(focused(cx), before, "the dialog keeps its focus");
    // The files did open.
    assert_eq!(tabs(cx, &f).len(), 4, "{:?}", tabs(cx, &f));
}

#[gpui_kit::test]
fn tools_leave_another_field_its_focus(cx: &mut TestAppContext) {
    let f = open(cx);
    let filter = cx
        .update_window(f.window, |_, window, cx| {
            let handle = f.ws.read(cx).filter.read(cx).focus_handle(cx);
            handle.focus(window, cx);
            handle
        })
        .unwrap();
    let focused = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| window.focused(cx))
            .unwrap()
    };
    let editor_focused = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| {
            let ws = f.ws.read(cx);
            let ix = ws.state.active.unwrap();
            ws.tabs[ix]
                .editor
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        })
        .unwrap()
    };
    assert_eq!(focused(cx), Some(filter.clone()));
    ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "b.yaml", "text": GET_USER}),
    ));
    assert_eq!(focused(cx), Some(filter.clone()), "write_file");
    ok(call(
        cx,
        &f,
        "duplicate",
        json!({"path": "a.yaml", "new_path": "c.yaml"}),
    ));
    assert_eq!(focused(cx), Some(filter), "duplicate");

    // Focus already in an editor, or on nothing: the file's editor takes it.
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.focus_active_editor(window, cx))
    })
    .unwrap();
    ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "a.yaml", "text": GET_USER}),
    ));
    assert_eq!(
        f.ws.read_with(cx, |ws, _| ws
            .state
            .active
            .map(|ix| ws.state.open[ix].rel_path.clone())),
        Some(Path::new("a.yaml").into())
    );
    assert!(editor_focused(cx), "from an editor");
    cx.update_window(f.window, |_, window, cx| window.blur(cx))
        .unwrap();
    ok(call(
        cx,
        &f,
        "new_request",
        json!({"name": "D", "url": "https://x.test"}),
    ));
    assert!(editor_focused(cx), "from nothing");
}

#[gpui_kit::test]
fn import_is_busy_while_one_runs(cx: &mut TestAppContext) {
    let f = open(cx);
    cx.update(|cx| cx.set_global(super::Importing(true)));
    let out = ok(call(
        cx,
        &f,
        "import",
        json!({"curl": "curl https://api.example.com/v1/x"}),
    ));
    assert_eq!(out["busy"], true, "{out}");
    let status = ok(call(cx, &f, "studio_status", json!({})));
    assert!(
        status["in_progress"]
            .as_array()
            .unwrap()
            .contains(&json!("import")),
        "{status}"
    );
    assert!(listed(cx, &f) == ["a.yaml"]);
    cx.update(|cx| cx.set_global(super::Importing(false)));
    let out = ok(call(
        cx,
        &f,
        "import",
        json!({"curl": "curl https://api.example.com/v1/x"}),
    ));
    assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
    // Done: no longer in progress.
    assert!(!cx.update(|cx| super::importing(cx)));
    // Both wait tools take a timeout.
    for name in ["import", "problems"] {
        let spec = &super::super::tools()
            .iter()
            .find(|(s, _)| s.name == name)
            .unwrap()
            .0;
        assert!(
            spec.input_schema["properties"]["timeout_secs"].is_object(),
            "{name}"
        );
    }
}

#[gpui_kit::test]
fn problems_skip_an_unreadable_file(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let f = open(cx);
    let locked = f.dir.path().join("locked.yaml");
    std::fs::write(&locked, NO_URL).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // A save refreshes the tree, which now lists it.
    ok(call(
        cx,
        &f,
        "write_file",
        json!({"path": "b.yaml", "text": NO_URL}),
    ));
    let out = ok(call(cx, &f, "problems", json!({})));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(out["unreadable"][0]["path"], "locked.yaml", "{out}");
    let paths: Vec<&Value> = out["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["path"])
        .collect();
    assert_eq!(paths, [&json!("b.yaml")]);
}

#[gpui_kit::test]
fn write_file_removes_a_new_file_it_could_not_save(cx: &mut TestAppContext) {
    let f = open(cx);
    f.ws.update(cx, |ws, _| ws.fail_saves = true);
    let e = err(call(
        cx,
        &f,
        "write_file",
        json!({"path": "users/new.yaml", "text": GET_USER}),
    ));
    assert!(e.contains("Couldn't save users/new.yaml"), "{e}");
    assert!(disk(&f, "users/new.yaml").is_none());
    assert!(tabs(cx, &f).is_empty());
    assert_eq!(listed(cx, &f), ["a.yaml"]);
    // An existing file stays, its edit kept in the tab.
    let e = err(call(
        cx,
        &f,
        "write_file",
        json!({"path": "a.yaml", "text": GET_USER}),
    ));
    assert!(e.contains("Couldn't save a.yaml"), "{e}");
    assert_eq!(disk(&f, "a.yaml").as_deref(), Some(REQUEST));
    assert_eq!(tabs(cx, &f), [("a.yaml".to_string(), true)]);
}
