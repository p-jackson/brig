use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::{CreateProjectRequest, ListProjectsRequest, RenameProjectRequest};
use serde::Serialize;

use crate::client::call;
use crate::output::print_json;

#[derive(Serialize)]
struct Report {
    projects: Vec<Project>,
}

#[derive(Serialize)]
struct Project {
    name: String,
}

pub fn add(paths: &Paths, name: String) -> Result<()> {
    let request = CreateProjectRequest { name };
    call(paths, async |client| client.create_project(request).await)?;
    Ok(())
}

pub fn rename(paths: &Paths, old_name: String, new_name: String) -> Result<()> {
    let request = RenameProjectRequest { old_name, new_name };
    call(paths, async |client| client.rename_project(request).await)?;
    Ok(())
}

pub fn list(paths: &Paths, json: bool) -> Result<()> {
    let answer = call(paths, async |client| {
        client.list_projects(ListProjectsRequest {}).await
    })?;
    let projects = answer
        .projects
        .into_iter()
        .map(|project| Project { name: project.name })
        .collect();
    let report = Report { projects };
    if json {
        return print_json(&report);
    }
    let mut stdout = io::stdout().lock();
    for project in report.projects {
        writeln!(stdout, "{}", project.name)?;
    }
    Ok(())
}
