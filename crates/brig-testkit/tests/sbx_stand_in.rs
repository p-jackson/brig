use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::{env, thread};

use brig_testkit::{
    Answer, SANDBOX_UPLOAD, SbxStandIn, add_remote_of_sandbox, commit, fixture_checkout,
};

fn command(program: &str, stand_in: &SbxStandIn) -> Command {
    let mut command = Command::new(program);
    command.envs(stand_in.environment());
    command
}

fn printing(stdout: &str) -> Answer {
    Answer {
        stdout: stdout.into(),
        ..Answer::default()
    }
}

#[test]
fn answers_with_the_scripted_output_and_status() {
    let stand_in = SbxStandIn::new().unwrap();
    let answer = Answer {
        stdout: b"out\n\xff".to_vec(),
        stderr: b"err\n".to_vec(),
        status: 7,
        ..Answer::default()
    };
    stand_in.expect(["ls", "--json"], &answer).unwrap();

    let output = command("sbx", &stand_in)
        .args(["ls", "--json"])
        .output()
        .unwrap();

    assert_eq!(output.stdout, answer.stdout);
    assert_eq!(output.stderr, answer.stderr);
    assert_eq!(output.status.code(), Some(7));
}

#[test]
fn records_the_arguments_of_every_call_in_order() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["stop"], &Answer::default()).unwrap();
    stand_in.expect(["exec"], &Answer::default()).unwrap();
    let not_utf8 = OsString::from_vec(vec![b'a', 0xff]);

    command("sbx", &stand_in)
        .args(["exec", "", "two words\nand a line"])
        .arg(&not_utf8)
        .output()
        .unwrap();
    command("sbx", &stand_in).arg("stop").output().unwrap();

    let calls = stand_in.calls().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0].arguments,
        [
            OsStr::new("exec"),
            OsStr::new(""),
            OsStr::new("two words\nand a line"),
            &not_utf8
        ]
    );
    assert_eq!(calls[1].arguments, ["stop"]);
    assert!(calls.iter().all(|call| call.expected));
}

#[test]
fn records_the_environment_a_program_between_gave_it() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["create"], &Answer::default()).unwrap();

    let status = command("sh", &stand_in)
        .args(["-c", "TOKEN=a=b env -u SSH_AUTH_SOCK sbx create -e TOKEN"])
        .env("SSH_AUTH_SOCK", "/agent")
        .env("KEPT", "")
        .status()
        .unwrap();

    assert!(status.success());
    let calls = stand_in.calls().unwrap();
    let environment = &calls[0].environment;
    assert_eq!(calls[0].arguments, ["create", "-e", "TOKEN"]);
    assert_eq!(environment[OsStr::new("TOKEN")], "a=b");
    assert_eq!(environment[OsStr::new("KEPT")], "");
    assert!(!environment.contains_key(OsStr::new("SSH_AUTH_SOCK")));
}

#[test]
fn answers_with_a_variable_the_sandbox_was_created_with() {
    let stand_in = SbxStandIn::new().unwrap();
    let answer = Answer {
        variable_of_create: "TOKEN".into(),
        ..Answer::default()
    };
    stand_in.expect(["create"], &Answer::default()).unwrap();
    stand_in.expect(["exec"], &answer).unwrap();
    let mut create = command("sbx", &stand_in);
    create.arg("create").env("TOKEN", "c0ffee");
    assert!(create.status().unwrap().success());
    let mut exec = command("sbx", &stand_in);
    let said = exec.args(["exec", "w1", "printenv", "TOKEN"]).output();
    assert_eq!(said.unwrap().stdout, b"c0ffee\n");
}

#[test]
fn records_the_input_of_a_command_that_passes_it_on() {
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..3 {
        stand_in.expect(["exec"], &Answer::default()).unwrap();
    }
    for arguments in [
        &["exec", "-i", "w1", "cat"][..],
        &["exec", "--interactive", "w1", "cat"],
        &["exec", "w1", "grep", "-i", "a"],
    ] {
        let mut child = command("sbx", &stand_in)
            .args(arguments)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(b"in\n\xff");
        assert!(child.wait().unwrap().success());
    }
    let inputs: Vec<_> = stand_in.calls().unwrap();
    let inputs: Vec<_> = inputs.iter().map(|call| &call.input[..]).collect();
    assert_eq!(inputs, [&b"in\n\xff"[..], b"in\n\xff", b""]);
}

#[test]
fn gives_each_answer_once_to_the_first_call_it_fits() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &printing("first")).unwrap();
    stand_in.expect(["ls"], &printing("second")).unwrap();
    stand_in
        .expect(["stop", "w1"], &printing("stopped"))
        .unwrap();

    let ask = |arguments: &[&str]| {
        command("sbx", &stand_in)
            .args(arguments)
            .output()
            .unwrap()
            .stdout
    };

    assert_eq!(ask(&["stop", "w1"]), b"stopped");
    assert_eq!(ask(&["ls"]), b"first");
    assert_eq!(ask(&["ls", "--json"]), b"second");
}

#[test]
fn calls_made_at_the_same_time_are_each_recorded_and_answered() {
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..16 {
        stand_in.expect(["ls"], &Answer::default()).unwrap();
    }

    let children: Vec<_> = (0..16)
        .map(|_| command("sbx", &stand_in).arg("ls").spawn().unwrap())
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }

    assert_eq!(stand_in.calls().unwrap().len(), 16);
}

#[test]
fn a_call_that_lasts_ends_when_it_is_let_go_or_the_stand_in_is_gone() {
    let answer = Answer {
        lasts_until_let_go: true,
        status: 1,
        ..printing("banner")
    };
    let start = |stand_in: &SbxStandIn| {
        stand_in.expect(["run"], &answer).unwrap();
        let mut child = command("sbx", stand_in)
            .arg("run")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut banner = [0; 6];
        let mut stdout = child.stdout.take().unwrap();
        stdout.read_exact(&mut banner).unwrap();
        assert_eq!(child.try_wait().unwrap(), None);
        child
    };
    let stand_in = SbxStandIn::new().unwrap();
    let mut let_go = start(&stand_in);
    stand_in.let_go().unwrap();
    assert_eq!(let_go.wait().unwrap().code(), Some(1));

    let stand_in = SbxStandIn::new().unwrap();
    let mut left = start(&stand_in);
    drop(stand_in);
    assert_eq!(left.wait().unwrap().code(), Some(1));
}

#[test]
fn a_call_can_last_until_a_certain_one_is_made_after_it() {
    let stand_in = SbxStandIn::new().unwrap();
    let session = Answer {
        lasts_until_call: vec!["stop".into(), "w1".into()],
        ..printing("banner")
    };
    stand_in.expect(["run"], &session).unwrap();
    for _ in 0..3 {
        stand_in.expect(["stop"], &Answer::default()).unwrap();
    }
    let stop = |name| {
        let stopped = command("sbx", &stand_in).args(["stop", name]).status();
        assert!(stopped.unwrap().success());
    };
    stop("w1");
    let mut child = command("sbx", &stand_in)
        .arg("run")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut banner = [0; 6];
    let mut stdout = child.stdout.take().unwrap();
    stdout.read_exact(&mut banner).unwrap();
    stop("w2");
    assert_eq!(child.try_wait().unwrap(), None);
    stop("w1");
    assert!(child.wait().unwrap().success());
}

#[test]
fn an_unexpected_call_fails_the_test_and_is_named() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["rm", "w1"], &Answer::default()).unwrap();

    let output = command("sbx", &stand_in)
        .args(["rm", "w2"])
        .output()
        .unwrap();

    let message = r#"unexpected call: sbx "rm" "w2""#;
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        format!("{message}\n")
    );
    assert!(!stand_in.calls().unwrap()[0].expected);
    let failure = thread::spawn(move || drop(stand_in)).join().unwrap_err();
    assert_eq!(failure.downcast_ref::<String>().unwrap(), message);
}

#[test]
fn herdr_is_stood_in_for_too_and_its_calls_begin_with_its_name() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in
        .expect(["herdr", "pane"], &printing("named"))
        .unwrap();
    let herdr = |word| command("herdr", &stand_in).arg(word).output().unwrap();
    assert_eq!(herdr("pane").stdout, b"named");
    let unexpected = herdr("agent");
    assert!(!unexpected.status.success());
    assert_eq!(unexpected.stderr, b"unexpected call: herdr \"agent\"\n");
    let calls = stand_in.calls().unwrap();
    assert_eq!(calls[0].arguments, ["herdr", "pane"]);
    let failure = thread::spawn(move || drop(stand_in)).join().unwrap_err();
    let message = failure.downcast_ref::<String>().unwrap();
    assert_eq!(message, "unexpected call: herdr \"agent\"");
}

#[test]
fn a_call_with_a_cleared_environment_is_still_recorded() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &Answer::default()).unwrap();
    stand_in.expect(["stop"], &Answer::default()).unwrap();

    let status = command("sh", &stand_in)
        .args([
            "-c",
            r#"env -i PATH="$PATH" sbx ls && env -i "$(command -v sbx)" stop"#,
        ])
        .status()
        .unwrap();

    assert!(status.success());
    let calls = stand_in.calls().unwrap();
    assert_eq!(calls[0].arguments, ["ls"]);
    assert_eq!(calls[1].arguments, ["stop"]);
    assert!(calls[1].environment.is_empty());
}

#[test]
fn the_most_specific_expectation_answers() {
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &printing("plain")).unwrap();
    stand_in
        .expect(["ls", "--json"], &printing("json"))
        .unwrap();

    let specific = command("sbx", &stand_in)
        .args(["ls", "--json"])
        .output()
        .unwrap();
    let general = command("sbx", &stand_in).arg("ls").output().unwrap();

    assert_eq!(specific.stdout, b"json");
    assert_eq!(general.stdout, b"plain");
}

#[test]
fn keeps_the_scripted_status_when_its_output_is_not_read() {
    let stand_in = SbxStandIn::new().unwrap();
    let answer = Answer {
        stdout: vec![b'x'; 1 << 20],
        stderr: b"err".to_vec(),
        status: 3,
        ..Answer::default()
    };
    stand_in.expect(["ls"], &answer).unwrap();

    let mut child = command("sbx", &stand_in)
        .arg("ls")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(3));
    assert_eq!(output.stderr, b"err");
}

#[test]
fn only_its_owner_can_read_what_it_records() {
    let stand_in = SbxStandIn::new().unwrap();
    let [(_, path)] = stand_in.environment();
    let bin = env::split_paths(path).next().unwrap();
    let root = bin.parent().map(Path::metadata).unwrap().unwrap();
    assert_eq!(root.permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_call_can_upload_a_fixture_clone_or_fail_or_hang() {
    let stand_in = SbxStandIn::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (checkout, clone) = (
        directory.path().join("checkout"),
        directory.path().join("clone"),
    );
    fixture_checkout(&checkout, "nowhere").unwrap();
    fixture_checkout(&clone, "nowhere").unwrap();
    add_remote_of_sandbox(&checkout, "brig-1").unwrap();
    let head = commit(&clone, &[("new.txt", "new\n")]).unwrap();
    let fetch = || {
        let mut git = command("git", &stand_in);
        git.current_dir(&checkout)
            .args(["fetch", "--quiet", "sandbox-brig-1", &head]);
        git
    };
    let has_it = || {
        let mut git = command("git", &stand_in);
        let asked = git.current_dir(&checkout).args(["cat-file", "-e", &head]);
        asked.stderr(Stdio::null()).status().unwrap().success()
    };

    let fails = Answer {
        stderr: b"the Sandbox is stopped\n".into(),
        status: 1,
        ..Answer::default()
    };
    stand_in.expect(SANDBOX_UPLOAD, &fails).unwrap();
    let failed = fetch().output().unwrap();
    assert_eq!(failed.status.code(), Some(128));
    assert!(String::from_utf8_lossy(&failed.stderr).contains("the Sandbox is stopped"));
    assert!(!has_it());

    let uploads = Answer {
        uploads_from: Some(clone),
        ..Answer::default()
    };
    stand_in.expect(SANDBOX_UPLOAD, &uploads).unwrap();
    assert!(fetch().status().unwrap().success());
    assert!(has_it());

    let hangs = Answer {
        lasts_until_let_go: true,
        ..uploads
    };
    stand_in.expect(SANDBOX_UPLOAD, &hangs).unwrap();
    let mut hanging = fetch().spawn().unwrap();
    while stand_in.calls().unwrap().len() < 3 {
        thread::yield_now();
    }
    assert_eq!(hanging.try_wait().unwrap(), None);
    stand_in.let_go().unwrap();
    assert!(hanging.wait().unwrap().success());
}
