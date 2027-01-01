use std::fs;
use std::process::Command;
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use anyhow::Result;
use brig_testkit::{BrigHome, Signal};
use snapbox::str;

use crate::new_home;

fn with_command(command: &str) -> Result<BrigHome> {
    let home = new_home()?;
    let config = format!("board_port = \"os\"\nalert_command = {command}\n");
    fs::write(home.paths().config_file(), config)?;
    Ok(home)
}

#[test]
fn a_sample_is_sent_and_the_status_says_that_the_command_worked() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["alert", "test"])
        .assert()
        .code(0)
        .stdout_eq("sent: the Alert command worked\n")
        .stderr_eq("");
    let sent = home.sent_alerts().unwrap();
    assert_eq!(
        sent,
        [["Brig: sample Alert", "This is how an Alert reaches you"]]
    );
    home.brig(["status"]).assert().code(0).stdout_eq(str![[r#"
...
Alerts: the command worked when it last ran
...
"#]]);
}

#[test]
fn a_command_that_is_missing_or_fails_is_named() {
    for (command, why) in [
        (
            "[\"/nowhere/notify\", \"{title}\"]",
            "could not start `/nowhere/notify`: No such file or directory (os error 2)",
        ),
        ("[\"false\"]", "`false` failed with exit status: 1"),
    ] {
        let home = with_command(command).unwrap();
        let _coordinator = home.start_coordinator().unwrap();
        home.brig(["alert", "test"])
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!(
                "error: the Coordinator refused: {why}: `alert_command` in the configuration \
                 file is what sends an Alert\n"
            ));
        let output = home.brig(["status"]).assert().code(0);
        let status = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
        let expected = format!("\nAlerts: the command failed when it last ran: {why}\n");
        assert!(status.contains(&expected), "{status}");
        let output = home.brig(["status", "--json"]).assert().code(0);
        let status = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
        assert!(status.contains("\"alert_command\": \"failed\""), "{status}");
        assert!(
            status.contains(&format!("\"alert_failure\": \"{why}\"")),
            "{status}"
        );
    }
}

#[test]
fn a_test_while_alerts_are_off_says_so() {
    let home = with_command("[]").unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["alert", "test"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: Alerts are off: `alert_command` in the configuration file is empty

"#]]);
    home.brig(["status"]).assert().code(0).stdout_eq(str![[r#"
...
Alerts: off: `alert_command` in the configuration file is empty
...
"#]]);
}

#[test]
fn a_command_that_hangs_does_not_keep_the_coordinator_from_stopping() {
    let home = with_command("[\"sh\", \"-c\", \"echo $$ > \\\"$0\\\"; exec sleep 600\", \"FILE\"]")
        .unwrap();
    let file = home.path().join("up");
    let config = fs::read_to_string(home.paths().config_file()).unwrap();
    let config = config.replace("FILE", file.to_str().unwrap());
    fs::write(home.paths().config_file(), config).unwrap();
    let coordinator = home.start_coordinator().unwrap();
    scope(|scope| {
        let testing = scope.spawn(|| home.brig(["alert", "test"]).assert().code(3));
        let hanging = loop {
            assert!(!testing.is_finished());
            let written = fs::read_to_string(&file).unwrap_or_default();
            if let Some(hanging) = written.strip_suffix('\n') {
                break hanging.to_owned();
            }
            sleep(Duration::from_millis(5));
        };
        let asked = Instant::now();
        let output = coordinator.stop(Signal::TERM).unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(asked.elapsed() < Duration::from_secs(9));
        let log = String::from_utf8(output.stderr).unwrap();
        assert!(
            log.contains("stopped before the Alert command ended"),
            "{log}"
        );
        let is_there = || {
            let asked = Command::new("kill").args(["-0", &hanging]).output();
            asked.unwrap().status.success()
        };
        while is_there() {
            assert!(asked.elapsed() < Duration::from_secs(15));
            sleep(Duration::from_millis(5));
        }
    });
}

#[test]
fn a_coordinator_of_a_test_that_would_reach_this_desktop_is_not_started() {
    let home = new_home().unwrap();
    fs::write(home.paths().config_file(), "board_port = \"os\"\n").unwrap();
    let refused = [
        home.start_coordinator().err(),
        home.start_coordinator_with_set_clock().err(),
    ];
    for refused in refused {
        let refused = refused.unwrap().to_string();
        assert!(refused.contains("would raise notifications"), "{refused}");
    }
    assert!(!home.paths().data_directory().exists());
}
