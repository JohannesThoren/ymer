//! The editor binaries without a window: `--help`, bad arguments, and a start
//! with no display, which must end with a clean error and never a panic. The
//! window itself cannot be exercised headlessly.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn run(exe: &str, args: &[&std::ffi::OsStr], cwd: &Path) -> (Option<i32>, String, String) {
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(cwd)
        // Without these the child cannot connect to a display on Linux.
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the binary");
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(60) {
            child.kill().unwrap();
            panic!("{exe} did not exit");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

const EDITOR: &str = env!("CARGO_BIN_EXE_ymer-editor");
const YMER: &str = env!("CARGO_BIN_EXE_ymer");

#[test]
fn ymer_editor_prints_help_and_rejects_extra_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let (code, out, _) = run(EDITOR, &["--help".as_ref()], tmp.path());
    assert_eq!(code, Some(0));
    assert!(
        out.contains("USAGE") && out.contains("welcome screen"),
        "{out}"
    );

    let (code, _, err) = run(EDITOR, &["a".as_ref(), "b".as_ref()], tmp.path());
    assert_eq!(code, Some(2));
    assert!(err.contains("too many arguments"), "{err}");
}

#[cfg(target_os = "linux")]
#[test]
fn starting_without_a_display_fails_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    for (exe, args) in [
        (EDITOR, vec![]),
        (EDITOR, vec![tmp.path().as_os_str()]),
        (YMER, vec![]),
        (YMER, vec!["edit".as_ref()]),
        (YMER, vec!["edit".as_ref(), tmp.path().as_os_str()]),
    ] {
        let (code, _, err) = run(exe, &args, tmp.path());
        assert_eq!(code, Some(1), "{exe} {args:?}: {err}");
        assert!(err.contains("no display"), "{err}");
        assert!(!err.contains("panicked"), "{err}");
    }
}

#[test]
fn ymer_edit_rejects_extra_arguments_and_help_mentions_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let (code, _, err) = run(
        YMER,
        &["edit".as_ref(), "a".as_ref(), "b".as_ref()],
        tmp.path(),
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("unexpected argument"), "{err}");

    let (code, out, _) = run(YMER, &["--help".as_ref()], tmp.path());
    assert_eq!(code, Some(0));
    assert!(out.contains("ymer edit [path]"), "{out}");
}
