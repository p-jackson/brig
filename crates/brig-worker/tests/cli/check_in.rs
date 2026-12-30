use std::fs;
use std::io;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
use brig_proto::worker::{
    HelloRequest, HelloResponse, NextTaskRequest, NextTaskResponse, RefusalReason,
};
use brig_testkit::{BrigHome, LiveWorker, live_workers_with_no_repository};
use snapbox::cmd::OutputAssert;
use snapbox::str;
use tokio::runtime::Runtime;
use tonic::transport::Server;
use tonic::transport::server::TcpIncoming;
use tonic::{Request, Response, Status};

use crate::{add_report, brig_worker, new_home, run_as, start_with_a_project};

const WELL_INSIDE_THE_LIMIT_OF_THE_HOOK: Duration = Duration::from_secs(4);

fn check_in(home: &BrigHome, worker: &LiveWorker) -> OutputAssert {
    let url = format!("http://127.0.0.1:{}", worker.port);
    let check_in = brig_worker(home, &url, &worker.token).arg("check-in");
    check_in.assert().stdout_eq("")
}

fn forget_the_last_call(home: &BrigHome) -> io::Result<()> {
    fs::remove_file(home.path().join("agent/.brig-worker.json"))
}

#[test]
fn a_cancelled_task_is_told_at_every_firing_until_the_next_next() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    run_as(&home, ada, &["next"]).code(0);
    check_in(&home, ada).code(0).stderr_eq("");
    home.brig(["task", "cancel", "1"]).assert().code(0);
    check_in(&home, ada).code(0).stderr_eq("");

    forget_the_last_call(&home).unwrap();
    let told = || {
        check_in(&home, ada).code(2).stderr_eq(str![[r#"
Task 1 was cancelled: Look into caching
This Worker no longer holds the Task. Stop work on it now. Do not commit, push or open anything more. Tell the Operator so in one line.

"#]]);
    };
    told();
    drop(coordinator);
    told();

    let _coordinator = home.start_coordinator().unwrap();
    run_as(&home, ada, &["next"]).code(0).stdout_eq(str![[r#"
accepted
There is no Task for this Worker now

"#]]);
    check_in(&home, ada).code(0).stderr_eq("");
    forget_the_last_call(&home).unwrap();
    check_in(&home, ada).code(0).stderr_eq("");
}

struct RefusesATask;

#[tonic::async_trait]
impl WorkerService for RefusesATask {
    async fn hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloResponse>, Status> {
        Ok(Response::new(HelloResponse::default()))
    }

    async fn next_task(
        &self,
        _: Request<NextTaskRequest>,
    ) -> Result<Response<NextTaskResponse>, Status> {
        Err(RefusalReason::CoordinatorFailed.status())
    }
}

#[test]
fn a_next_that_got_no_answer_does_not_stop_the_telling() {
    let home = new_home().unwrap();
    let notes = home.path().join("agent/.brig-worker.json");
    fs::write(notes, r#"{"no_longer_held":"Task 1 was cancelled: One"}"#).unwrap();
    let runtime = Runtime::new().unwrap();
    let _inside = runtime.enter();
    let incoming = TcpIncoming::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let url = format!("http://{}", incoming.local_addr().unwrap());
    let service = WorkerServiceServer::new(RefusesATask);
    runtime.spawn(Server::builder().serve_with_incoming(service, incoming));
    for (command, code) in [("check-in", 2), ("next", 1), ("check-in", 2)] {
        let command = brig_worker(&home, &url, "token").arg(command);
        command.assert().code(code);
    }
}

#[test]
fn a_completed_task_is_not_told() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    let file = home.path().join("file.md");
    fs::write(&file, "- What there is\n").unwrap();
    let file = file.to_str().unwrap();
    for arguments in [
        &["next"][..],
        &["attach", "--task", "1", "--label", "plan", file],
        &["plan", "--task", "1", "--plan", "1"],
        &["attach", "--task", "1", "--label", "report", file],
        &["report", "--task", "1", "--report", "2"],
    ] {
        run_as(&home, ada, arguments).code(0);
    }
    check_in(&home, ada).code(0).stderr_eq("");
}

#[test]
fn a_closed_port_and_one_that_never_answers_are_passed_over_in_silence() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    check_in(&home, ada).code(0).stderr_eq("");

    forget_the_last_call(&home).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", ada.port)).unwrap();
    let started = Instant::now();
    check_in(&home, ada).code(0).stderr_eq("");
    assert!(started.elapsed() < WELL_INSIDE_THE_LIMIT_OF_THE_HOOK);

    listener.set_nonblocking(true).unwrap();
    drop(listener.accept().unwrap());
    check_in(&home, ada).code(0).stderr_eq("");
    assert!(listener.accept().is_err());
}

#[test]
fn a_fault_in_its_environment_is_not_told_to_the_model() {
    let home = new_home().unwrap();
    brig_worker(&home, "", "token")
        .arg("check-in")
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq("error: BRIG_COORDINATOR_URL is not set\n");
}
