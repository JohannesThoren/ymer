//! Guest helpers for the host imports added for E-18, E-14, E-13 and E-10, answered on native
//! by `guest::test_host`.

use ymer_core::guest::{self, Platform, test_host};

#[test]
fn launch_args_unix_seconds_and_platform() {
    test_host::reset();
    assert_eq!(guest::launch_arg("level"), None);
    assert_eq!(guest::unix_seconds(), 0);
    assert_eq!(guest::platform(), Platform::Unknown);
    test_host::set(|h| {
        h.launch_args.insert("level".into(), "forest-2".into());
        h.launch_args.insert("long".into(), "x".repeat(3000));
        h.unix_seconds = 1_765_000_000;
        h.platform = 2;
    });
    assert_eq!(guest::launch_arg("level").as_deref(), Some("forest-2"));
    assert_eq!(
        guest::launch_arg("long").map(|v| v.len()),
        Some(3000),
        "grows past 1 KiB"
    );
    assert_eq!(guest::launch_arg("bad key"), None);
    assert_eq!(guest::unix_seconds(), 1_765_000_000);
    assert_eq!(guest::platform(), Platform::Web);
}

#[test]
fn mouse_pressed_wheel_ui_pointer_and_screen_to_world() {
    use ymer_core::guest::MouseButton;
    test_host::reset();
    assert!(!guest::mouse_pressed(MouseButton::Left));
    assert_eq!(guest::mouse_wheel(), (0.0, 0.0));
    assert!(!guest::ui_has_pointer());
    assert_eq!(guest::screen_to_world(1.0, 2.0), None);
    test_host::set(|h| {
        h.mouse_pressed = vec![MouseButton::Left];
        h.wheel = (0.0, -1.5);
        h.ui_pointer = true;
        h.screen_to_world = Some(|x, y| (x / 10.0, -y / 10.0, 0.0));
    });
    assert!(guest::mouse_pressed(MouseButton::Left));
    assert!(!guest::mouse_pressed(MouseButton::Right));
    assert_eq!(guest::mouse_wheel(), (0.0, -1.5));
    assert!(guest::ui_has_pointer());
    assert_eq!(guest::screen_to_world(20.0, 30.0), Some((2.0, -3.0, 0.0)));
}

#[test]
fn text_input_and_new_key_codes() {
    use ymer_core::guest::Key;
    test_host::reset();
    assert_eq!(guest::text_input(), "");
    test_host::set(|h| {
        h.typed = "hej å".into();
        h.keys_pressed = vec![Key::Backspace, Key::F5];
    });
    assert_eq!(guest::text_input(), "hej å");
    assert!(guest::key_pressed(Key::Backspace) && guest::key_pressed(Key::F5));
    assert_eq!(Key::Numpad0 as u32, 72);
}

#[test]
fn text_field_node_and_changes_in_the_ui_context() {
    use ymer_core::guest::{Ui, UiCtx, UiNode};
    let json = Ui::new()
        .node(
            UiNode::text_field("name", "Å\"sa")
                .placeholder("Your name")
                .password(true),
        )
        .finish_json();
    assert_eq!(
        json,
        r#"{"version":1,"nodes":[{"kind":"text_field","id":"name","value":"Å\"sa","placeholder":"Your name","password":true}]}"#
    );

    let mut blob = Vec::new();
    for f in [800.0f32, 600.0, 1.0] {
        blob.extend(f.to_le_bytes());
    }
    blob.extend(0u32.to_le_bytes());
    let old = UiCtx::from_blob(0.0, &blob).unwrap();
    assert!(
        old.changes().is_empty(),
        "a blob without the change section still parses"
    );
    blob.extend(1u32.to_le_bytes());
    for s in ["name", "Åsa"] {
        blob.extend((s.len() as u32).to_le_bytes());
        blob.extend(s.as_bytes());
    }
    let ctx = UiCtx::from_blob(0.0, &blob).unwrap();
    assert_eq!(ctx.changed("name"), Some("Åsa"));
    assert_eq!(ctx.changed("other"), None);
    assert_eq!(ctx.changes(), [("name".to_string(), "Åsa".to_string())]);
    blob.truncate(blob.len() - 1);
    assert!(
        UiCtx::from_blob(0.0, &blob).is_err(),
        "a cut change is an error"
    );
}

#[test]
fn scene_helpers() {
    use ymer_core::guest::scene::{self, SceneError};
    test_host::reset();
    test_host::set(|h| {
        h.assets
            .insert("levels/2.scene".into(), b"(entities: [])".to_vec());
        h.storage.insert("slot1".into(), b"(entities: [])".to_vec());
        h.scene_current = "scenes/main.scene".into();
    });
    assert_eq!(scene::current(), "scenes/main.scene");
    assert_eq!(scene::load("levels/2.scene"), Ok(()));
    assert_eq!(scene::load("storage:slot1"), Ok(()));
    assert_eq!(scene::load("levels/9.scene"), Err(SceneError::NotFound));
    assert_eq!(scene::load("../x"), Err(SceneError::InvalidPath));
    assert_eq!(scene::save("storage:slot2"), Ok(()));
    assert_eq!(scene::save("levels/2.scene"), Err(SceneError::InvalidPath));
    let id = scene::spawn("levels/2.scene", 5).expect("an id");
    assert!(id > 0);
    assert_eq!(scene::spawn("nope.scene", 0), None);
    test_host::set(|h| {
        assert_eq!(
            h.scene_calls,
            [
                "load levels/2.scene",
                "load storage:slot1",
                "save storage:slot2",
                "spawn levels/2.scene 5",
            ]
        );
    });
}
