mod alert;
mod batch;
mod board;
mod command_line;
mod configuration;
mod coordinator;
mod fresh_origin;
mod github_token;
mod herdr;
mod history;
mod needs_you;
mod one_file;
mod project;
mod refusal;
mod repo;
mod repo_edit;
mod skill;
mod status;
mod task;
mod task_repository;
mod usage;
mod usage_by_stage;
mod watched_path;
mod worker;
mod worker_loop;
mod worker_open;
mod worker_repository;

use std::env;
use std::path::PathBuf;

use anyhow::Result;
use brig_testkit::BrigHome;

const BUILT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/release/brig");

fn built_program() -> PathBuf {
    env::var_os("BRIG_BUILT")
        .unwrap_or_else(|| BUILT.into())
        .into()
}

fn new_home() -> Result<BrigHome> {
    BrigHome::new(env!("CARGO_BIN_EXE_brig"))
}
