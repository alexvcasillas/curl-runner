use super::super::testkit::*;
use crate::mcp::protocol::ToolResult;
use crate::model::secrets::service_name;
use crate::ui::settings_kit::MASK;
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const SECRET: &str = "tok-s3cr3t-77";
/// The `/big` body's length: past the 64 KiB a result carries.
const BIG: usize = 100_000;

/// `/json` answers JSON, `/created` 201, `/big` a long text, `/slow` after
/// 3 s, `/echo` the request's URL and Authorization header (in its body
/// and an `X-Echo` header).
fn server() -> TestServer {
    TestServer::with_handler(|req| match req.url.split('?').next().unwrap_or("") {
        "/json" => Response::from_data(br#"{"ok":true}"#.to_vec())
            .with_header("Content-Type", "application/json"),
        "/created" => Response::from_data(br#"{"id":7}"#.to_vec()).with_status_code(201),
        "/big" => Response::from_data(vec![b'a'; BIG]),
        "/slow" => {
            std::thread::sleep(Duration::from_secs(3));
            Response::from_data(b"late".to_vec())
        }
        "/echo" => {
            let auth = req.header("authorization").unwrap_or_default().to_string();
            Response::from_data(format!("{} {auth}", req.url).into_bytes())
                .with_header("X-Echo", &auth)
        }
        _ => Response::from_data(Vec::new()).with_status_code(404),
    })
}

fn request(name: &str, url: &str) -> String {
    format!("request:\n  name: {name}\n  url: {url}\n")
}

/// Waits for `slot`'s answer while the run's thread works in real time
/// (the app's clock moves faster), at most 10 s.
fn answer_run(cx: &mut TestAppContext, slot: &Slot) -> ToolResult {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        if let Some(result) = slot.borrow_mut().take() {
            return result;
        }
        assert!(Instant::now() < deadline, "the run answered");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn run(cx: &mut TestAppContext, f: &Fixture, args: Value) -> ToolResult {
    let slot = start(cx, f, "run", args);
    answer_run(cx, &slot)
}

fn active(cx: &mut TestAppContext, f: &Fixture) -> bool {
    f.ws.read_with(cx, |ws, _| ws.runs.active.is_some())
}

#[gpui_kit::test]
fn run_request_returns_status_and_body(cx: &mut TestAppContext) {
    let srv = server();
    let base = &srv.base_url;
    let two = format!(
        "requests:\n  - name: One\n    url: {base}/json\n    expect:\n      status: 200\n  \
         - name: Two\n    url: {base}/created\n    method: POST\n"
    );
    let f = open_with(
        cx,
        &[
            ("two.yaml", &two),
            ("big.yaml", &request("Big", &format!("{base}/big"))),
        ],
    );

    let out = ok(run(cx, &f, json!({"path": "two.yaml", "request_index": 1})));
    assert_eq!(out["passed"], 1);
    assert_eq!(out["failed"], 0);
    let requests = out["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 1, "only the request asked for: {out}");
    let r = &requests[0];
    assert_eq!(r["file"], "two.yaml");
    assert_eq!(r["index"], 1);
    assert_eq!(r["name"], "Two");
    assert_eq!(r["method"], "POST");
    assert_eq!(r["url"], format!("{base}/created"));
    assert_eq!(r["status"], 201);
    // JSON shows pretty, as the inspector shows it.
    assert_eq!(r["body"], "{\n  \"id\": 7\n}");
    assert_eq!(r["total_bytes"], r["body"].as_str().unwrap().len());
    assert!(r["duration_ms"].as_f64().is_some());
    assert_eq!(r["error"], Value::Null);

    // The whole file, with its checks.
    let out = ok(run(cx, &f, json!({"path": "two.yaml"})));
    let requests = out["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["name"], "One");
    assert_eq!(requests[0]["status"], 200);
    assert_eq!(
        requests[0]["headers"]["content-type"]
            .as_str()
            .or(requests[0]["headers"]["Content-Type"].as_str()),
        Some("application/json")
    );
    assert_eq!(requests[0]["body"], "{\n  \"ok\": true\n}");
    assert_eq!(
        requests[0]["assertions"],
        json!([{"name": "status", "passed": true, "message": "expected 200"}])
    );

    // A long body: its first 64 KiB, and how long it was.
    let out = ok(run(cx, &f, json!({"path": "big.yaml"})));
    let r = &out["requests"][0];
    assert_eq!(r["body"].as_str().unwrap().len(), 64 * 1024);
    assert_eq!(r["total_bytes"], BIG);

    // What can't run says why.
    let e = err(run(cx, &f, json!({"path": "two.yaml", "request_index": 2})));
    assert!(e.contains("2 requests"), "{e}");
    let e = err(run(cx, &f, json!({"path": "../x.yaml"})));
    assert_eq!(e, "../x.yaml leaves the collection: \"..\" isn't allowed.");
    let e = err(run(cx, &f, json!({"request_index": 0})));
    assert!(e.contains("path"), "{e}");
}

#[gpui_kit::test]
fn run_collection_waits_for_all(cx: &mut TestAppContext) {
    let srv = server();
    let base = &srv.base_url;
    let f = open_with(
        cx,
        &[
            ("a.yaml", &request("A", &format!("{base}/json"))),
            ("users/b.yaml", &request("B", &format!("{base}/created"))),
        ],
    );
    let out = ok(run(cx, &f, json!({})));
    assert!(!active(cx, &f), "answered once the run ended");
    let mut got: Vec<(String, u64)> = out["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["file"].as_str().unwrap().to_string(),
                r["status"].as_u64().unwrap(),
            )
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("a.yaml".to_string(), 200),
            ("users/b.yaml".to_string(), 201)
        ]
    );
    assert_eq!(out["passed"], 2);
    assert_eq!(out["environment"], "Default");
}

#[gpui_kit::test]
fn run_times_out_but_keeps_running(cx: &mut TestAppContext) {
    let srv = server();
    let f = open_with(
        cx,
        &[(
            "slow.yaml",
            &request("Slow", &format!("{}/slow", srv.base_url)),
        )],
    );
    let e = err(run(cx, &f, json!({"path": "slow.yaml", "timeout_secs": 1})));
    assert_eq!(e, "Timed out");
    assert!(active(cx, &f), "the run goes on past the call");

    // As the Run button is disabled, another run waits its turn.
    let busy = ok(call(cx, &f, "run", json!({"path": "slow.yaml"})));
    assert_eq!(busy["busy"], true);

    crate::ui::workspace::wait_for_run(cx, &f.ws);
    let status = f.ws.read_with(cx, |ws, _| {
        ws.runs.last[std::path::Path::new("slow.yaml")].results[&0].status
    });
    assert_eq!(status, Some(200));
}

#[gpui_kit::test]
fn run_refuses_a_file_with_errors(cx: &mut TestAppContext) {
    let f = open_with(cx, &[("bad.yaml", "request:\n  name: No URL\n")]);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(std::path::Path::new("bad.yaml"), window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    let e = err(call(cx, &f, "run", json!({"path": "bad.yaml"})));
    assert!(e.starts_with("bad.yaml: Fix 1 error to run"), "{e}");
    assert!(!active(cx, &f));
}

#[gpui_kit::test]
fn history_lists_the_run(cx: &mut TestAppContext) {
    let srv = server();
    let f = open_with(
        cx,
        &[("ok.yaml", &request("Ok", &format!("{}/json", srv.base_url)))],
    );
    ok(run(cx, &f, json!({"path": "ok.yaml"})));

    let out = ok(call(cx, &f, "history", json!({})));
    let runs = out["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{out}");
    assert_eq!(runs[0]["target"], "ok.yaml");
    assert_eq!(runs[0]["kind"], "request");
    assert_eq!(runs[0]["passed"], 1);
    assert_eq!(runs[0]["total"], 1);
    assert_eq!(runs[0]["environment"], "Default");
    let id = runs[0]["id"].as_str().unwrap().to_string();

    let entry = ok(call(cx, &f, "history_entry", json!({"id": id})));
    assert_eq!(entry["id"], id.as_str());
    assert_eq!(entry["title"], "ok");
    let r = &entry["results"][0];
    assert_eq!(r["file"], "ok.yaml");
    assert_eq!(r["name"], "Ok");
    assert_eq!(r["status"], 200);
    assert_eq!(r["passed"], true);
    assert_eq!(r["failure"], Value::Null);

    // `limit` keeps the newest.
    ok(run(cx, &f, json!({"path": "ok.yaml"})));
    let out = ok(call(cx, &f, "history", json!({"limit": 1})));
    assert_eq!(out["runs"].as_array().unwrap().len(), 1);
    assert_eq!(out["total"], 2);
    assert_ne!(out["runs"][0]["id"], id.as_str(), "newest first");

    let e = err(call(cx, &f, "history_entry", json!({"id": "nope"})));
    assert!(e.contains("nope"), "{e}");
}

fn service(cx: &mut TestAppContext, f: &Fixture, env: &str) -> String {
    f.ws.read_with(cx, |ws, cx| {
        let c = ws.state.collection.as_ref().unwrap();
        service_name(&c.name, env, &ws.meta(cx).id)
    })
}

fn keychain(cx: &mut TestAppContext, f: &Fixture, env: &str, name: &str) -> Option<String> {
    let service = service(cx, f, env);
    f.ws.read_with(cx, |ws, _| ws.secrets.get(&service, name))
}

fn variable(out: &Value, env: &str, name: &str) -> Value {
    out["environments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == env)
        .and_then(|e| {
            e["variables"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["name"] == name)
                .cloned()
        })
        .unwrap_or_else(|| panic!("{env}/{name} listed in {out}"))
}

#[gpui_kit::test]
fn set_variable_secret_is_masked_in_results(cx: &mut TestAppContext) {
    let srv = server();
    let url = format!("{}/echo?t=${{API_TOKEN}}", srv.base_url);
    let file = format!(
        "request:\n  name: Echo\n  url: {url}\n  headers:\n    Authorization: Bearer ${{API_TOKEN}}\n"
    );
    let f = open_with(
        cx,
        &[
            ("echo.yaml", &file),
            (".env", "API_TOKEN=old-plain\nBASE=x\n"),
        ],
    );

    let out = ok(call(
        cx,
        &f,
        "set_variable",
        json!({"environment": "Default", "name": "API_TOKEN", "value": SECRET, "secret": true}),
    ));
    assert_eq!(out["value"], MASK);
    assert_eq!(out["secret"], true);
    assert_eq!(out["stored_in"], "My keychain");
    // In the Keychain, out of the file, marked secret.
    assert_eq!(
        keychain(cx, &f, "Default", "API_TOKEN").as_deref(),
        Some(SECRET)
    );
    let env = std::fs::read_to_string(f.dir.path().join(".env")).unwrap();
    assert!(!env.contains("API_TOKEN"), "{env}");
    assert!(env.contains("BASE=x"), "{env}");
    let marked =
        f.ws.read_with(cx, |ws, cx| ws.meta(cx).secret_names.clone());
    assert_eq!(marked, ["API_TOKEN"]);

    let listed = ok(call(cx, &f, "list_environments", json!({})));
    assert_eq!(listed["environment"], "Default");
    let v = variable(&listed, "Default", "API_TOKEN");
    assert_eq!(v["value"], MASK);
    assert_eq!(v["secret"], true);
    assert_eq!(v["source"], "My keychain");
    assert_eq!(variable(&listed, "Default", "BASE")["value"], "x");

    // The run used it, and no result shows it.
    let out = ok(run(cx, &f, json!({"path": "echo.yaml"})));
    assert_eq!(out["requests"][0]["status"], 200);
    // Masked as the inspector shows it: the run's redaction.
    let r = &out["requests"][0];
    assert!(
        r["url"].as_str().unwrap().ends_with("/echo?t=[REDACTED]"),
        "{r}"
    );
    assert_eq!(r["headers"]["x-echo"], "[REDACTED]");
    for text in [out.to_string(), listed.to_string()] {
        assert!(!text.contains(SECRET), "a secret leaked: {text}");
    }
    let history = ok(call(cx, &f, "history", json!({})));
    let id = history["runs"][0]["id"].clone();
    let entry = ok(call(cx, &f, "history_entry", json!({"id": id})));
    assert!(!entry.to_string().contains(SECRET), "{entry}");

    // A name already secret stays in the Keychain without asking.
    let out = ok(call(
        cx,
        &f,
        "set_variable",
        json!({"environment": "Default", "name": "API_TOKEN", "value": "tok-2"}),
    ));
    assert_eq!(out["value"], MASK);
    assert_eq!(
        keychain(cx, &f, "Default", "API_TOKEN").as_deref(),
        Some("tok-2")
    );
    let env = std::fs::read_to_string(f.dir.path().join(".env")).unwrap();
    assert!(!env.contains("tok-2"), "{env}");
}

#[gpui_kit::test]
fn set_variable_plain_goes_to_the_env_file(cx: &mut TestAppContext) {
    let f = open_with(cx, &[("a.yaml", REQUEST), (".env.staging", "")]);
    let out = ok(call(
        cx,
        &f,
        "set_variable",
        json!({"environment": "staging", "name": "BASE_URL", "value": "https://s.test"}),
    ));
    assert_eq!(out["value"], "https://s.test");
    assert_eq!(out["secret"], false);
    assert_eq!(out["stored_in"], ".env.staging");
    let text = std::fs::read_to_string(f.dir.path().join(".env.staging")).unwrap();
    assert_eq!(text.trim(), "BASE_URL=https://s.test");
    assert_eq!(keychain(cx, &f, "staging", "BASE_URL"), None);

    let e = err(call(
        cx,
        &f,
        "set_variable",
        json!({"environment": "prod", "name": "X", "value": "1"}),
    ));
    assert!(e.contains("prod"), "{e}");
    let e = err(call(
        cx,
        &f,
        "set_variable",
        json!({"environment": "staging", "name": "A B", "value": "1"}),
    ));
    assert!(e.contains("A B"), "{e}");
}

#[gpui_kit::test]
fn set_environment_picks_it(cx: &mut TestAppContext) {
    let f = open_with(cx, &[("a.yaml", REQUEST), (".env.staging", "")]);
    let listed = ok(call(cx, &f, "list_environments", json!({})));
    let names: Vec<&str> = listed["environments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Default", "staging"]);

    let out = ok(call(cx, &f, "set_environment", json!({"name": "staging"})));
    assert_eq!(out["environment"], "staging");
    assert_eq!(
        f.ws.read_with(cx, |ws, _| ws.environment.clone()),
        "staging"
    );
    let e = err(call(cx, &f, "set_environment", json!({"name": "prod"})));
    assert!(e.contains("Default, staging"), "{e}");
}

#[gpui_kit::test]
fn run_collection_leaves_an_open_dialog_its_focus(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;
    let srv = server();
    let f = open_with(
        cx,
        &[("a.yaml", &request("A", &format!("{}/json", srv.base_url)))],
    );
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.new_request(None, window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let focused = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.has_active_dialog(cx));
            window.focused(cx)
        })
        .unwrap()
    };
    let before = focused(cx);
    assert!(before.is_some());
    assert_eq!(focused(cx), before, "settled before the call");
    let out = ok(run(cx, &f, json!({})));
    assert_eq!(out["passed"], 1);
    assert_eq!(focused(cx), before, "the dialog keeps its focus");
}

#[gpui_kit::test]
fn run_collection_keeps_an_open_settings_page(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let srv = server();
    let f = open_with(
        cx,
        &[
            ("a.yaml", &request("A", &format!("{}/json", srv.base_url))),
            (".env", "BASE=x\n"),
        ],
    );
    // The drawer open on BASE, a value typed and not saved.
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_settings(window, cx);
            ws.settings_on(None, Some("BASE"), window, cx);
        });
        window.render_frame(cx);
        let view = f.ws.read(cx).settings_view.clone().unwrap();
        let value = view.read(cx).drawer_value().unwrap();
        value.read(cx).focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
        window.input("typed", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let typed = |cx: &mut TestAppContext| {
        f.ws.read_with(cx, |ws, cx| {
            let view = ws.settings_view.clone().expect("the page is still open");
            let value = view.read(cx).drawer_value().expect("the drawer too");
            value.read(cx).value().to_string()
        })
    };
    let before = typed(cx);
    assert!(before.contains("typed"), "{before}");

    let out = ok(run(cx, &f, json!({})));
    assert_eq!(out["passed"], 1, "the run ran: {out}");
    assert_eq!(typed(cx), before, "the unsaved value is kept");
    f.ws.read_with(cx, |ws, _| {
        assert!(ws.settings_shown());
        assert!(!ws.run_shown(), "the run screen waits behind the page");
    });
}

#[gpui_kit::test]
fn run_collection_keeps_the_editor_focus(cx: &mut TestAppContext) {
    let srv = server();
    let f = open_with(
        cx,
        &[("a.yaml", &request("A", &format!("{}/json", srv.base_url)))],
    );
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(std::path::Path::new("a.yaml"), window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    let focused = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| window.focused(cx))
            .unwrap()
    };
    let editor =
        f.ws.read_with(cx, |ws, cx| ws.tabs[0].editor.read(cx).focus_handle(cx));
    assert_eq!(
        focused(cx),
        Some(editor.clone()),
        "the editor has the focus"
    );

    let out = ok(run(cx, &f, json!({})));
    assert_eq!(out["passed"], 1);
    assert_eq!(focused(cx), Some(editor), "and keeps it");
    assert!(
        f.ws.read_with(cx, |ws, _| ws.run_shown()),
        "the run screen shows, as Run does"
    );
}

#[gpui_kit::test]
fn run_reports_a_load_failure_not_old_results(cx: &mut TestAppContext) {
    let srv = server();
    let f = open_with(
        cx,
        &[("ok.yaml", &request("Ok", &format!("{}/json", srv.base_url)))],
    );
    let out = ok(run(cx, &f, json!({"path": "ok.yaml"})));
    assert_eq!(out["passed"], 1);
    // Broken on disk, not open in the editor.
    std::fs::write(f.dir.path().join("ok.yaml"), "request: [\n").unwrap();
    let out = ok(run(cx, &f, json!({"path": "ok.yaml"})));
    assert_eq!(out["requests"], json!([]), "{out}");
    assert_eq!(out["passed"], 0);
    assert_eq!(out["failed"], 0);
    assert_eq!(out["load_errors"][0]["file"], "ok.yaml");
}

#[test]
fn body_json_keeps_the_head_and_counts_the_rest() {
    // Multi-byte text across the cut: it ends on a char boundary.
    let long = json!({"items": vec!["é".repeat(1000); 100]});
    let whole = serde_json::to_string_pretty(&long).unwrap();
    let (body, total) = super::body_json(Some(&long));
    let body = body.as_str().unwrap();
    assert_eq!(total, whole.len());
    assert!(body.len() <= 64 * 1024 && body.len() > 64 * 1024 - 4);
    assert!(whole.starts_with(body));

    let short = json!({"ok": true});
    let (body, total) = super::body_json(Some(&short));
    assert_eq!(body, "{\n  \"ok\": true\n}");
    assert_eq!(total, 16);
    assert_eq!(super::body_json(None), (Value::Null, 0));
}
