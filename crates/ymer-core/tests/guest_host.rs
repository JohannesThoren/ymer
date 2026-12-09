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
