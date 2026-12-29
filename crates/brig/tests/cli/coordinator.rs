use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;
use std::{fs, io};

use brig_testkit::Signal;
use snapbox::str;

use crate::new_home;

fn mode(path: &Path) -> std::io::Result<u32> {
    Ok(fs::metadata(path)?.permissions().mode() & 0o777)
}

#[test]
fn the_socket_is_for_its_owner_only() {
    let home = new_home().unwrap();
    let data = home.paths().data_directory();
    fs::create_dir(data).unwrap();
    fs::set_permissions(data, fs::Permissions::from_mode(0o755)).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    assert_eq!(mode(&home.paths().socket()).unwrap(), 0o600);
    assert_eq!(mode(data).unwrap(), 0o700);
}

#[test]
fn either_signal_stops_it() {
    for signal in [Signal::INT, Signal::TERM] {
        let home = new_home().unwrap();
        let coordinator = home.start_coordinator().unwrap();
        let output = coordinator.stop(signal).unwrap();
        assert_eq!(output.status.code(), Some(0), "{signal:?}");
        assert_eq!(output.stdout, b"");
        let log = String::from_utf8(output.stderr).unwrap();
        assert!(log.contains("the Coordinator has stopped"), "{log}");
        assert!(!home.paths().socket().exists());
        home.brig(["status"]).assert().code(3);
    }
}

#[test]
fn it_stops_cleanly_when_nobody_reads_its_log() {
    let home = new_home().unwrap();
    let (reader, writer) = io::pipe().unwrap();
    let coordinator = home.start_coordinator_logging_to(writer).unwrap();
    drop(reader);
    let output = coordinator.stop(Signal::INT).unwrap();
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_second_coordinator_is_refused_and_the_first_carries_on() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: another Coordinator is already running on [HOME]/data/coordinator.sock

"#]]);
    home.brig(["status"]).assert().code(0);
}

#[test]
fn a_socket_left_behind_does_not_stop_the_next_one() {
    let home = new_home().unwrap();
    let killed = home.start_coordinator().unwrap();
    killed.stop(Signal::KILL).unwrap();
    let left_behind = fs::symlink_metadata(home.paths().socket()).unwrap();
    assert!(left_behind.file_type().is_socket());
    home.brig(["status"]).assert().code(3).stderr_eq(str![[r#"
error: the Coordinator is not running: start it with `brig coordinator run`

"#]]);

    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["status"]).assert().code(0);
}

#[test]
fn a_file_that_is_not_a_socket_is_left_alone() {
    let home = new_home().unwrap();
    let socket = home.paths().socket();
    fs::create_dir(home.paths().data_directory()).unwrap();
    fs::write(&socket, "kept").unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stderr_eq(str![[r#"
error: could not listen on [HOME]/data/coordinator.sock: [..]

"#]]);
    assert_eq!(fs::read_to_string(&socket).unwrap(), "kept");
}
