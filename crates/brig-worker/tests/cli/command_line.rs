use snapbox::str;

use crate::{brig_worker, new_home};

const URL: &str = "http://127.0.0.1:1";

#[test]
fn bad_usage_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &[][..],
        &["goodbye"],
        &["hello", "ada"],
        &["hello", "--json"],
        &["attach", "--task", "1", "--label", "plan"],
        &["attach", "--task", "1", "--label", "feedback", "Cargo.toml"],
        &["attach", "--label", "plan", "Cargo.toml"],
        &["plan", "--task", "1"],
        &["plan", "--task", "1", "--plan", "1", "nowhere.toml"],
        &["declare", "--task", "1", "--change", "api"],
        &["declare", "--task", "1", "--interface"],
        &["declare", "--change", "api", "--interface"],
        &[
            "declare", "--task", "1", "--change", "api", "--risk", "none",
        ],
        &["report", "--report", "1"],
        &["stuck", "--task", "1"],
        &["stuck", "--reason", "Why?"],
        &["resume"],
        &["wait"],
        &["wait", "--task", "1", "--hold", "0"],
        &["wait", "--task", "1", "--hold", "541"],
    ] {
        brig_worker(&home, URL, "token")
            .args(arguments)
            .assert()
            .code(2)
            .stdout_eq("");
    }
}

#[test]
fn an_address_and_a_token_are_needed() {
    let home = new_home().unwrap();
    for name in ["BRIG_COORDINATOR_URL", "BRIG_WORKER_TOKEN"] {
        let message = format!("error: {name} is not set\n");
        let unset = brig_worker(&home, URL, "token").env_remove(name);
        let empty = brig_worker(&home, URL, "token").env(name, "");
        for command in [unset, empty] {
            command
                .arg("hello")
                .assert()
                .code(2)
                .stdout_eq("")
                .stderr_eq(&message);
        }
    }
}

#[test]
fn an_address_that_is_not_plain_http_is_bad_usage() {
    let home = new_home().unwrap();
    for url in ["127.0.0.1:1", "https://127.0.0.1:1", "http://", "a b"] {
        brig_worker(&home, url, "token")
            .arg("hello")
            .assert()
            .code(2)
            .stdout_eq("")
            .stderr_eq(str![[r#"
error: BRIG_COORDINATOR_URL is not an address such as http://host.docker.internal:24800

"#]]);
    }
}

#[test]
fn a_token_that_cannot_be_sent_is_not_shown() {
    let home = new_home().unwrap();
    brig_worker(&home, URL, "line\nbreak")
        .arg("hello")
        .assert()
        .code(2)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: BRIG_WORKER_TOKEN is not a token

"#]]);
}
