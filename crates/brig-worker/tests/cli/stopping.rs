use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::{Duration, Instant};

use brig_testkit::{Signal, one_live_worker};
use snapbox::str;

use crate::{brig_worker, new_home};

const DEADLINE: Duration = Duration::from_secs(5);
const TIME_TO_EXIT: Duration = Duration::from_secs(4);

#[test]
fn a_restart_is_ridden_out_by_retrying() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let url = format!("http://127.0.0.1:{}", worker.port);
    let coordinator = home.start_coordinator().unwrap();
    coordinator.stop(Signal::TERM).unwrap();

    let while_it_is_down = TcpListener::bind(("127.0.0.1", worker.port)).unwrap();
    let hello = brig_worker(&home, &url, &worker.token).arg("hello");
    let hello = thread::spawn(move || hello.assert());
    drop(while_it_is_down.accept().unwrap());
    drop(while_it_is_down);
    let _coordinator = home.start_coordinator().unwrap();
    hello
        .join()
        .unwrap()
        .code(0)
        .stdout_eq(str![[r#"
accepted
Worker: brig-1
Repository: brig

"#]])
        .stderr_eq("");
}

#[test]
fn silent_connections_do_not_keep_the_coordinator_from_stopping() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let mut on_the_port = TcpStream::connect(("127.0.0.1", worker.port)).unwrap();
    let mut on_the_socket = UnixStream::connect(home.paths().socket()).unwrap();
    on_the_port.read_exact(&mut [0]).unwrap();
    on_the_socket.read_exact(&mut [0]).unwrap();

    let asked = Instant::now();
    let output = coordinator.stop(Signal::TERM).unwrap();
    assert!(asked.elapsed() < DEADLINE + TIME_TO_EXIT);
    assert_eq!(output.status.code(), Some(0));
    let log = String::from_utf8(output.stderr).unwrap();
    assert!(
        log.contains("dropped the connections that were still open"),
        "{log}"
    );
}
