use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

use anyhow::{Context, Result};
use brig_testkit::{BrigHome, Signal};
use snapbox::str;

use crate::new_home;

fn send(address: SocketAddr, request: &str) -> io::Result<String> {
    let mut connection = TcpStream::connect(address)?;
    connection.write_all(request.as_bytes())?;
    let mut response = String::new();
    connection.read_to_string(&mut response)?;
    Ok(response)
}

pub fn get(address: SocketAddr, path: &str, session: &str) -> io::Result<String> {
    send(
        address,
        &format!(
            "GET {path} HTTP/1.1\r\nHost: {address}\r\nCookie: {session}\r\n\
             Connection: close\r\n\r\n"
        ),
    )
}

fn redeem(address: SocketAddr, link: &str) -> io::Result<String> {
    let body = format!("link={link}");
    let length = body.len();
    send(
        address,
        &format!(
            "POST /sign-in HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {length}\r\n\
             Connection: close\r\n\r\n{body}"
        ),
    )
}

fn open_board(home: &BrigHome, address: SocketAddr) -> Result<String> {
    home.brig(["board"])
        .assert()
        .code(0)
        .stdout_eq("opened\n")
        .stderr_eq("");
    let opened = home.opened_in_the_browser()?;
    let opened = opened.last().context("no browser was opened")?;
    let link = opened.strip_prefix(&format!("http://{address}/sign-in#"));
    Ok(link.context("the browser was opened elsewhere")?.to_owned())
}

pub fn sign_in(home: &BrigHome, address: SocketAddr) -> Result<String> {
    let answer = redeem(address, &open_board(home, address)?)?;
    let cookie = answer
        .lines()
        .find_map(|line| line.strip_prefix("set-cookie: "))
        .and_then(|cookie| cookie.split(';').next());
    Ok(cookie.context("no session was started")?.to_owned())
}

fn is_signed_out(answer: &str) -> bool {
    answer.starts_with("HTTP/1.1 403 ") && answer.contains("<code>brig board</code>")
}

#[test]
fn the_board_is_served_on_its_own_port_and_stops_with_the_coordinator() {
    for signal in [Signal::INT, Signal::TERM] {
        let home = new_home().unwrap();
        let coordinator = home.start_coordinator().unwrap();
        let address = coordinator.board_address().unwrap();
        assert!(address.ip().is_loopback());
        assert!(is_signed_out(&get(address, "/", "").unwrap()));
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
    fs::write(
        home.paths().config_file(),
        format!("board_port = {port}\nalert_command = []"),
    )
    .unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not listen on 127.0.0.1:[..] for the board: set `board_port` in [HOME]/config.toml to use another port: [..]

"#]]);
    assert!(!home.paths().socket().exists());
}

#[test]
fn a_link_goes_to_the_browser_only_and_signs_in_once() {
    let home = new_home().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let address = coordinator.board_address().unwrap();
    let link = open_board(&home, address).unwrap();
    assert_eq!(home.opened_in_the_browser().unwrap().len(), 1);
    assert_eq!(link.len(), 64);
    let answer = redeem(address, &link).unwrap();
    let cookie = format!("\r\nset-cookie: brig-session-{}=", address.port());
    assert!(answer.contains(&cookie), "{answer}");
    let answer = redeem(address, &link).unwrap();
    assert!(!answer.contains("\r\nset-cookie: "), "{answer}");
    let log = coordinator.log().unwrap();
    assert!(log.contains("a board session has started"), "{log}");
    assert!(!log.contains(&link), "{log}");
}

#[test]
fn a_session_survives_a_restart_and_ends_with_sign_out() {
    let home = new_home().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let address = coordinator.board_address().unwrap();
    let sessions = [(); 2].map(|()| sign_in(&home, address).unwrap());
    coordinator.stop(Signal::TERM).unwrap();
    let config = fs::read_to_string(home.paths().config_file()).unwrap();
    let same_port = format!("board_port = {}", address.port());
    let config = config.replace("board_port = \"os\"", &same_port);
    fs::write(home.paths().config_file(), config).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for session in &sessions {
        let page = get(address, "/tasks", session).unwrap();
        assert!(page.starts_with("HTTP/1.1 200 "), "{page}");
    }
    home.brig(["board", "sign-out"])
        .assert()
        .code(0)
        .stdout_eq("")
        .stderr_eq("");
    for session in &sessions {
        assert!(is_signed_out(&get(address, "/tasks", session).unwrap()));
    }
}

#[test]
fn a_browser_that_does_not_open_is_told_without_the_link() {
    let home = new_home().unwrap();
    let config = "board_port = \"os\"\nbrowser_command = [\"false\", \"--new-tab\"]\n\
                  alert_command = []\n";
    fs::write(home.paths().config_file(), config).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["board"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: could not open the browser: `false` failed with exit status: 1: `browser_command` in the configuration file is what opens it

"#]]);
}

#[test]
fn without_a_coordinator_there_is_no_board() {
    let home = new_home().unwrap();
    for arguments in [&["board"][..], &["board", "sign-out"]] {
        home.brig(arguments)
            .assert()
            .code(3)
            .stdout_eq("")
            .stderr_eq(str![[r#"
error: the Coordinator is not running: start it with `brig coordinator run`

"#]]);
    }
}
