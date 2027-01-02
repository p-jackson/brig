use std::fs;
use std::sync::Arc;

use anyhow::Result;
use brig_coordinator::{Clock, Coordinator, Door, with_coordinator};
use brig_domain::{ProjectRename, TaskEdit};
use brig_proto::host::edit_task_request::NewDescription;
use brig_proto::host::host_service_server::{HostService, HostServiceServer};
use brig_proto::host::{
    AddTasksRequest, EditTaskRequest, GetHistoryRequest, GetHistoryResponse, HostSideChange,
    NewTask, ProjectCreated, TaskKind, host_side_change,
};
use brig_testkit::BrigHome;
use snapbox::str;
use tokio::runtime::Runtime;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::transport::Server;
use tonic::{Request, Response, Status};

use crate::new_home;

struct WithALongRecord;

#[tonic::async_trait]
impl HostService for WithALongRecord {
    async fn get_history(
        &self,
        _: Request<GetHistoryRequest>,
    ) -> Result<Response<GetHistoryResponse>, Status> {
        let name = "a".repeat(65 * 1024 * 1024);
        let change = host_side_change::Change::ProjectCreated(ProjectCreated { name });
        Ok(Response::new(GetHistoryResponse {
            changes: vec![HostSideChange {
                change: Some(change),
                ..Default::default()
            }],
        }))
    }
}

fn home_with_changes() -> Result<BrigHome> {
    let home = new_home()?;
    let (time, clock) = Clock::set_at("2026-12-28T10:59:59Z".parse()?);
    let act = async |coordinator: &Arc<Coordinator>| {
        let web = "web".parse()?;
        coordinator.create_project(&web, Door::Socket).await?;
        time.set("2026-12-28T11:00:00Z".parse()?);
        let rename = ProjectRename {
            old_name: web,
            new_name: "site".parse()?,
        };
        coordinator.rename_project(&rename, Door::Board).await?;
        anyhow::Ok(())
    };
    Runtime::new()?.block_on(with_coordinator(home.paths(), clock, async |coordinator| {
        act(coordinator).await
    }))??;
    Ok(home)
}

#[test]
fn it_shows_every_change_with_its_time_and_its_door() {
    let home = home_with_changes().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["coordinator", "history"])
        .env("TZ", "Pacific/Auckland")
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
2026-12-28 23:59:59  socket  created Project web
2026-12-29 00:00:00  board   renamed Project web to site

"#]])
        .stderr_eq("");
    home.brig(["coordinator", "history", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "changes": [
    {
      "at_ms": 1798455599000,
      "door": "socket",
      "kind": "project_created",
      "name": "web"
    },
    {
      "at_ms": 1798455600000,
      "door": "board",
      "kind": "project_renamed",
      "old_name": "web",
      "new_name": "site"
    }
  ]
}

"#]])
        .stderr_eq("");
}

#[test]
fn since_starts_at_midnight_where_the_operator_is() {
    let home = home_with_changes().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let history = |time_zone, date| {
        home.brig(["coordinator", "history", "--since", date])
            .env("TZ", time_zone)
            .assert()
            .code(0)
    };
    history("Pacific/Auckland", "2026-12-29").stdout_eq(str![[r#"
2026-12-29 00:00:00  board   renamed Project web to site

"#]]);
    history("UTC", "2026-12-28").stdout_eq(str![[r#"
2026-12-28 10:59:59  socket  created Project web
2026-12-28 11:00:00  board   renamed Project web to site

"#]]);
    history("UTC", "2026-12-29").stdout_eq("");
}

#[test]
fn a_change_made_by_a_command_came_through_the_socket() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["project", "add", "web"]).assert().code(0);
    home.brig(["project", "add", "web"]).assert().code(1);
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  created Project web

"#]]);
}

#[test]
fn many_edits_of_a_long_description_can_still_be_read() {
    const EDITS: usize = 40;
    let home = new_home().unwrap();
    let act = async |coordinator: &Arc<Coordinator>| {
        coordinator
            .create_project(&"web".parse()?, Door::Socket)
            .await?;
        let task = NewTask {
            project: "web".into(),
            kind: TaskKind::Report.into(),
            title: "Look".into(),
            ticket: Some("ENG-1".into()),
            ..Default::default()
        };
        let tasks = AddTasksRequest { tasks: vec![task] }.try_into()?;
        coordinator.add_tasks(&tasks, Door::Socket).await?;
        for letter in ["a", "b"].into_iter().cycle().take(EDITS) {
            let description = letter.repeat(64 * 1024);
            let edit: TaskEdit = EditTaskRequest {
                id: 1,
                new_description: Some(NewDescription::Description(description)),
                ..Default::default()
            }
            .try_into()?;
            coordinator.edit_task(&edit, Door::Socket).await?;
        }
        anyhow::Ok(())
    };
    let done = with_coordinator(home.paths(), Clock::system(), async |coordinator| {
        act(coordinator).await
    });
    Runtime::new().unwrap().block_on(done).unwrap().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for arguments in [&["task", "history", "1"][..], &["coordinator", "history"]] {
        let shown = home.brig(arguments).assert().code(0).stderr_eq("");
        let shown = String::from_utf8_lossy(&shown.get_output().stdout).into_owned();
        assert_eq!(shown.matches("edited Task 1").count(), EDITS);
    }
}

#[test]
fn a_record_too_long_for_one_answer_says_to_use_since() {
    let home = new_home().unwrap();
    fs::create_dir(home.paths().data_directory()).unwrap();
    let runtime = Runtime::new().unwrap();
    let _context = runtime.enter();
    let listener = tokio::net::UnixListener::bind(home.paths().socket()).unwrap();
    runtime.spawn(Server::builder().serve_with_incoming(
        HostServiceServer::new(WithALongRecord),
        UnixListenerStream::new(listener),
    ));
    home.brig(["coordinator", "history"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the record is too long to show at once: start from a later day with `--since`

"#]]);
}
