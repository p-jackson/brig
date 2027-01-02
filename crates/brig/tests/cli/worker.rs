use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::io::{self, Read};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use brig_coordinator::{Clock, with_coordinator};
use brig_testkit::{
    Answer, BrigHome, Call, LiveWorker, SbxStandIn, fixture_checkout, git,
    live_workers_with_no_repository, one_live_worker, one_pending_worker, worker_holding_a_task,
};
use serde_json::{Value, json};
use snapbox::cmd::{Command, OutputAssert};
use snapbox::str;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};
use tokio::runtime::Runtime;

use crate::{built_program, new_home};

pub const VERSION: &str = "sbx version v0.57.0 9d19048e5ee8 (build 49778848696.1)\n";
pub const STOCK_SETTINGS: &str = r#"{
  "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "sbx-claude-hook" }] }] },
  "permissions": { "defaultMode": "bypassPermissions" }
}"#;
const FILES_OF_THE_KIT: [&str; 12] = [
    "brig-worker.yaml",
    "brig-worker.dockerfile",
    "bin/brig-worker",
    "skills/brig-work/SKILL.md",
    "skills/brig-work/open.md",
    "skills/brig-work/pull-request.md",
    "skills/brig-work/report.md",
    "skills/brig-work/sensitive-areas.md",
    "skills/brig-work/ticket.md",
    "skills/brig-work/update.md",
    "skills/brig-work/verdict.md",
    "skills/brig-review-interface/SKILL.md",
];
const STEPS: [&[&str]; 9] = [
    &["ls", "--quiet"],
    &["create", "claude", "--name", "brig-research-1"],
    &["policy", "allow", "network"],
    &[
        "exec",
        "brig-research-1",
        "git",
        "config",
        "--global",
        "user.name",
    ],
    &[
        "exec",
        "brig-research-1",
        "git",
        "config",
        "--global",
        "user.email",
    ],
    &["exec", "brig-research-1", "cat"],
    &["exec", "--interactive", "brig-research-1", "sh"],
    &["exec", "brig-research-1", "brig-worker", "hello"],
    &["exec", "brig-research-1", "sh"],
];

pub fn saying(stdout: &str) -> Answer {
    Answer {
        stdout: stdout.into(),
        ..Answer::default()
    }
}

pub fn failing(stderr: &str) -> Answer {
    Answer {
        stderr: stderr.into(),
        status: 1,
        ..Answer::default()
    }
}

pub fn built_home() -> Result<BrigHome> {
    let home = BrigHome::new(built_program())?;
    fs::write(
        home.path().join(".gitconfig"),
        "[user]\n\tname = Ada Lovelace\n\temail = ada@example.org\n",
    )?;
    Ok(home)
}

pub fn worker_add(home: &BrigHome, stand_in: &SbxStandIn, more: &[&str]) -> Command {
    home.brig(["worker", "add"])
        .args(more)
        .envs(stand_in.environment())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("XDG_CONFIG_HOME", home.path())
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("SSH_AUTH_SOCK", "/agent")
}

fn expect_steps(stand_in: &SbxStandIn, steps: &[&[&str]]) -> Result<()> {
    stand_in.expect(["version"], &saying(VERSION))?;
    for step in steps {
        let answer = if step.contains(&"cat") {
            saying(STOCK_SETTINGS)
        } else {
            Answer::default()
        };
        stand_in.expect(*step, &answer)?;
    }
    Ok(())
}

pub fn is(call: &Call, command: &str) -> bool {
    call.arguments.first().is_some_and(|first| first == command)
}

const CLIENT_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

#[derive(Clone, Copy)]
enum Fate {
    Answered,
    AnswerLost,
    Lost,
}

fn relay_calls(home: &BrigHome, fates: &'static [Fate]) -> Result<()> {
    let socket = home.paths().socket();
    let behind = socket.with_extension("behind");
    fs::rename(&socket, &behind)?;
    let listener = UnixListener::bind(&socket)?;
    thread::spawn(move || {
        for (call, brig) in listener.incoming().enumerate() {
            let fate = fates.get(call).copied().unwrap_or(Fate::Answered);
            relay(&brig?, &behind, fate)?;
        }
        io::Result::Ok(())
    });
    Ok(())
}

fn relay(mut brig: &UnixStream, behind: &Path, fate: Fate) -> io::Result<()> {
    if matches!(fate, Fate::Lost) {
        brig.read_exact(&mut [0; CLIENT_PREFACE.len()])?;
        read_until_headers(brig)?;
        return brig.shutdown(Shutdown::Both);
    }
    let coordinator = UnixStream::connect(behind)?;
    let (mut requests, mut onward) = (brig.try_clone()?, coordinator.try_clone()?);
    thread::spawn(move || {
        let _ = io::copy(&mut requests, &mut onward);
        let _ = onward.shutdown(Shutdown::Write);
    });
    if matches!(fate, Fate::AnswerLost) {
        read_until_headers(&coordinator)?;
    } else {
        let _ = io::copy(&mut &coordinator, &mut brig);
    }
    let _ = brig.shutdown(Shutdown::Both);
    let _ = coordinator.shutdown(Shutdown::Both);
    Ok(())
}

fn read_until_headers(mut stream: &UnixStream) -> io::Result<()> {
    const HEADERS: u8 = 1;
    loop {
        let mut frame = [0; 9];
        stream.read_exact(&mut frame)?;
        let [high, middle, low, kind, ..] = frame;
        let length = u32::from_be_bytes([0, high, middle, low]);
        io::copy(&mut stream.take(length.into()), &mut io::sink())?;
        if kind == HEADERS {
            return Ok(());
        }
    }
}

pub fn words(call: &Call) -> Vec<String> {
    let words = call.arguments.iter();
    words.map(|word| word.to_string_lossy().into()).collect()
}

fn created(calls: &[Call]) -> Result<&Call> {
    calls
        .iter()
        .find(|call| is(call, "create"))
        .context("no Sandbox was created")
}

pub fn port_and_token(calls: &[Call]) -> Result<(u16, String)> {
    let create = created(calls)?;
    let port = words(create)
        .iter()
        .find_map(|word| word.strip_prefix("BRIG_COORDINATOR_URL=http://host.docker.internal:"))
        .context("the Sandbox was not given an address")?
        .parse()?;
    let token = create
        .environment
        .get(OsStr::new("BRIG_WORKER_TOKEN"))
        .context("the Sandbox was not given a token")?;
    Ok((port, token.to_string_lossy().into()))
}

fn kit(calls: &[Call]) -> Result<String> {
    words(created(calls)?)
        .into_iter()
        .find(|word| word.ends_with("/kits/brig-worker"))
        .context("the Sandbox was not given the brig-worker kit")
}

pub fn assert_history(home: &BrigHome, changes: &str) {
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq(changes);
}

fn assert_only_create_is_given_the_token(calls: &[Call], token: &str) {
    for call in calls {
        let name = OsStr::new("SSH_AUTH_SOCK");
        assert!(!call.environment.contains_key(name));
        assert!(!words(call).iter().any(|word| word.contains(token)));
        let name = OsStr::new("BRIG_WORKER_TOKEN");
        let has_token = call.environment.contains_key(name);
        assert_eq!(has_token, is(call, "create"));
    }
}

#[test]
fn a_brig_with_no_brig_worker_in_it_refuses_and_touches_nothing() {
    let home = new_home().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    worker_add(&home, &stand_in, &[])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: this brig carries no brig-worker to put in a Sandbox: build one that does with `cargo xtask build`

"#]]);
    assert!(stand_in.calls().unwrap().is_empty());
    assert_history(&home, "");
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn it_makes_a_worker_with_these_calls_to_sbx() {
    let home = built_home().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let one = &home.path().join("one");
    fs::create_dir(one).unwrap();
    worker_add(&home, &stand_in, &["--kit", "./one", "--kit", "org/two:1"])
        .current_dir(home.path())
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Made the Worker research-1 in the Sandbox brig-research-1
Next: brig worker open research-1

"#]])
        .stderr_eq("");

    let calls = stand_in.calls().unwrap();
    let (port, token) = port_and_token(&calls).unwrap();
    assert_eq!(token.len(), 64);
    assert_only_create_is_given_the_token(&calls, &token);

    let made: Vec<_> = calls.iter().map(words).collect();
    let kit = &kit(&calls).unwrap();
    assert!(kit.starts_with(home.paths().data_directory().to_str().unwrap()));
    for file in FILES_OF_THE_KIT {
        assert!(Path::new(kit).join(file).is_file(), "{file}");
    }
    let url = format!("BRIG_COORDINATOR_URL=http://host.docker.internal:{port}");
    let rule = format!("localhost:{port}");
    let settings = "/home/agent/.claude/settings.json";
    let sandbox = "brig-research-1";
    let expected: [&[&str]; 10] = [
        &["version"],
        &["ls", "--quiet"],
        &[
            "create",
            "claude",
            "--name",
            sandbox,
            "--skills",
            "off",
            "--kit",
            kit,
            "--kit",
            one.to_str().unwrap(),
            "--kit",
            "org/two:1",
            "--env",
            &url,
            "--env",
            "BRIG_WORKER_TOKEN",
        ],
        &["policy", "allow", "network", "--sandbox", sandbox, &rule],
        &[
            "exec",
            sandbox,
            "git",
            "config",
            "--global",
            "user.name",
            "Ada Lovelace",
        ],
        &[
            "exec",
            sandbox,
            "git",
            "config",
            "--global",
            "user.email",
            "ada@example.org",
        ],
        &["exec", sandbox, "cat", settings],
        &[
            "exec",
            "--interactive",
            sandbox,
            "sh",
            "-c",
            r#"umask 077 && cat > "$1.brig" && mv "$1.brig" "$1""#,
            "sh",
            settings,
        ],
        &["exec", sandbox, "brig-worker", "hello"],
        &[
            "exec",
            sandbox,
            "sh",
            "-c",
            r#"[ -z "${SSH_AUTH_SOCK-}" ] && [ ! -S /tmp/sbx-ssh-agent/agent.sock ]"#,
        ],
    ];
    assert_eq!(made, expected);
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn it_adds_to_the_sandboxs_claude_settings_and_takes_only_the_attribution_of_the_operators() {
    let home = built_home().unwrap();
    let claude = home.path().join(".claude");
    fs::create_dir(&claude).unwrap();
    let own_settings = json!({ "attribution": { "commit": "", "pr": "" }, "model": "opus" });
    fs::write(claude.join("settings.json"), own_settings.to_string()).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    worker_add(&home, &stand_in, &[]).assert().code(0);
    let calls = stand_in.calls().unwrap();
    let (port, token) = port_and_token(&calls).unwrap();
    let written: Value = serde_json::from_slice(&calls[7].input).unwrap();
    let stock: Value = serde_json::from_str(STOCK_SETTINGS).unwrap();
    let check_in = json!([{
        "hooks": [{ "type": "command", "command": "brig-worker check-in", "timeout": 5 }]
    }]);
    assert_eq!(
        written,
        json!({
            "attribution": { "commit": "", "pr": "" },
            "autoMemoryEnabled": false,
            "env": {
                "CLAUDE_CODE_ENABLE_TELEMETRY": "1",
                "OTEL_LOGS_EXPORTER": "otlp",
                "OTEL_EXPORTER_OTLP_PROTOCOL": "grpc",
                "OTEL_EXPORTER_OTLP_ENDPOINT": format!("http://host.docker.internal:{port}"),
                "OTEL_EXPORTER_OTLP_HEADERS": format!("authorization=Bearer {token}"),
            },
            "hooks": {
                "Stop": stock["hooks"]["Stop"],
                "PostToolUse": check_in,
                "PostToolUseFailure": check_in,
            },
            "permissions": stock["permissions"],
        })
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn the_worker_is_live_and_its_brig_worker_is_answered() {
    let home = built_home().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    worker_add(&home, &stand_in, &[]).assert().code(0);
    let calls = stand_in.calls().unwrap();
    let (port, token) = port_and_token(&calls).unwrap();
    let kit = kit(&calls).unwrap();
    assert_history(
        &home,
        "[..]  socket  registered Worker research-1\n[..]  socket  confirmed Worker research-1\n",
    );
    if cfg!(target_os = "linux") {
        home.command(Path::new(&kit).join("bin/brig-worker"))
            .env("BRIG_COORDINATOR_URL", format!("http://127.0.0.1:{port}"))
            .env("BRIG_WORKER_TOKEN", token)
            .arg("hello")
            .assert()
            .code(0)
            .stdout_eq("accepted\nWorker: research-1\nRepository: none\n");
    }
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_step_that_fails_is_named_and_leaves_nothing_behind() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let reached = "the self-check failed: the Sandbox cannot reach the Coordinator as this Worker";
    let agent = "the self-check failed: there may be an SSH agent in the Sandbox";
    for (step, named) in [
        (1, "creating the Sandbox failed"),
        (2, "adding the network rule failed"),
        (3, "setting up git in the Sandbox failed"),
        (4, "setting up git in the Sandbox failed"),
        (5, "writing the Sandbox's Claude settings failed"),
        (6, "writing the Sandbox's Claude settings failed"),
        (7, reached),
        (8, agent),
    ] {
        let stand_in = SbxStandIn::new().unwrap();
        expect_steps(&stand_in, &STEPS[..step]).unwrap();
        stand_in.expect(STEPS[step], &failing("no luck\n")).unwrap();
        if step == 1 {
            let its_own = Answer {
                variable_of_create: "BRIG_WORKER_TOKEN".into(),
                ..Answer::default()
            };
            stand_in
                .expect(["ls"], &saying("brig-research-1\n"))
                .unwrap();
            stand_in
                .expect(["exec", "brig-research-1", "printenv"], &its_own)
                .unwrap();
        }
        stand_in
            .expect(["ls"], &saying("another\nbrig-research-1\n"))
            .unwrap();
        stand_in
            .expect(["rm", "--force", "brig-research-1"], &Answer::default())
            .unwrap();
        let command = STEPS[step][0];
        let ended = format!("`sbx {command}` ended with exit status: 1");
        let stderr = if command == "create" {
            format!("no luck\nerror: could not make the Worker research-1: {named}: {ended}\n")
        } else {
            format!("error: could not make the Worker research-1: {named}: {ended}: no luck\n")
        };
        worker_add(&home, &stand_in, &[])
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(stderr);

        let calls = stand_in.calls().unwrap();
        assert!(is(calls.last().unwrap(), "rm"), "{named}");
        let (port, _) = port_and_token(&calls).unwrap();
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "{named}");
    }
    let pair =
        "[..]  socket  registered Worker research-1\n[..]  socket  removed Worker research-1\n";
    assert_history(&home, &pair.repeat(8));
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_sandbox_that_was_there_before_is_left_alone() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["version"], &saying(VERSION)).unwrap();
    stand_in.expect(["ls"], &saying("brig-ada\n")).unwrap();
    worker_add(&home, &stand_in, &["--name", "ada"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not make the Worker ada: creating the Sandbox failed: there is already one named brig-ada, which is left as it is: remove it, or give the Worker another name with `--name`

"#]]);
    assert_eq!(stand_in.calls().unwrap().len(), 2);
    assert_history(
        &home,
        "[..]  socket  registered Worker ada\n[..]  socket  removed Worker ada\n",
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_sandbox_that_took_the_name_in_between_is_left_alone() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for answer in [saying("another\n"), failing("it does not run")] {
        let stand_in = SbxStandIn::new().unwrap();
        expect_steps(&stand_in, &STEPS[..1]).unwrap();
        let taken = failing("the name is taken\n");
        stand_in.expect(["create"], &taken).unwrap();
        stand_in
            .expect(["ls"], &saying("brig-research-1\n"))
            .unwrap();
        let printenv = ["exec", "brig-research-1", "printenv", "BRIG_WORKER_TOKEN"];
        stand_in.expect(printenv, &answer).unwrap();
        worker_add(&home, &stand_in, &[])
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(str![[r#"
the name is taken
warning: there is a Sandbox brig-research-1 that may not be this Worker's, and it is left as it is: if nothing needs it, remove it with `sbx rm --force brig-research-1`
error: could not make the Worker research-1: creating the Sandbox failed: `sbx create` ended with exit status: 1

"#]]);
        assert_eq!(stand_in.calls().unwrap().len(), 5);
    }
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_confirmation_whose_answer_is_lost_is_asked_for_again() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    relay_calls(&home, &[Fate::Answered, Fate::AnswerLost]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    worker_add(&home, &stand_in, &[])
        .assert()
        .code(0)
        .stderr_eq("");
    assert_history(
        &home,
        "[..]  socket  registered Worker research-1\n[..]  socket  confirmed Worker research-1\n",
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_worker_whose_confirmation_is_never_answered_is_removed_with_its_sandbox() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let fates = &[Fate::Answered, Fate::AnswerLost, Fate::AnswerLost];
    relay_calls(&home, fates).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    stand_in
        .expect(["ls"], &saying("brig-research-1\n"))
        .unwrap();
    stand_in
        .expect(["rm", "--force", "brig-research-1"], &Answer::default())
        .unwrap();
    worker_add(&home, &stand_in, &[]).assert().code(3).stderr_eq(
        "error: could not make the Worker research-1: confirming the Worker failed: could not reach the Coordinator: [..]\n",
    );
    assert!(is(stand_in.calls().unwrap().last().unwrap(), "rm"));
    assert_history(
        &home,
        "[..]  socket  registered Worker research-1\n[..]  socket  confirmed Worker research-1\n[..]  socket  removed Worker research-1\n",
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn the_sandbox_of_a_worker_that_may_be_live_is_kept() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let fates = &[
        Fate::Answered,
        Fate::AnswerLost,
        Fate::AnswerLost,
        Fate::Lost,
    ];
    relay_calls(&home, fates).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    worker_add(&home, &stand_in, &[])
        .assert()
        .code(3)
        .stdout_eq("")
        .stderr_eq(str![[r#"
warning: the Worker research-1 may still be registered, because it could not be removed: could not reach the Coordinator
warning: the Sandbox brig-research-1 is left as it is, because the Worker may be live
error: could not make the Worker research-1: confirming the Worker failed: could not reach the Coordinator: [..]

"#]]);
    assert_eq!(stand_in.calls().unwrap().len(), 10);
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_worker_that_was_never_confirmed_is_removed_with_its_sandbox() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    relay_calls(&home, &[Fate::Answered, Fate::Lost, Fate::Lost]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS).unwrap();
    stand_in
        .expect(["ls"], &saying("brig-research-1\n"))
        .unwrap();
    stand_in
        .expect(["rm", "--force", "brig-research-1"], &Answer::default())
        .unwrap();
    worker_add(&home, &stand_in, &[]).assert().code(3).stderr_eq(
        "error: could not make the Worker research-1: confirming the Worker failed: could not reach the Coordinator: [..]\n",
    );
    assert!(is(stand_in.calls().unwrap().last().unwrap(), "rm"));
    assert_history(
        &home,
        "[..]  socket  registered Worker research-1\n[..]  socket  removed Worker research-1\n",
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_sandbox_that_cannot_be_removed_is_named() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_steps(&stand_in, &STEPS[..2]).unwrap();
    stand_in.expect(["policy"], &failing("no luck")).unwrap();
    stand_in
        .expect(["ls"], &saying("brig-research-1\n"))
        .unwrap();
    stand_in.expect(["rm"], &failing("in use")).unwrap();
    worker_add(&home, &stand_in, &[])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
warning: could not remove the Sandbox brig-research-1: remove it with `sbx rm --force brig-research-1`: `sbx rm` ended with exit status: 1: in use
error: could not make the Worker research-1: adding the network rule failed: `sbx policy` ended with exit status: 1: no luck

"#]]);
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn another_version_of_sbx_is_a_warning() {
    let home = built_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (answer, found) in [
        ("sbx version v0.58.1 abc\n", "v0.58.1"),
        ("sbx\n", "of a version that `sbx version` does not say"),
    ] {
        let stand_in = SbxStandIn::new().unwrap();
        stand_in.expect(["version"], &saying(answer)).unwrap();
        stand_in.expect(["ls"], &saying("brig-ada\n")).unwrap();
        let stderr = format!(
            "warning: the installed sbx is {found}, and Brig was tested against v0.57.0\n[..]\n"
        );
        worker_add(&home, &stand_in, &["--name", "ada"])
            .assert()
            .code(1)
            .stderr_eq(stderr);
    }
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn what_the_host_cannot_give_is_found_before_a_worker_is_registered() {
    let home = built_home().unwrap();
    let refused = |code: i32, stderr: &str| {
        let stand_in = SbxStandIn::new().unwrap();
        stand_in.expect(["version"], &saying(VERSION)).unwrap();
        worker_add(&home, &stand_in, &[])
            .assert()
            .code(code)
            .stdout_eq("")
            .stderr_eq(stderr);
        assert_eq!(stand_in.calls().unwrap().len(), 1);
    };
    refused(
        3,
        "error: the Coordinator is not running: start it with `brig coordinator run`\n",
    );
    let _coordinator = home.start_coordinator().unwrap();
    fs::create_dir(home.path().join(".claude")).unwrap();
    fs::write(home.path().join(".claude/settings.json"), "{").unwrap();
    refused(
        1,
        "error: could not read [HOME]/.claude/settings.json: [..]\n",
    );
    fs::write(home.path().join(".gitconfig"), "[user]\n\tname = Ada\n").unwrap();
    refused(
        1,
        "error: git has no `user.email` to give the Worker: set it with `git config --global user.email <value>`\n",
    );
    assert_history(&home, "");
}

pub fn worker(home: &BrigHome, stand_in: &SbxStandIn, arguments: &[&str]) -> OutputAssert {
    home.brig(["worker"])
        .args(arguments)
        .envs(stand_in.environment())
        .env("GIT_DIR", "/nowhere")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("XDG_CONFIG_HOME", home.path())
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("TZ", "UTC")
        .assert()
}

fn expect_removal(stand_in: &SbxStandIn, sandbox: &str) -> Result<()> {
    stand_in.expect(["ls", "--quiet"], &saying(&format!("{sandbox}\n")))?;
    stand_in.expect(["rm", "--force", sandbox], &Answer::default())
}

fn forget_the_kits(home: &BrigHome) -> Result<()> {
    let options =
        SqliteConnectOptions::new().filename(home.paths().data_directory().join("brig.db"));
    Runtime::new()?.block_on(async {
        let mut connection = options.connect().await?;
        sqlx::query("UPDATE workers SET kits = NULL")
            .execute(&mut connection)
            .await?;
        Ok(connection.close().await?)
    })
}

pub fn home_with_a_held_task() -> Result<(BrigHome, LiveWorker)> {
    with_a_held_task(new_home()?)
}

fn with_a_held_task(home: BrigHome) -> Result<(BrigHome, LiveWorker)> {
    let held = Runtime::new()?.block_on(with_coordinator(
        home.paths(),
        Clock::system(),
        async |coordinator| worker_holding_a_task(coordinator).await,
    ))??;
    Ok((home, held))
}

#[test]
fn no_workers_are_listed_without_asking_sbx() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    worker(&home, &stand_in, &["list"])
        .code(0)
        .stdout_eq("")
        .stderr_eq("");
    worker(&home, &stand_in, &["list", "--json"])
        .code(0)
        .stdout_eq("{\n  \"workers\": []\n}\n");
    assert!(stand_in.calls().unwrap().is_empty());
}

#[test]
fn workers_are_listed_with_what_they_hold_and_the_state_of_their_sandboxes() {
    let (home, ada) = home_with_a_held_task().unwrap();
    let grace = one_pending_worker(home.paths(), "grace").unwrap();
    let _taken = TcpListener::bind(("127.0.0.1", ada.port)).unwrap();
    let _coordinator = home.start_coordinator_with_set_clock().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let listing = r#"[{ "name": "brig-ada", "status": "running" }]"#;
    for _ in 0..2 {
        stand_in.expect(["ls", "--json"], &saying(listing)).unwrap();
    }
    worker(&home, &stand_in, &["list"])
        .code(0)
        .stdout_eq(format!(
            "\
ada
  Standing: port {} taken
  Repository: none
  Task: 1
  Last check-in: [..]
  Listening: no
  Pane: not known yet
  Sandbox: brig-ada, running
  brig-worker: [VERSION]
  Kit hash: {hash}
grace
  Standing: unfinished
  Repository: none
  Task: none
  Last check-in: never
  Listening: no
  Pane: not known yet
  Sandbox: brig-grace, missing
  brig-worker: [VERSION]
  Kit hash: {hash}
",
            ada.port,
            hash = "0".repeat(64),
        ))
        .stderr_eq("");
    let output = worker(&home, &stand_in, &["list", "--json"]).code(0);
    let mut listed: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    let last_check_in = listed["workers"][0]["last_check_in_at_ms"].take();
    assert!(last_check_in.is_i64());
    let expected = json!({ "workers": [
        {
            "name": "ada",
            "standing": "port_taken",
            "port": ada.port,
            "task_id": 1,
            "is_silent": false,
            "last_check_in_at_ms": null,
            "is_listening": false,
            "pane": "not_known_yet",
            "sandbox": { "name": "brig-ada", "state": "running" },
            "brig_worker_version": "0.1.0",
            "kit_hash": "0".repeat(64),
        },
        {
            "name": "grace",
            "standing": "pending",
            "port": grace.port,
            "is_silent": false,
            "is_listening": false,
            "pane": "not_known_yet",
            "sandbox": { "name": "brig-grace", "state": "missing" },
            "brig_worker_version": "0.1.0",
            "kit_hash": "0".repeat(64),
        },
    ]});
    assert_eq!(listed, expected);
}

#[test]
fn a_silent_worker_and_an_idle_one_are_told_apart() {
    let (home, _) = home_with_a_held_task().unwrap();
    live_workers_with_no_repository(home.paths(), &["grace"]).unwrap();
    let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
    coordinator.pass(Duration::from_secs(3_600)).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &saying("[]")).unwrap();
    let output = worker(&home, &stand_in, &["list"]).code(0);
    let listed = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
    let (ada, grace) = listed.split_once("grace\n").unwrap();
    assert!(ada.contains("\n  Task: 1, silent\n"), "{listed}");
    assert!(!ada.contains("Idle for"), "{listed}");
    assert!(grace.contains("  Task: none\n  Idle for: "), "{listed}");
}

#[test]
fn workers_are_listed_also_when_sbx_does_not_answer() {
    let home = new_home().unwrap();
    live_workers_with_no_repository(home.paths(), &["ada"]).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (answer, why) in [
        (failing("no daemon"), "`sbx ls` ended with [..]: no daemon"),
        (
            saying("SANDBOX"),
            "could not understand what `sbx ls --json` printed: [..]",
        ),
    ] {
        let stand_in = SbxStandIn::new().unwrap();
        stand_in.expect(["ls"], &answer).unwrap();
        let output = worker(&home, &stand_in, &["list"])
            .code(0)
            .stderr_eq(format!(
                "warning: could not ask sbx about the Sandboxes: {why}\n"
            ));
        let listed = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
        assert!(listed.contains("  Standing: live\n"), "{listed}");
        assert!(
            listed.contains("  Sandbox: brig-ada, unknown\n"),
            "{listed}"
        );
    }
}

#[test]
fn a_worker_that_holds_a_task_is_removed_only_by_force() {
    let (home, ada) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    worker(&home, &stand_in, &["remove", "ada"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: the Worker `ada` holds Task 1, and work in its clone that is not pushed is lost with it: `--force` removes it all the same

"#]]);
    assert!(stand_in.calls().unwrap().is_empty());
    TcpStream::connect(("127.0.0.1", ada.port)).unwrap();

    expect_removal(&stand_in, "brig-ada").unwrap();
    worker(&home, &stand_in, &["remove", "ada", "--force"])
        .code(0)
        .stdout_eq("Removed the Worker ada\n")
        .stderr_eq("");
    assert_eq!(stand_in.calls().unwrap().len(), 2);
    assert!(TcpStream::connect(("127.0.0.1", ada.port)).is_err());
    home.brig(["task", "history", "1"]).assert().stdout_eq(
        "[..]  socket  added Task 1 [..]\n[..]  socket  removed Worker ada, which held Task 1\n",
    );
}

#[test]
fn a_worker_that_cannot_be_made_again_is_not_removed() {
    let (home, ada) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    for (name, stderr) in [
        (
            "ada",
            "error: this brig carries no brig-worker to put in a Sandbox: [..]\n",
        ),
        ("grace", "error: there is no Worker named `grace`\n"),
    ] {
        worker(&home, &stand_in, &["recreate", name, "--force"])
            .code(1)
            .stdout_eq("")
            .stderr_eq(stderr);
    }
    assert!(stand_in.calls().unwrap().is_empty());
    TcpStream::connect(("127.0.0.1", ada.port)).unwrap();
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_worker_that_holds_a_task_is_recreated_only_by_force() {
    let (home, ada) = with_a_held_task(built_home().unwrap()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["version"], &saying(VERSION)).unwrap();
    worker(&home, &stand_in, &["recreate", "ada"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: the Worker `ada` holds Task 1, and work in its clone that is not pushed is lost with it: `--force` removes it all the same

"#]]);
    assert_eq!(stand_in.calls().unwrap().len(), 1);
    TcpStream::connect(("127.0.0.1", ada.port)).unwrap();

    expect_removal(&stand_in, "brig-ada").unwrap();
    let steps = STEPS.map(|step| step.iter().map(|word| word.replace("research-1", "ada")));
    let steps = steps.map(Iterator::collect::<Vec<_>>);
    stand_in.expect(["version"], &saying(VERSION)).unwrap();
    for step in &steps {
        let is_read = step.iter().any(|word| word == "cat");
        let answer = if is_read { STOCK_SETTINGS } else { "" };
        stand_in.expect(step, &saying(answer)).unwrap();
    }
    worker(&home, &stand_in, &["recreate", "ada", "--force"])
        .code(0)
        .stdout_eq(str![[r#"
Made the Worker ada in the Sandbox brig-ada
Next: brig worker open ada

"#]])
        .stderr_eq("");
    let calls = stand_in.calls().unwrap();
    let (port, token) = port_and_token(&calls).unwrap();
    assert_ne!(port, ada.port);
    assert!(TcpStream::connect(("127.0.0.1", ada.port)).is_err());
    if cfg!(target_os = "linux") {
        let program = Path::new(&kit(&calls).unwrap()).join("bin/brig-worker");
        for (token, code, answer) in [
            (ada.token, 1, "refused: identity: [..]\n"),
            (token, 0, "accepted\nWorker: ada\nRepository: none\n"),
        ] {
            home.command(&program)
                .env("BRIG_COORDINATOR_URL", format!("http://127.0.0.1:{port}"))
                .env("BRIG_WORKER_TOKEN", token)
                .arg("hello")
                .assert()
                .code(code)
                .stdout_eq(answer);
        }
    }
    home.brig(["task", "history", "1"]).assert().stdout_eq(
        "[..]  socket  added Task 1 [..]\n[..]  socket  removed Worker ada, which held Task 1\n",
    );
}

#[test]
#[ignore = "needs `cargo xtask build`"]
fn a_worker_whose_kits_were_never_kept_is_recreated_with_a_warning() {
    let home = built_home().unwrap();
    live_workers_with_no_repository(home.paths(), &["ada"]).unwrap();
    forget_the_kits(&home).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["version"], &saying(VERSION)).unwrap();
    stand_in.expect(["ls"], &saying("brig-ada\n")).unwrap();
    stand_in.expect(["rm"], &failing("in use")).unwrap();
    worker(&home, &stand_in, &["recreate", "ada"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
warning: the Worker ada is from before Brig kept the kits given to `brig worker add`, so it is made again without any: if it had some, run `brig worker remove ada` and then `brig worker add --name ada` with a `--kit` for each
warning: could not remove the Sandbox brig-ada: [..]
error: the Worker ada is removed, but not all [..]

"#]]);
}

#[test]
fn an_unfinished_worker_is_removed_also_when_it_has_no_sandbox() {
    let home = new_home().unwrap();
    one_pending_worker(home.paths(), "ada").unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &saying("another\n")).unwrap();
    worker(&home, &stand_in, &["remove", "ada"])
        .code(0)
        .stdout_eq("Removed the Worker ada\n")
        .stderr_eq("");
    worker(&home, &stand_in, &["remove", "ada"])
        .code(1)
        .stderr_eq("error: the Coordinator refused: there is no Worker named `ada`\n");
    assert_eq!(stand_in.calls().unwrap().len(), 1);
}

#[test]
fn the_refs_sbx_left_for_a_worker_go_and_no_others() {
    let home = new_home().unwrap();
    one_live_worker(home.paths()).unwrap();
    let checkout = home.path().join("checkouts/brig");
    let kept = [
        "refs/heads/main",
        "refs/sandboxes/brig-brig-10/main",
        "refs/sandboxes/brig-brig/main",
    ];
    let left = [
        "refs/sandboxes/brig-brig-1/main",
        "refs/sandboxes/brig-brig-1/ada/two",
    ];
    for name in kept.iter().chain(&left) {
        git(&checkout, ["update-ref", name, "HEAD"]).unwrap();
    }
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in, "brig-brig-1").unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(0)
        .stdout_eq("Removed the Worker brig-1\n")
        .stderr_eq("");
    for name in kept {
        git(&checkout, ["show-ref", "--verify", "--quiet", name]).unwrap();
    }
    for name in left {
        assert!(git(&checkout, ["show-ref", "--verify", "--quiet", name]).is_err());
    }
}

#[test]
fn a_hook_neither_runs_nor_keeps_the_refs_sbx_left() {
    let home = new_home().unwrap();
    one_live_worker(home.paths()).unwrap();
    let checkout = home.path().join("checkouts/brig");
    let left = "refs/sandboxes/brig-brig-1/main";
    git(&checkout, ["update-ref", left, "HEAD"]).unwrap();
    let ran = home.path().join("ran");
    let fails = format!("touch '{}'; exit 1", ran.display());
    let hook = checkout.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, format!("#!/bin/sh\n{fails}\n")).unwrap();
    fs::set_permissions(&hook, Permissions::from_mode(0o755)).unwrap();
    git(&checkout, ["config", "hook.one.command", &fails]).unwrap();
    let event = ["config", "hook.one.event", "reference-transaction"];
    git(&checkout, event).unwrap();
    let file = checkout.join(".git/config");
    let settings = fs::read_to_string(&file).unwrap();
    let too_many = "[hook \"long\"]\n\tjobs = 1\n".repeat(80_000);
    fs::write(&file, settings.clone() + &too_many).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in, "brig-brig-1").unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
warning: could not delete the refs under refs/sandboxes/brig-brig-1/ in [HOME]/checkouts/brig: could not list the hooks to switch off: it printed too much
error: the Worker brig-1 is removed, but not all that it left behind is: run `brig worker remove brig-1` again to finish, which frees its name

"#]]);
    fs::write(&file, settings).unwrap();
    stand_in.expect(["ls"], &saying("[]")).unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(0)
        .stdout_eq("Removed the Worker brig-1\n")
        .stderr_eq("");
    assert!(git(&checkout, ["show-ref", "--verify", "--quiet", left]).is_err());
    assert!(!ran.exists());
}

#[test]
fn a_removal_that_was_cut_short_is_finished_by_running_it_again() {
    let home = new_home().unwrap();
    one_live_worker(home.paths()).unwrap();
    let checkout = home.path().join("checkouts/brig");
    let left = "refs/sandboxes/brig-brig-1/main";
    git(&checkout, ["update-ref", left, "HEAD"]).unwrap();
    let hidden = checkout.join("not-git");
    fs::rename(checkout.join(".git"), &hidden).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &saying("brig-brig-1\n")).unwrap();
    stand_in.expect(["rm"], &failing("in use")).unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
warning: could not remove the Sandbox brig-brig-1: remove it with `sbx rm --force brig-brig-1`: `sbx rm` ended with exit status: 1: in use
warning: could not delete the refs under refs/sandboxes/brig-brig-1/ in [HOME]/checkouts/brig: [..]
error: the Worker brig-1 is removed, but not all that it left behind is: run `brig worker remove brig-1` again to finish, which frees its name

"#]]);
    stand_in.expect(["ls"], &saying("[]")).unwrap();
    let output = worker(&home, &stand_in, &["list"]).code(0);
    let listed = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
    assert!(
        listed.starts_with("brig-1\n  Standing: being removed\n"),
        "{listed}"
    );
    let remove_repository = || home.brig(["repo", "remove", "brig"]).assert();
    remove_repository().code(1).stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` is still used by Worker brig-1

"#]]);

    fs::rename(&hidden, checkout.join(".git")).unwrap();
    expect_removal(&stand_in, "brig-brig-1").unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(0)
        .stdout_eq("Removed the Worker brig-1\n")
        .stderr_eq("");
    assert!(git(&checkout, ["show-ref", "--verify", "--quiet", left]).is_err());
    worker(&home, &stand_in, &["list"]).code(0).stdout_eq("");
    remove_repository().code(0).stdout_eq("").stderr_eq("");
}

#[test]
fn a_worker_is_cleaned_up_in_the_checkout_it_was_made_from() {
    let home = new_home().unwrap();
    one_live_worker(home.paths()).unwrap();
    let checkout = home.path().join("checkouts/brig");
    let left = "refs/sandboxes/brig-brig-1/main";
    git(&checkout, ["update-ref", left, "HEAD"]).unwrap();
    let moved = home.path().join("moved");
    fixture_checkout(&moved, "https://github.com/p-jackson/brig.git").unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["repo", "edit", "brig", "--path"])
        .arg(&moved)
        .assert()
        .code(0);
    let stand_in = SbxStandIn::new().unwrap();
    expect_removal(&stand_in, "brig-brig-1").unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(0)
        .stderr_eq("");
    assert!(git(&checkout, ["show-ref", "--verify", "--quiet", left]).is_err());
}

#[test]
fn a_checkout_that_is_gone_holds_no_refs() {
    let home = new_home().unwrap();
    one_live_worker(home.paths()).unwrap();
    fs::remove_dir_all(home.path().join("checkouts")).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &saying("")).unwrap();
    worker(&home, &stand_in, &["remove", "brig-1"])
        .code(0)
        .stdout_eq("Removed the Worker brig-1\n")
        .stderr_eq("");
}
