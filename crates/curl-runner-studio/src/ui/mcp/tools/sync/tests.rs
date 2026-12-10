use super::super::testkit::*;
use crate::model::backend::SyncFile;
use crate::ui::sync::{SYNC_DELAY, SyncLine, link_cloud};
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};
use serde_json::{Value, json};
use std::path::Path;

const BASE: &str = "request:\n  url: https://api.example.com/a\n  timeout: 30\n";
const MINE: &str = "request:\n  url: https://api.example.com/a\n  timeout: 40\n";

/// A signed-in studio on `a.yaml` and `b.yaml`, synced with Cloud.
fn synced(cx: &mut TestAppContext) -> Fixture {
    let f = open_with(cx, &[("a.yaml", BASE), ("b.yaml", BASE)]);
    link_cloud(cx, f.window, &f.ws, &f.backend);
    settle(cx, &f);
    assert!(
        matches!(line(cx, &f), SyncLine::Synced(_)),
        "{:?}",
        line(cx, &f)
    );
    f
}

/// Lets the automatic sync after a save go.
fn settle(cx: &mut TestAppContext, f: &Fixture) {
    cx.executor().advance_clock(SYNC_DELAY);
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |ws, _| ws.sync_settled()));
}

fn line(cx: &mut TestAppContext, f: &Fixture) -> SyncLine {
    f.ws.read_with(cx, |ws, _| ws.sync_line())
}

fn read(f: &Fixture, rel: &str) -> String {
    std::fs::read_to_string(f.dir.path().join(rel)).unwrap()
}

fn server_text(cx: &mut TestAppContext, f: &Fixture, rel: &str) -> Option<String> {
    let key = f.ws.read_with(cx, |ws, cx| ws.collection_key(cx).unwrap());
    crate::model::backend::testing::server_files(&*f.backend, &key)
        .into_iter()
        .find(|file| file.rel == Path::new(rel))
        .map(|file| file.text)
}

fn syncs(f: &Fixture) -> usize {
    let dev = f.backend.dev().unwrap();
    dev.recorded()
        .iter()
        .filter(|c| c.starts_with("sync("))
        .count()
}

/// One conflict on `a.yaml`: saved here as [`MINE`], Sam's on the server,
/// found by `sync_now`. Returns Sam's text and the tool's answer.
fn conflicted(cx: &mut TestAppContext) -> (Fixture, String, Value) {
    let f = synced(cx);
    f.backend.dev().unwrap().conflict_next_sync(true);
    std::fs::write(f.dir.path().join("a.yaml"), MINE).unwrap();
    let out = ok(call(cx, &f, "sync_now", json!({})));
    let theirs =
        f.ws.read_with(cx, |ws, _| ws.sync.conflicts[0].server.clone());
    assert_ne!(theirs, MINE);
    (f, theirs, out)
}

/// No conflict is left, and the next sync finds none.
fn settled(cx: &mut TestAppContext, f: &Fixture, out: &Value) {
    assert_eq!(out["sync"]["conflicts"], json!([]), "{out}");
    assert!(
        out["sync"]["line"].as_str().unwrap().starts_with("Synced"),
        "{out}"
    );
    let again = ok(call(cx, f, "sync_now", json!({})));
    assert_eq!(again["conflicts"], json!([]), "nothing conflicts next time");
}

#[gpui_kit::test]
fn sync_now_pushes_a_saved_change(cx: &mut TestAppContext) {
    let f = synced(cx);
    // Saved outside the studio, nothing synced yet.
    std::fs::write(f.dir.path().join("a.yaml"), MINE).unwrap();
    let before = syncs(&f);
    let out = ok(call(cx, &f, "sync_now", json!({})));
    assert_eq!(server_text(cx, &f, "a.yaml").as_deref(), Some(MINE));
    assert!(syncs(&f) > before);
    assert_eq!(out["pending"], 0, "{out}");
    assert_eq!(out["conflicts"], json!([]));
    assert!(out["line"].as_str().unwrap().starts_with("Synced"), "{out}");
    assert!(out["last_synced"].is_string(), "{out}");

    // As the state reads it.
    let state = ok(call(cx, &f, "sync_state", json!({})));
    assert_eq!(state, out);
}

#[gpui_kit::test]
fn sync_now_answers_busy_while_a_sync_runs(cx: &mut TestAppContext) {
    let f = synced(cx);
    f.ws.update(cx, |ws, _| ws.sync.running = true);
    let busy = ok(call(cx, &f, "sync_now", json!({})));
    assert_eq!(busy["busy"], true);
    f.ws.update(cx, |ws, _| ws.sync.running = false);
}

#[gpui_kit::test]
fn sync_now_refuses_a_collection_that_does_not_sync(cx: &mut TestAppContext) {
    // Not linked to Cloud: local only.
    let f = open(cx);
    let e = err(call(cx, &f, "sync_now", json!({})));
    assert!(e.contains("doesn't sync"), "{e}");
    let state = ok(call(cx, &f, "sync_state", json!({})));
    assert_eq!(state["line"], "Local only");
}

#[gpui_kit::test]
fn sync_state_lists_conflicts(cx: &mut TestAppContext) {
    let (f, _, out) = conflicted(cx);
    let expected = json!([{
        "path": "a.yaml",
        "kind": "changed_on_both_sides",
        "by": "Sam",
        "choices": ["keep_mine", "take_theirs", "keep_both"],
    }]);
    assert_eq!(out["conflicts"], expected, "{out}");
    assert_eq!(out["line"], "1 conflict");
    let state = ok(call(cx, &f, "sync_state", json!({})));
    assert_eq!(state["conflicts"], expected);
    assert_eq!(line(cx, &f), SyncLine::Conflicts(1));
}

#[gpui_kit::test]
fn resolve_conflict_each_choice_keep_mine(cx: &mut TestAppContext) {
    let (f, _, _) = conflicted(cx);
    let before = syncs(&f);
    let out = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_mine"}),
    ));
    assert_eq!(out["path"], "a.yaml");
    assert_eq!(out["choice"], "keep_mine");
    assert_eq!(server_text(cx, &f, "a.yaml").as_deref(), Some(MINE));
    assert_eq!(read(&f, "a.yaml"), MINE);
    assert!(syncs(&f) >= before + 2, "the push, then a sync");
    let id = f.ws.read_with(cx, |ws, cx| ws.sync_base_id(cx).unwrap());
    let base = crate::model::sync_base::load(Some(f.state.path()), &id);
    assert_eq!(base.files[Path::new("a.yaml")], SyncFile::hash_of(MINE));
    assert!(base.conflicts.is_empty() && base.held.is_empty());
    settled(cx, &f, &out);
}

#[gpui_kit::test]
fn resolve_conflict_each_choice_take_theirs(cx: &mut TestAppContext) {
    let (f, theirs, _) = conflicted(cx);
    // a.yaml open in a tab, b.yaml's editor focused.
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("a.yaml"), window, cx);
            ws.open_file(Path::new("b.yaml"), window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    let focused = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| window.focused(cx))
            .unwrap()
    };
    let editor = f.ws.read_with(cx, |ws, cx| {
        let ix = ws.state.position(Path::new("b.yaml")).unwrap();
        ws.tabs[ix].editor.read(cx).focus_handle(cx)
    });
    assert_eq!(focused(cx), Some(editor.clone()));

    let out = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "take_theirs"}),
    ));
    assert_eq!(read(&f, "a.yaml"), theirs);
    assert_eq!(server_text(cx, &f, "a.yaml"), Some(theirs.clone()));
    // The open tab took it; the focus stayed.
    f.ws.read_with(cx, |ws, _| {
        let ix = ws.state.position(Path::new("a.yaml")).unwrap();
        assert_eq!(ws.state.open[ix].text, theirs);
        assert!(!ws.state.open[ix].is_dirty());
    });
    assert_eq!(focused(cx), Some(editor));
    settled(cx, &f, &out);
}

#[gpui_kit::test]
fn resolve_conflict_each_choice_keep_both(cx: &mut TestAppContext) {
    let (f, theirs, _) = conflicted(cx);
    // Taken already: never overwritten.
    std::fs::write(f.dir.path().join("a.server.yaml"), "kept: 1\n").unwrap();
    let out = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_both"}),
    ));
    assert_eq!(read(&f, "a.yaml"), MINE);
    assert_eq!(read(&f, "a.server.yaml"), "kept: 1\n");
    assert_eq!(read(&f, "a.server-2.yaml"), theirs);
    assert_eq!(server_text(cx, &f, "a.yaml").as_deref(), Some(MINE));
    assert_eq!(server_text(cx, &f, "a.server-2.yaml"), Some(theirs));
    settled(cx, &f, &out);
}

/// Both files edited here and on the server: two conflicts.
fn two_conflicts(cx: &mut TestAppContext) -> Fixture {
    let f = synced(cx);
    let key = f.ws.read_with(cx, |ws, cx| ws.collection_key(cx).unwrap());
    let theirs: Vec<SyncFile> = ["a.yaml", "b.yaml"]
        .iter()
        .map(|rel| {
            SyncFile::new(*rel, format!("{BASE}  # {rel} theirs\n"))
                .with_base(Some(SyncFile::hash_of(BASE)))
        })
        .collect();
    futures::executor::block_on(f.backend.sync(&key, &theirs, &[])).unwrap();
    for rel in ["a.yaml", "b.yaml"] {
        std::fs::write(f.dir.path().join(rel), format!("{BASE}  # {rel} mine\n")).unwrap();
    }
    let out = ok(call(cx, &f, "sync_now", json!({})));
    assert_eq!(out["line"], "2 conflicts", "{out}");
    f
}

#[gpui_kit::test]
fn resolve_conflict_keeps_an_open_conflict_screen_in_step(cx: &mut TestAppContext) {
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    let f = two_conflicts(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.open_conflicts(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let shows = |cx: &mut TestAppContext, label: &str| {
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find_by_label(label).is_some()
        })
        .unwrap()
    };
    assert!(shows(cx, "Conflict 1 of 2"));
    assert!(shows(cx, "a.yaml changed on both sides"));

    // Not the shown one: the screen stays on a.yaml.
    let out = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "b.yaml", "choice": "take_theirs"}),
    ));
    assert_eq!(read(&f, "b.yaml"), format!("{BASE}  # b.yaml theirs\n"));
    assert_eq!(out["sync"]["line"], "1 conflict", "{out}");
    assert!(f.ws.read_with(cx, |ws, _| ws.conflicts_shown()));
    assert!(shows(cx, "Conflict 1 of 1"));
    assert!(shows(cx, "a.yaml changed on both sides"));

    // The last one: the screen closes, as its own button does.
    let out = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_mine"}),
    ));
    assert!(!f.ws.read_with(cx, |ws, _| ws.conflicts_shown()));
    let screen = f.ws.read_with(cx, |ws, cx| {
        ws.conflict_view.as_ref().unwrap().focus_handle(cx)
    });
    let focused = cx
        .update_window(f.window, |_, window, cx| window.focused(cx))
        .unwrap();
    assert_ne!(focused, Some(screen), "not left on the closed screen");
    settled(cx, &f, &out);
}

#[gpui_kit::test]
fn resolve_conflict_opens_no_screen_or_dialog(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (f, _, _) = conflicted(cx);
    let out = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_mine"}),
    ));
    settled(cx, &f, &out);
    f.ws.read_with(cx, |ws, _| {
        assert!(!ws.conflicts_shown());
        assert!(ws.conflict_view.is_none(), "never made");
    });
    assert!(
        !cx.update_window(f.window, |_, window, cx| window.has_active_dialog(cx))
            .unwrap()
    );
}

#[gpui_kit::test]
fn resolve_conflict_refuses_bad_paths_and_unsaved_edits(cx: &mut TestAppContext) {
    let (f, theirs, _) = conflicted(cx);
    let resolve = |cx: &mut TestAppContext, path: &str, choice: &str| {
        err(call(
            cx,
            &f,
            "resolve_conflict",
            json!({"path": path, "choice": choice}),
        ))
    };
    let e = resolve(cx, "../a.yaml", "keep_mine");
    assert!(!e.is_empty());
    let e = resolve(cx, "/etc/hosts", "keep_mine");
    assert!(!e.is_empty());
    let e = resolve(cx, "b.yaml", "keep_mine");
    assert_eq!(e, "No conflict on b.yaml. Conflicts: a.yaml.");
    let e = resolve(cx, "a.yaml", "merge");
    assert!(e.contains("keep_mine, take_theirs or keep_both"), "{e}");

    // Typed in the editor, not saved: refused, nothing resolved.
    edit_unsaved(cx, &f);
    let e = resolve(cx, "a.yaml", "take_theirs");
    assert!(e.contains("unsaved changes"), "{e}");
    assert_eq!(read(&f, "a.yaml"), MINE);
    assert_ne!(read(&f, "a.yaml"), theirs);
    assert_eq!(line(cx, &f), SyncLine::Conflicts(1));
}

#[gpui_kit::test]
fn resolve_conflict_reports_a_failed_push(cx: &mut TestAppContext) {
    let (f, theirs, _) = conflicted(cx);
    f.backend.dev().unwrap().set_offline(true);
    let e = err(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_both"}),
    ));
    assert_eq!(e, "You're offline. The conflict stays until you're back.");
    assert_eq!(read(&f, "a.server.yaml"), theirs, "written before the push");
    assert_eq!(line(cx, &f), SyncLine::Conflicts(1));
}

#[gpui_kit::test]
fn server_deleted_take_theirs_removes_the_file_without_asking(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let f = synced(cx);
    let c = crate::model::backend::Conflict {
        rel: "a.yaml".into(),
        local: BASE.into(),
        server: String::new(),
        server_author: "Sam".into(),
        server_at: chrono::Utc::now(),
        local_deleted: false,
        server_deleted: true,
    };
    f.ws.update(cx, |ws, _| ws.sync.conflicts = vec![c]);
    let state = ok(call(cx, &f, "sync_state", json!({})));
    assert_eq!(state["conflicts"][0]["kind"], "deleted_on_server");
    assert_eq!(
        state["conflicts"][0]["choices"],
        json!(["keep_mine", "take_theirs"])
    );
    let e = err(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_both"}),
    ));
    assert_eq!(
        e,
        "Sam deleted a.yaml on the server: keep_mine or take_theirs."
    );
    ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "take_theirs"}),
    ));
    assert!(!f.dir.path().join("a.yaml").exists());
    assert!(
        !cx.update_window(f.window, |_, window, cx| window.has_active_dialog(cx))
            .unwrap()
    );
}

#[gpui_kit::test]
fn resolve_conflict_leaves_the_focus_where_the_user_moves_it(cx: &mut TestAppContext) {
    let (f, theirs, _) = conflicted(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.open_file(Path::new("a.yaml"), window, cx);
            ws.open_file(Path::new("b.yaml"), window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    let slot = start(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "take_theirs"}),
    );
    // Mid-call, the user moves on.
    let moved = cx
        .update_window(f.window, |_, window, cx| {
            let handle = f.ws.read(cx).focus.clone();
            handle.focus(window, cx);
            handle
        })
        .unwrap();
    let out = ok(answer(cx, &f, &slot).expect("resolve_conflict answered"));
    assert_eq!(read(&f, "a.yaml"), theirs, "the tab was reloaded");
    let focused = cx
        .update_window(f.window, |_, window, cx| window.focused(cx))
        .unwrap();
    assert_eq!(focused, Some(moved), "where the user put it");
    settled(cx, &f, &out);
}

/// Every synced file removed here, and a first sync that refused to send
/// their deletions: the footer's `All files removed`.
fn emptied(cx: &mut TestAppContext) -> Fixture {
    let f = synced(cx);
    for rel in ["a.yaml", "b.yaml"] {
        std::fs::remove_file(f.dir.path().join(rel)).unwrap();
    }
    let out = ok(call(cx, &f, "sync_now", json!({})));
    assert_eq!(out["emptied"], true, "{out}");
    assert_eq!(out["line"], "All files removed · Sync now to delete them");
    assert_eq!(server_text(cx, &f, "a.yaml").as_deref(), Some(BASE));
    f
}

#[gpui_kit::test]
fn sync_now_refuses_mass_deletions_without_confirm(cx: &mut TestAppContext) {
    let f = emptied(cx);
    let e = err(call(cx, &f, "sync_now", json!({})));
    assert_eq!(
        e,
        "All files removed · Sync now to delete them: pass confirm_deletions: true to delete \
         them on the server."
    );
    let e = err(call(
        cx,
        &f,
        "sync_now",
        json!({"confirm_deletions": false}),
    ));
    assert!(e.contains("confirm_deletions"), "{e}");
    for rel in ["a.yaml", "b.yaml"] {
        assert_eq!(server_text(cx, &f, rel).as_deref(), Some(BASE), "{rel}");
    }
    let state = ok(call(cx, &f, "sync_state", json!({})));
    assert_eq!(state["emptied"], true);
}

#[gpui_kit::test]
fn sync_now_confirm_deletions_deletes_on_the_server(cx: &mut TestAppContext) {
    let f = emptied(cx);
    let out = ok(call(cx, &f, "sync_now", json!({"confirm_deletions": true})));
    assert_eq!(out["emptied"], false, "{out}");
    for rel in ["a.yaml", "b.yaml"] {
        assert_eq!(server_text(cx, &f, rel), None, "{rel}");
    }
}

#[gpui_kit::test]
fn resolve_conflict_answers_busy_while_a_sync_runs(cx: &mut TestAppContext) {
    let (f, _, _) = conflicted(cx);
    f.ws.update(cx, |ws, _| ws.sync.running = true);
    let busy = ok(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_mine"}),
    ));
    assert_eq!(busy["busy"], true);
    f.ws.update(cx, |ws, _| ws.sync.running = false);
    assert_eq!(read(&f, "a.yaml"), MINE, "nothing resolved");
    assert_eq!(line(cx, &f), SyncLine::Conflicts(1));
}

#[gpui_kit::test]
fn sync_state_reports_a_failed_sync(cx: &mut TestAppContext) {
    use crate::model::backend::BackendError;
    let f = synced(cx);
    std::fs::write(f.dir.path().join("a.yaml"), MINE).unwrap();
    f.backend
        .dev()
        .unwrap()
        .refuse_next_sync(BackendError::Invalid("Too many files.".into()));
    let out = ok(call(cx, &f, "sync_now", json!({})));
    let error = out["error"].as_str().expect("an error").to_string();
    assert!(error.starts_with("Couldn't sync: "), "{error}");
    let state = ok(call(cx, &f, "sync_state", json!({})));
    assert_eq!(state["error"], error);
    // The next sync that gets through clears it.
    let out = ok(call(cx, &f, "sync_now", json!({})));
    assert!(out.get("error").is_none(), "{out}");
    assert_eq!(server_text(cx, &f, "a.yaml").as_deref(), Some(MINE));
}

#[gpui_kit::test]
fn a_failed_resolution_shows_on_the_screen_only_for_its_conflict(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let f = two_conflicts(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| ws.open_conflicts(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let has_error = |cx: &mut TestAppContext| {
        cx.update_window(f.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("conflict-error").is_some()
        })
        .unwrap()
    };
    f.backend.dev().unwrap().set_offline(true);
    let offline = "You're offline. The conflict stays until you're back.";
    // b.yaml isn't the shown one: the screen says nothing.
    let e = err(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "b.yaml", "choice": "keep_mine"}),
    ));
    assert_eq!(e, offline);
    assert!(!has_error(cx));
    // a.yaml is: it says why.
    let e = err(call(
        cx,
        &f,
        "resolve_conflict",
        json!({"path": "a.yaml", "choice": "keep_mine"}),
    ));
    assert_eq!(e, offline);
    assert!(has_error(cx));
}
