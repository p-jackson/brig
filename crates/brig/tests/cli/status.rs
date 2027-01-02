use std::os::unix::net::UnixListener;
use std::{io, thread};

use anyhow::Result;
use brig_proto::host::host_service_server::{HostService, HostServiceServer};
use brig_proto::host::{
    AlertCommandStanding, Counts, GetStatusRequest, GetStatusResponse, NeedsYou,
};
use brig_testkit::{BrigHome, apart_from_the_desktop};
use snapbox::str;
use tokio::runtime::Runtime;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::transport::Server;
use tonic::{Request, Response, Status};

use crate::new_home;

struct Refuses;

struct WithoutUptime;

#[tonic::async_trait]
impl HostService for WithoutUptime {
    async fn get_status(
        &self,
        _: Request<GetStatusRequest>,
    ) -> Result<Response<GetStatusResponse>, Status> {
        Ok(Response::new(GetStatusResponse {
            version: "0.0.9".into(),
            commit: "an-older-commit".into(),
            protocol_version: 1,
            uptime_ms: None,
            ..GetStatusResponse::default()
        }))
    }
}

#[tonic::async_trait]
impl HostService for Refuses {
    async fn get_status(
        &self,
        _: Request<GetStatusRequest>,
    ) -> Result<Response<GetStatusResponse>, Status> {
        Err(Status::failed_precondition("restart the Coordinator"))
    }
}

pub struct WithTrouble {
    pub is_read: bool,
}

#[tonic::async_trait]
impl HostService for WithTrouble {
    async fn get_status(
        &self,
        _: Request<GetStatusRequest>,
    ) -> Result<Response<GetStatusResponse>, Status> {
        let failure = if self.is_read {
            "could not write to the database: the Coordinator's log says why"
        } else {
            "could not read the database: the Coordinator's log says why"
        };
        Ok(Response::new(GetStatusResponse {
            version: "0.1.0".into(),
            commit: "a-commit".into(),
            protocol_version: 21,
            uptime_ms: Some(61_000),
            alert_command: AlertCommandStanding::Worked.into(),
            needs_you: self.is_read.then(NeedsYou::default),
            counts: self.is_read.then(Counts::default),
            needs_you_failure: Some(failure.into()),
            ..GetStatusResponse::default()
        }))
    }
}

pub fn serve(home: &BrigHome, service: impl HostService) -> Result<Runtime> {
    std::fs::create_dir_all(home.paths().data_directory())?;
    let runtime = Runtime::new()?;
    let listener = {
        let _context = runtime.enter();
        tokio::net::UnixListener::bind(home.paths().socket())?
    };
    runtime.spawn(Server::builder().serve_with_incoming(
        HostServiceServer::new(service),
        UnixListenerStream::new(listener),
    ));
    Ok(runtime)
}

#[test]
fn a_database_that_cannot_be_read_hides_nothing_else_and_exits_1() {
    let home = new_home().unwrap();
    let _serving = serve(&home, WithTrouble { is_read: false }).unwrap();
    home.brig(["status"])
        .assert()
        .code(1)
        .stdout_eq(str![[r#"
Needs you: not known, because the Coordinator could not read the database: the Coordinator's log says why

Version: [VERSION] (a-commit)
Protocol version: 21
Up for: 1m 1s
Alerts: the command worked when it last ran
Lead's skills: not installed: run `brig skill install`

"#]])
        .stderr_eq(str![[r#"
error: the Coordinator could not read the database: the Coordinator's log says why

"#]]);
    home.brig(["status", "--json"])
        .assert()
        .code(1)
        .stdout_eq(str![[r#"
{
  "reachable": true,
  "needs_you_failure": "could not read the database: the Coordinator's log says why",
  "version": "[VERSION]",
  "commit": "a-commit",
  "protocol_version": 21,
  "uptime_ms": 61000,
  "alert_command": "worked",
  "lead_skills": "not_installed"
}

"#]]);
}

#[test]
fn refusals_that_could_not_be_written_never_look_like_nothing() {
    let home = new_home().unwrap();
    let _serving = serve(&home, WithTrouble { is_read: true }).unwrap();
    home.brig(["status"])
        .assert()
        .code(1)
        .stdout_eq(str![[r#"
Needs you:
  The newest Refusals may be missing, because the Coordinator could not write to the database: the Coordinator's log says why

Version: [VERSION] (a-commit)
...

"#]])
        .stderr_eq(str![[r#"
error: the Coordinator could not write to the database: the Coordinator's log says why

"#]]);
}

#[test]
fn a_running_coordinator_is_shown() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["status"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Needs you: nothing

Version: [VERSION] ([COMMIT])
Protocol version: 21
Up for: [..]s
Alerts: none sent since the Coordinator started: `brig alert test` sends a sample
Lead's skills: not installed: run `brig skill install`
Waiting for you: 0
Free Workers: none
Refusals not seen: 0

"#]])
        .stderr_eq("");
}

#[test]
fn json_holds_the_same() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["status", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "reachable": true,
  "needs_you": {
    "tasks": [],
    "all_tasks": 0,
    "silent_workers": [],
    "all_silent_workers": 0,
    "unavailable_workers": [],
    "all_unavailable_workers": 0,
    "unseen_refusals": 0
  },
  "version": "[VERSION]",
  "commit": "[COMMIT]",
  "protocol_version": 21,
  "uptime_ms": [..],
  "alert_command": "not_run",
  "lead_skills": "not_installed",
  "counts": {
    "waiting_for_you": 0,
    "free_workers": [],
    "all_free_workers": 0,
    "unseen_refusals": 0
  }
}

"#]])
        .stderr_eq("");
}

#[test]
fn without_a_coordinator_it_says_how_to_start_one() {
    let home = new_home().unwrap();
    home.brig(["status"])
        .assert()
        .code(3)
        .stdout_eq(str![[r#"
Version: [VERSION] ([COMMIT])
Lead's skills: not installed: run `brig skill install`

"#]])
        .stderr_eq(str![[r#"
error: the Coordinator is not running: start it with `brig coordinator run`

"#]]);
}

#[test]
fn json_without_a_coordinator_says_so_too() {
    let home = new_home().unwrap();
    home.brig(["status", "--json"])
        .assert()
        .code(3)
        .stdout_eq(str![[r#"
{
  "reachable": false,
  "version": "[VERSION]",
  "commit": "[COMMIT]",
  "lead_skills": "not_installed"
}

"#]])
        .stderr_eq(str![[r#"
error: the Coordinator is not running: start it with `brig coordinator run`

"#]]);
}

#[test]
fn output_nobody_reads_does_not_hide_that_there_is_no_coordinator() {
    let home = new_home().unwrap();
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let output = apart_from_the_desktop(env!("CARGO_BIN_EXE_brig"))
        .arg("status")
        .env("BRIG_HOME", home.path())
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("`brig coordinator run`"), "{message}");
}

#[test]
fn a_connection_that_is_lost_exits_3() {
    let home = new_home().unwrap();
    std::fs::create_dir(home.paths().data_directory()).unwrap();
    let listener = UnixListener::bind(home.paths().socket()).unwrap();
    let hang_up = thread::spawn(move || drop(listener.accept().unwrap()));
    home.brig(["status"])
        .assert()
        .code(3)
        .stdout_eq(str![[r#"
Version: [VERSION] ([COMMIT])
Lead's skills: not installed: run `brig skill install`

"#]])
        .stderr_eq(str![[r#"
error: could not reach the Coordinator: [..]

"#]]);
    hang_up.join().unwrap();
}

#[test]
fn a_refusal_exits_1() {
    let home = new_home().unwrap();
    let _serving = serve(&home, Refuses).unwrap();
    home.brig(["status"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: restart the Coordinator

"#]]);
}

#[test]
fn a_coordinator_of_an_older_build_is_shown_without_what_it_does_not_say() {
    let home = new_home().unwrap();
    let _serving = serve(&home, WithoutUptime).unwrap();
    home.brig(["status"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Needs you: not known, because the running Coordinator is of an older build: restart it

Version: 0.0.9 (an-older-commit)
Protocol version: 1
Lead's skills: not installed: run `brig skill install`

"#]])
        .stderr_eq("");
}

#[test]
fn a_coordinator_that_does_not_know_a_command_has_to_be_restarted() {
    let home = new_home().unwrap();
    let _serving = serve(&home, WithoutUptime).unwrap();
    home.brig(["project", "list"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: it does not know this command: restart the Coordinator

"#]]);
}
