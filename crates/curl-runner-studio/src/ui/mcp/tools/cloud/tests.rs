use super::super::testkit::*;
use crate::model::backend::{
    BundleFile, CollectionKey, CollectionSource, LinkAccess, ShareUpdate, SyncFile,
};
use crate::model::publish::CloudLink;
use futures::executor::block_on;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use serde_json::json;
use std::path::Path;

const SECRET_CONFIG: &str = "cloud:\n  collection: pay\n  inputs:\n    - name: SECRET_KEY\n";
const LEAK: &str = "global:\n  variables:\n    SECRET_KEY: hunter2\nrequest:\n  url: https://api.example.com/x\n  method: GET\n";

fn dialog_open(cx: &mut TestAppContext, f: &Fixture) -> bool {
    cx.update_window(f.window, |_, window, cx| window.has_active_dialog(cx))
        .unwrap()
}

/// The folder published as `acme/pay` (v1, from CI) and linked to it.
fn published(cx: &mut TestAppContext, files: &[(&str, &str)]) -> Fixture {
    let f = open_with(cx, files);
    f.backend.dev().unwrap().seed_published(
        "acme",
        "pay",
        CollectionSource::Git,
        vec![BundleFile {
            path: "a.yaml".into(),
            text: REQUEST.into(),
        }],
        "token CI",
    );
    cx.update_window(f.window, |_, window, cx| {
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
            ws.refresh_publish(false, window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    f
}

fn current_version(f: &Fixture) -> Option<u32> {
    block_on(f.backend.remote_collection("acme", "pay"))
        .unwrap()
        .and_then(|c| c.current)
        .map(|v| v.number)
}

#[gpui_kit::test]
fn publish_creates_a_version(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    assert_eq!(current_version(&f), Some(1));
    std::fs::write(f.dir.path().join("a.yaml"), REQUEST.replace("GET", "POST")).unwrap();
    let out = ok(call(cx, &f, "publish", json!({})));
    assert_eq!(out["published"], true, "{out}");
    assert_eq!(out["version"], 2);
    assert_eq!(out["status"], "created");
    assert_eq!(out["collection"], "acme/pay");
    assert_eq!(current_version(&f), Some(2));
    assert!(!dialog_open(cx, &f), "no dialog");
    // The foot follows.
    let line = f.ws.read_with(cx, |ws, cx| ws.publish_line(cx).text());
    assert_eq!(line, "Published v2");
}

#[gpui_kit::test]
fn publish_reports_problems(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", LEAK), ("curl-runner.yaml", SECRET_CONFIG)]);
    let out = ok(call(cx, &f, "publish", json!({})));
    assert_eq!(out["published"], false, "{out}");
    assert_eq!(
        out["message"],
        "Fix 1 problem to publish. Same checks as curl-runner publish. Nothing was sent."
    );
    assert_eq!(
        out["problems"],
        json!([{"file": "a.yaml", "text": "a.yaml gives the secret SECRET_KEY a value. \
                Use ${SECRET_KEY} and keep the value in your Keychain."}])
    );
    assert!(
        !out.to_string().contains("hunter2"),
        "the value never shows"
    );
    assert_eq!(current_version(&f), Some(1), "nothing was sent");
    assert!(!dialog_open(cx, &f), "no problems dialog");
}

#[gpui_kit::test]
fn publish_answers_busy_while_one_runs(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    std::fs::write(f.dir.path().join("a.yaml"), REQUEST.replace("GET", "POST")).unwrap();
    let first = start(cx, &f, "publish", json!({}));
    let again = ok(call(cx, &f, "publish", json!({})));
    assert_eq!(again["busy"], true, "{again}");
    let out = ok(answer(cx, &f, &first).unwrap());
    assert_eq!(out["version"], 2);
    // Done: no longer busy; the folder matches.
    let out = ok(call(cx, &f, "publish", json!({})));
    assert_eq!(out["status"], "unchanged", "{out}");
    assert_eq!(current_version(&f), Some(2));
}

#[gpui_kit::test]
fn publish_reports_a_refusal_without_a_dialog(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    std::fs::write(f.dir.path().join("a.yaml"), REQUEST.replace("GET", "POST")).unwrap();
    f.backend
        .dev()
        .unwrap()
        .refuse_next_publish(crate::model::backend::BackendError::PlanLimit(
            "Free teams can have 3 collections.".into(),
        ));
    let e = err(call(cx, &f, "publish", json!({})));
    assert_eq!(e, "Couldn't publish: Free teams can have 3 collections.");
    assert!(!dialog_open(cx, &f));
}

#[gpui_kit::test]
fn publish_leaves_the_first_time_to_the_dialog(cx: &mut TestAppContext) {
    let f = open(cx);
    let e = err(call(cx, &f, "publish", json!({})));
    assert!(e.contains("first publish"), "{e}");
    assert!(!dialog_open(cx, &f));
}

fn access_now(f: &Fixture) -> LinkAccess {
    block_on(f.backend.team_share("acme", "pay"))
        .unwrap()
        .access
}

#[gpui_kit::test]
fn update_share_changes_access(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    let out = ok(call(cx, &f, "share_status", json!({})));
    assert_eq!(out["access"], "off", "{out}");
    let out = ok(call(cx, &f, "update_share", json!({"access": "public"})));
    assert_eq!(out["access"], "public", "{out}");
    assert_eq!(access_now(&f), LinkAccess::Public);
    let chip = f.ws.read_with(cx, |ws, _| ws.publish.share);
    assert_eq!(chip, Some((LinkAccess::Public, 0)));
    // Public to restricted: the dialog's warning, unless confirmed.
    let e = err(call(
        cx,
        &f,
        "update_share",
        json!({"access": "restricted", "add_people": ["Jane@Globex.com"]}),
    ));
    assert!(
        e.starts_with(crate::ui::share_cloud::RESTRICT_WARNING),
        "{e}"
    );
    assert!(
        e.ends_with("Pass confirm: true to make it restricted."),
        "{e}"
    );
    assert_eq!(access_now(&f), LinkAccess::Public, "nothing changed");
    let out = ok(call(
        cx,
        &f,
        "update_share",
        json!({"access": "restricted", "add_people": ["Jane@Globex.com", "*@initech.com"],
               "confirm": true}),
    ));
    assert_eq!(out["access"], "restricted", "{out}");
    let people: Vec<&str> = out["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["entry"].as_str().unwrap())
        .collect();
    assert_eq!(people, ["jane@globex.com", "*@initech.com"]);
    let chip = f.ws.read_with(cx, |ws, _| ws.publish.share);
    assert_eq!(chip, Some((LinkAccess::Restricted, 2)));
    let recorded = f.backend.dev().unwrap().recorded();
    assert!(
        recorded
            .iter()
            .any(|c| c == r#"add_share_entry("acme", "pay", "jane@globex.com", true)"#)
    );
    let out = ok(call(
        cx,
        &f,
        "update_share",
        json!({"remove_people": ["jane@globex.com"]}),
    ));
    assert_eq!(out["people"].as_array().unwrap().len(), 1, "{out}");
    // Off, as the dialog's Off: no question.
    let out = ok(call(cx, &f, "update_share", json!({"access": "off"})));
    assert_eq!(out["access"], "off");
    assert!(!dialog_open(cx, &f));
}

#[gpui_kit::test]
fn update_share_refuses_bad_input_before_sending(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    let e = err(call(cx, &f, "update_share", json!({})));
    assert_eq!(e, "Give access, add_people or remove_people.");
    let e = err(call(
        cx,
        &f,
        "update_share",
        json!({"add_people": ["jane"]}),
    ));
    assert_eq!(e, format!("jane: {}", crate::ui::share_cloud::ENTRY_HELP));
    // People go on a restricted share only.
    let e = err(call(
        cx,
        &f,
        "update_share",
        json!({"add_people": ["jane@globex.com"]}),
    ));
    assert!(e.starts_with("pay isn't restricted"), "{e}");
    let e = err(call(
        cx,
        &f,
        "update_share",
        json!({"remove_people": ["nobody@globex.com"]}),
    ));
    assert_eq!(e, "nobody@globex.com isn't on the list: it's empty.");
    assert_eq!(access_now(&f), LinkAccess::Off);
    let changes = f
        .backend
        .dev()
        .unwrap()
        .recorded()
        .into_iter()
        .filter(|c| c.contains("_share_entry(") || c.starts_with("change_team_share("))
        .count();
    assert_eq!(changes, 0, "nothing sent");
}

#[gpui_kit::test]
fn update_share_keeps_an_open_share_dialog_in_step(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.open_team_share(window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    let view = f.ws.read_with(cx, |ws, _| ws.team_share_view()).unwrap();
    ok(call(cx, &f, "update_share", json!({"access": "public"})));
    let shown = view.read_with(cx, |v, _| v.share.as_ref().map(|s| s.access));
    assert_eq!(shown, Some(LinkAccess::Public));
    assert!(dialog_open(cx, &f), "the user's dialog stays");
}

#[gpui_kit::test]
fn update_share_answers_busy_while_a_change_runs(cx: &mut TestAppContext) {
    let f = published(cx, &[("a.yaml", REQUEST)]);
    let first = start(cx, &f, "update_share", json!({"access": "public"}));
    let again = ok(call(cx, &f, "update_share", json!({"access": "off"})));
    assert_eq!(again["busy"], true, "{again}");
    let out = ok(answer(cx, &f, &first).unwrap());
    assert_eq!(out["access"], "public");
    // Done: free again.
    let out = ok(call(cx, &f, "update_share", json!({"access": "off"})));
    assert_eq!(out["access"], "off");
}

/// The owner's `Payments API` (`rates.yaml`) shared by link and added
/// here: the copy is open.
fn received(cx: &mut TestAppContext) -> (Fixture, CollectionKey) {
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
    assert_eq!(out["opened"], true, "{out}");
    // The Add dialog the link opened, closed as the user would.
    cx.update_window(f.window, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!dialog_open(cx, &f));
    (f, owner)
}

const NEWER: &str = "request:\n  name: A\n  url: https://api.example.com/v2\n  method: GET\n";

/// The owner syncs a new `rates.yaml`; the open copy is checked.
fn owner_updates(cx: &mut TestAppContext, f: &Fixture, owner: &CollectionKey) {
    let files = [SyncFile::new("rates.yaml", NEWER).with_base(Some(SyncFile::hash_of(REQUEST)))];
    block_on(f.backend.sync(owner, &files, &[])).unwrap();
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.check_open_received(window, cx))
    })
    .unwrap();
    cx.run_until_parked();
}

fn copy_root(cx: &mut TestAppContext, f: &Fixture) -> std::path::PathBuf {
    root(cx, f).unwrap()
}

#[gpui_kit::test]
fn take_update_applies_the_offer(cx: &mut TestAppContext) {
    let (f, owner) = received(cx);
    let out = ok(call(cx, &f, "received_updates", json!({})));
    let copy = &out["copies"][0];
    assert_eq!(copy["name"], "Payments API", "{out}");
    assert_eq!(copy["open"], true);
    assert_eq!(copy["update"], json!(null));
    let held = copy["version"].as_u64().unwrap();
    owner_updates(cx, &f, &owner);
    let out = ok(call(cx, &f, "received_updates", json!({})));
    let offered = out["copies"][0]["update"]["version"].as_u64().unwrap();
    assert!(offered > held, "{out}");
    assert_eq!(out["copies"][0]["update"]["local_changes"], 0);
    // The user's focus, on the open tab's editor, stays.
    let root = copy_root(cx, &f);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("rates.yaml"), window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    let focus = cx
        .update_window(f.window, |_, window, cx| {
            let h = f.ws.read(cx).focus.clone();
            h.focus(window, cx);
            h
        })
        .unwrap();
    let out = ok(call(
        cx,
        &f,
        "take_update",
        json!({"collection": "Payments API"}),
    ));
    assert_eq!(out["version"], offered, "{out}");
    assert_eq!(out["from"], copy["from"]);
    assert_eq!(
        std::fs::read_to_string(root.join("rates.yaml")).unwrap(),
        NEWER
    );
    f.ws.read_with(cx, |ws, _| {
        let ix = ws.state.position(Path::new("rates.yaml")).unwrap();
        assert_eq!(ws.state.open[ix].text, NEWER, "the tab reloads");
        assert_eq!(ws.received.as_ref().unwrap().share.version as u64, offered);
    });
    let focused = cx
        .update_window(f.window, |_, window, cx| window.focused(cx))
        .unwrap();
    assert_eq!(focused, Some(focus), "the focus stays");
    assert!(!dialog_open(cx, &f));
    let out = ok(call(cx, &f, "received_updates", json!({})));
    assert_eq!(out["copies"][0]["update"], json!(null), "{out}");
    let e = err(call(
        cx,
        &f,
        "take_update",
        json!({"collection": "Payments API"}),
    ));
    assert!(
        e.starts_with("No update is offered for Payments API"),
        "{e}"
    );
}

#[gpui_kit::test]
fn take_update_refuses_unsaved_edits_and_asks_before_replacing_changes(cx: &mut TestAppContext) {
    let (f, owner) = received(cx);
    owner_updates(cx, &f, &owner);
    let root = copy_root(cx, &f);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("rates.yaml"), window, cx);
            ws.state.open[0].set_buffer("request:\n  url: https://mine\n".into());
        })
    })
    .unwrap();
    cx.run_until_parked();
    let e = err(call(
        cx,
        &f,
        "take_update",
        json!({"collection": "Payments API"}),
    ));
    assert_eq!(
        e,
        "Payments API has unsaved changes in the editor: save or discard them first."
    );
    assert!(!dialog_open(cx, &f), "no save prompt");
    // Saved: a change of the user's, which Update replaces.
    f.ws.update(cx, |ws, _| {
        let text = ws.state.open[0].saved_text.clone();
        ws.state.open[0].set_buffer(text);
    });
    std::fs::write(root.join("rates.yaml"), "request:\n  url: https://mine\n").unwrap();
    cx.run_until_parked();
    let e = err(call(
        cx,
        &f,
        "take_update",
        json!({"collection": "Payments API"}),
    ));
    assert_eq!(
        e,
        "You've changed 1 file. Updating replaces it. Pass replace_changes: true to replace them."
    );
    let out = ok(call(
        cx,
        &f,
        "take_update",
        json!({"collection": root.display().to_string(), "replace_changes": true}),
    ));
    assert_eq!(out["collection"], "Payments API", "{out}");
    assert_eq!(
        std::fs::read_to_string(root.join("rates.yaml")).unwrap(),
        NEWER
    );
}

#[gpui_kit::test]
fn take_update_answers_busy_while_one_runs(cx: &mut TestAppContext) {
    let (f, owner) = received(cx);
    owner_updates(cx, &f, &owner);
    let first = start(cx, &f, "take_update", json!({"collection": "Payments API"}));
    let again = ok(call(
        cx,
        &f,
        "take_update",
        json!({"collection": "Payments API"}),
    ));
    assert_eq!(again["busy"], true, "{again}");
    ok(answer(cx, &f, &first).unwrap());
}

#[gpui_kit::test]
fn take_update_names_unknown_copies(cx: &mut TestAppContext) {
    let (f, _) = received(cx);
    let e = err(call(cx, &f, "take_update", json!({"collection": "Nope"})));
    assert_eq!(e, "No received copy is Nope. Copies: Payments API.");
}

#[gpui_kit::test]
fn share_tools_refuse_an_unpublished_folder(cx: &mut TestAppContext) {
    let f = open(cx);
    for tool in ["share_status", "update_share"] {
        let e = err(call(cx, &f, tool, json!({"access": "public"})));
        assert!(e.contains("isn't published"), "{tool}: {e}");
    }
}
