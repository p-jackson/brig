use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::Command;

use brig_testkit::{BrigHome, Signal, one_live_worker};
use snapbox::str;

use crate::board::{get, sign_in};
use crate::built_program;

fn unpacked(home: &BrigHome) -> io::Result<Vec<PathBuf>> {
    let mut directories = Vec::new();
    for entry in fs::read_dir(home.paths().data_directory())? {
        let path = entry?.path();
        if path.is_dir() {
            directories.push(path);
        }
    }
    Ok(directories)
}

fn assets_of(page: &str) -> Vec<&str> {
    [" href=\"", " src=\""]
        .into_iter()
        .flat_map(|attribute| page.split(attribute).skip(1))
        .filter_map(|rest| rest.split('"').next())
        .filter(|address| address.starts_with("/_topcoat/assets/"))
        .collect()
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn the_one_brig_copied_alone_has_everything_it_needs() {
    let elsewhere = tempfile::tempdir().unwrap();
    let program = elsewhere.path().join("brig");
    let copied = Command::new("cp")
        .arg(built_program())
        .arg(&program)
        .status();
    assert!(copied.unwrap().success());
    let home = BrigHome::new(program).unwrap();

    let coordinator = home.start_coordinator().unwrap();
    let board = coordinator.board_address().unwrap();
    let page = get(board, "/tasks", &sign_in(&home, board).unwrap()).unwrap();
    let assets = assets_of(&page);
    assert_eq!(assets.len(), 6, "{page}");
    for asset in assets {
        let answer = get(board, asset, "").unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 "), "{asset}: {answer}");
    }
    coordinator.stop(Signal::TERM).unwrap();
    let directories = unpacked(&home).unwrap();
    assert_eq!(directories.len(), 1, "{directories:?}");
    let directory = &directories[0];
    for file in [
        "brig-work/SKILL.md",
        "brig-work/open.md",
        "brig-work/pull-request.md",
        "brig-work/report.md",
        "brig-work/sensitive-areas.md",
        "brig-work/ticket.md",
        "brig-work/update.md",
        "brig-work/verdict.md",
        "brig-review-interface/SKILL.md",
    ] {
        let skills = directory.join("kits/brig-worker/skills");
        assert!(skills.join(file).is_file(), "{file}");
    }

    let worker = one_live_worker(home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    assert_eq!(unpacked(&home).unwrap(), directories);
    if cfg!(target_os = "linux") {
        home.command(directory.join("kits/brig-worker/bin/brig-worker"))
            .env(
                "BRIG_COORDINATOR_URL",
                format!("http://127.0.0.1:{}", worker.port),
            )
            .env("BRIG_WORKER_TOKEN", worker.token)
            .arg("hello")
            .assert()
            .code(0)
            .stdout_eq(str![[r#"
accepted
Worker: brig-1
Repository: brig

"#]]);
    }
}
