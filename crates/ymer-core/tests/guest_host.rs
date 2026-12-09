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
