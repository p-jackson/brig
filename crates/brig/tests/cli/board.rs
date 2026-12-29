use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

use brig_testkit::Signal;
use snapbox::str;

use crate::new_home;

pub fn get(address: SocketAddr, path: &str) -> io::Result<String> {
    let mut connection = TcpStream::connect(address)?;
    write!(
        connection,
        "GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    connection.read_to_string(&mut response)?;
    Ok(response)
}

#[test]
fn the_board_is_served_on_its_own_port_and_stops_with_the_coordinator() {
    for signal in [Signal::INT, Signal::TERM] {
        let home = new_home().unwrap();
        let coordinator = home.start_coordinator().unwrap();
        let address = coordinator.board_address().unwrap();
        assert!(address.ip().is_loopback());
        let page = get(address, "/").unwrap();
        assert!(page.starts_with("HTTP/1.1 200 "), "{page}");
        let output = coordinator.stop(signal).unwrap();
        assert_eq!(output.status.code(), Some(0), "{signal:?}");
        assert!(TcpStream::connect(address).is_err());
    }
}

#[test]
fn a_board_port_that_is_taken_refuses_the_start() {
    let home = new_home().unwrap();
    let other_program = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other_program.local_addr().unwrap().port();
    fs::write(home.paths().config_file(), format!("board_port = {port}")).unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not listen on 127.0.0.1:[..] for the board: set `board_port` in [HOME]/config.toml to use another port: [..]

"#]]);
    assert!(!home.paths().socket().exists());
}
