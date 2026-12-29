use std::net::TcpListener;
use std::thread;

use brig_testkit::{Signal, one_live_worker};
use snapbox::str;

use crate::{brig_worker, new_home};

#[test]
fn a_live_worker_is_answered_with_its_name() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let url = format!("http://127.0.0.1:{}", worker.port);
    brig_worker(&home, &url, &worker.token)
        .arg("hello")
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
accepted
Worker: brig-1
Repository: brig

"#]])
        .stderr_eq("");
    let log = coordinator.stop(Signal::TERM).unwrap().stderr;
    assert!(!String::from_utf8(log).unwrap().contains(&worker.token));
}

#[test]
fn a_wrong_token_is_refused() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let url = format!("http://127.0.0.1:{}", worker.port);
    brig_worker(&home, &url, &"0".repeat(64))
        .arg("hello")
        .assert()
        .code(1)
        .stdout_eq(str![[r#"
refused: identity: this port needs the token of the Worker it belongs to

"#]])
        .stderr_eq("");
}

#[test]
fn a_coordinator_that_is_not_running_exits_3() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let url = format!("http://127.0.0.1:{}", worker.port);
    brig_worker(&home, &url, &worker.token)
        .arg("hello")
        .assert()
        .code(3)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not reach the Coordinator at http://127.0.0.1:[..]: [..]

"#]]);
}

#[test]
fn a_connection_that_is_lost_exits_3() {
    let home = new_home().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hang_up = thread::spawn(move || drop(listener.accept().unwrap()));
    brig_worker(&home, &url, "token")
        .arg("hello")
        .assert()
        .code(3)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not reach the Coordinator at http://127.0.0.1:[..]: [..]

"#]]);
    hang_up.join().unwrap();
}

#[test]
fn a_port_that_is_taken_does_not_stop_the_coordinator() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let _held = TcpListener::bind(("127.0.0.1", worker.port)).unwrap();
    let coordinator = home.start_coordinator().unwrap();
    home.brig(["status"]).assert().code(0);
    let log = coordinator.log().unwrap();
    let line = log
        .lines()
        .find(|line| line.contains("could not open a Worker's port"))
        .unwrap();
    assert!(line.contains(&worker.name), "{line}");
    assert!(line.contains(&worker.port.to_string()), "{line}");
}
