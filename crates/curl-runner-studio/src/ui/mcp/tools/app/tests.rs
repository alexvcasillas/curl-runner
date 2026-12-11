use super::super::testkit::*;
use crate::model::settings::{CheckEvery, McpSettings, Settings};
use gpui_kit::{AppContext as _, TestAppContext};
use serde_json::json;

fn settings(cx: &mut TestAppContext, f: &Fixture) -> Settings {
    f.ws.read_with(cx, |ws, _| ws.settings.clone())
}

fn saved(f: &Fixture) -> Option<Settings> {
    let text = std::fs::read_to_string(f.state.path().join("settings.json")).ok()?;
    serde_json::from_str(&text).ok()
}

#[gpui_kit::test]
fn app_settings_has_no_assistant_section(cx: &mut TestAppContext) {
    let f = open(cx);
    let v = ok(call(cx, &f, "app_settings", json!({})));
    assert_eq!(v["editor"]["font_size"], 13);
    assert_eq!(v["sync"]["check"], "five_minutes");
    assert!(v.get("mcp").is_none(), "{v}");
}

#[gpui_kit::test]
fn update_app_settings_changes_font_size(cx: &mut TestAppContext) {
    let f = open(cx);
    let v = ok(call(
        cx,
        &f,
        "update_app_settings",
        json!({"editor": {"font_size": 15}, "sync": {"check": "on_open"}}),
    ));
    assert_eq!(v["editor"]["font_size"], 15);
    assert_eq!(v["editor"]["tab_size"], 2, "the rest stays");
    assert!(v.get("mcp").is_none());
    let now = settings(cx, &f);
    assert_eq!(now.editor.font_size, 15);
    assert_eq!(now.sync.check, CheckEvery::OnOpen);
    assert_eq!(saved(&f), Some(now));
}

#[gpui_kit::test]
fn mcp_settings_cannot_be_changed_by_tools(cx: &mut TestAppContext) {
    let f = open(cx);
    let before = settings(cx, &f);
    for args in [
        json!({"mcp": {"enabled": true}}),
        json!({"editor": {"font_size": 15, "mcp": 1}}),
        json!({"general": {"nested": [{"mcp": {}}]}}),
        json!({"MCP": {"enabled": true}}),
        json!({"editor": {"Mcp": 1}}),
    ] {
        let e = err(call(cx, &f, "update_app_settings", args));
        assert_eq!(e, "Only you can change AI assistant settings");
    }
    assert_eq!(settings(cx, &f), before);
    assert_eq!(settings(cx, &f).mcp, McpSettings::default());
    assert_eq!(saved(&f), None, "nothing was saved");
}

#[gpui_kit::test]
fn bad_input_is_refused_and_saves_nothing(cx: &mut TestAppContext) {
    let f = open(cx);
    let before = settings(cx, &f);
    let cases = [
        (json!({"editor": {"font_sise": 15}}), "editor.font_sise"),
        (json!({"colors": {}}), "Unknown setting colors"),
        (json!({"editor": {"font_size": "big"}}), "editor.font_size"),
        (json!({"editor": {"font_size": 99}}), "10 to 20"),
        (json!({"editor": {"tab_size": 3}}), "2, 4 or 8"),
        (json!({"appearance": {"theme": "light"}}), "must be dark"),
        (json!({"sync": {"check": "hourly"}}), "sync.check"),
        (json!({"editor": 3}), "editor must be an object"),
        (json!({}), "Give a setting"),
        (
            json!({"editor": {"font_size": 15, "word_wrap": 1}}),
            "word_wrap",
        ),
    ];
    for (args, want) in cases {
        let e = err(call(cx, &f, "update_app_settings", args.clone()));
        assert!(e.contains(want), "{args}: {e}");
    }
    assert_eq!(settings(cx, &f), before);
    assert_eq!(saved(&f), None);
}

#[gpui_kit::test]
fn keeps_the_assistant_settings_it_didnt_touch(cx: &mut TestAppContext) {
    let f = open(cx);
    cx.update_window(f.window, |_, window, cx| {
        f.ws.update(cx, |ws, cx| {
            ws.update_app_settings(|s| s.mcp.enabled = true, window, cx)
        })
    })
    .unwrap();
    ok(call(
        cx,
        &f,
        "update_app_settings",
        json!({"general": {"reopen_last_collection": false}}),
    ));
    let now = settings(cx, &f);
    assert!(now.mcp.enabled);
    assert!(!now.general.reopen_last_collection);
}

#[cfg(feature = "server")]
mod account {
    use super::*;
    use crate::model::backend::{BackendError, Server, testing};

    fn signed_in(cx: &mut TestAppContext, f: &Fixture) -> bool {
        f.ws.read_with(cx, |ws, _| ws.backend.account().is_some())
    }

    #[gpui_kit::test]
    fn sign_out_signs_out(cx: &mut TestAppContext) {
        let f = open(cx);
        assert!(signed_in(cx, &f));
        let v = ok(call(cx, &f, "sign_out", json!({})));
        assert_eq!(v["signed_out"], true);
        assert!(!signed_in(cx, &f));
        assert_eq!(
            err(call(cx, &f, "sign_out", json!({}))),
            "You're not signed in."
        );
    }

    #[gpui_kit::test]
    fn sign_in_waits_for_the_callback(cx: &mut TestAppContext) {
        let f = open(cx);
        testing::sign_out(&*f.backend);
        let first = start(cx, &f, "sign_in", json!({}));
        // Another call, while it waits.
        let v = ok(call(cx, &f, "sign_in", json!({})));
        assert_eq!(v["busy"], true);
        let v = ok(answer(cx, &f, &first).expect("signed in"));
        assert_eq!(v["signed_in"], true);
        assert_eq!(v["already"], false);
        assert!(signed_in(cx, &f));
        // No sign-in screen was shown, and the tool let go.
        f.ws.read_with(cx, |ws, _| {
            assert!(!ws.sign_in_shown());
            assert!(ws.assistant_sign_in.is_none());
        });
        let v = ok(call(cx, &f, "sign_in", json!({})));
        assert_eq!(v["already"], true);
    }

    #[gpui_kit::test]
    fn sign_in_reports_a_failed_callback(cx: &mut TestAppContext) {
        let f = open(cx);
        testing::sign_out(&*f.backend);
        f.backend.dev().unwrap().fail_next_sign_in(true);
        let e = err(call(cx, &f, "sign_in", json!({})));
        assert_eq!(e, BackendError::Unauthorized.to_string());
        assert!(!signed_in(cx, &f));
        f.ws.read_with(cx, |ws, _| assert!(ws.assistant_sign_in.is_none()));
        // Free again: the next one goes through.
        let v = ok(call(cx, &f, "sign_in", json!({"server": "cloud"})));
        assert_eq!(v["signed_in"], true);
    }

    #[gpui_kit::test]
    fn sign_in_refuses_while_the_screen_is_open(cx: &mut TestAppContext) {
        let f = open(cx);
        testing::sign_out(&*f.backend);
        cx.update_window(f.window, |_, window, cx| {
            f.ws.update(cx, |ws, cx| drop(ws.open_sign_in(None, window, cx)))
        })
        .unwrap();
        let e = err(call(cx, &f, "sign_in", json!({})));
        assert!(e.contains("sign-in screen is open"), "{e}");
    }

    #[gpui_kit::test]
    fn sign_in_refuses_another_server(cx: &mut TestAppContext) {
        let f = open(cx);
        testing::sign_out(&*f.backend);
        let before = f.backend.server();
        let calls = f.backend.dev().unwrap().recorded().len();
        for server in ["https://evil.example.com", "https://evil.example.com/"] {
            let e = err(call(cx, &f, "sign_in", json!({"server": server})));
            assert_eq!(e, "Only you can switch servers: use the sign-in screen.");
        }
        assert_eq!(f.backend.server(), before, "the saved server is kept");
        assert_eq!(
            f.backend.dev().unwrap().recorded().len(),
            calls,
            "nothing asked"
        );
        assert!(!signed_in(cx, &f));
        f.ws.read_with(cx, |ws, _| assert!(ws.assistant_sign_in.is_none()));
    }

    #[gpui_kit::test]
    fn sign_in_takes_the_current_server_by_name(cx: &mut TestAppContext) {
        let f = open(cx);
        testing::sign_out(&*f.backend);
        let current = f.backend.server();
        assert_eq!(current, Server::Cloud);
        let v = ok(call(cx, &f, "sign_in", json!({"server": current.url()})));
        assert_eq!(v["signed_in"], true);
    }

    #[gpui_kit::test]
    fn sign_in_refuses_cloud_from_a_self_hosted_server(cx: &mut TestAppContext) {
        let f = open(cx);
        let own = Server::SelfHosted {
            url: "https://curl.example.com".into(),
        };
        futures::executor::block_on(f.backend.set_server(own.clone())).unwrap();
        assert!(!signed_in(cx, &f));
        let calls = f.backend.dev().unwrap().recorded().len();
        for server in ["cloud", "Cloud", Server::Cloud.url()] {
            let e = err(call(cx, &f, "sign_in", json!({"server": server})));
            assert_eq!(e, "Only you can switch servers: use the sign-in screen.");
        }
        assert_eq!(f.backend.server(), own, "the saved server is kept");
        assert_eq!(
            f.backend.dev().unwrap().recorded().len(),
            calls,
            "nothing asked"
        );
        f.ws.read_with(cx, |ws, _| assert!(ws.assistant_sign_in.is_none()));
    }
}
