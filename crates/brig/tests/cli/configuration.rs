use std::fs;

use brig_testkit::BrigHome;
use snapbox::str;

use crate::new_home;

fn write_config(home: &BrigHome, text: &str) -> std::io::Result<()> {
    fs::write(home.paths().config_file(), text)
}

#[test]
fn an_unknown_key_refuses_the_start() {
    let home = new_home().unwrap();
    write_config(&home, "attachment_bytes = 65536\ncolour = \"red\"\n").unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: [HOME]/config.toml is not a valid configuration: TOML parse error at line 2, column 1
  |
2 | colour = "red"
  | ^^^^^^
unknown field `colour`, expected one of `attachment_bytes`, `attachments_per_claim`, `worker_calls_per_minute`, `usage_rows_per_hour`, `worker_ports`, `board_port`, `browser_command`, `alert_command`, `silent_after_minutes`, `fold_ended_after_days`, `linear_workspace`

"#]]);
    assert!(!home.paths().data_directory().exists());
}

#[test]
fn a_value_out_of_range_refuses_the_start() {
    let home = new_home().unwrap();
    write_config(&home, "attachment_bytes = 65535\n").unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: [HOME]/config.toml is not a valid configuration: TOML parse error at line 1, column 20
  |
1 | attachment_bytes = 65535
  |                    ^^^^^
65535 is not from 65536 to 3145728

"#]]);
}

#[test]
fn a_fold_of_no_days_refuses_the_start_and_names_the_key() {
    let home = new_home().unwrap();
    write_config(&home, "fold_ended_after_days = 0\n").unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: [HOME]/config.toml is not a valid configuration: TOML parse error at line 1, column 25
  |
1 | fold_ended_after_days = 0
  |                         ^
0 is not from 1 to 4294967295

"#]]);
}

#[test]
fn a_linear_workspace_that_is_an_address_refuses_the_start() {
    let home = new_home().unwrap();
    write_config(&home, "linear_workspace = \"linear.app/acme\"\n").unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: [HOME]/config.toml is not a valid configuration: TOML parse error at line 1, column 20
  |
1 | linear_workspace = "linear.app/acme"
  |                    ^^^^^^^^^^^^^^^^^
expected the <name> in linear.app/<name>/ and nothing around it: 1 to 100 letters, digits, `-` and `_`

"#]]);
}

#[test]
fn a_silence_shorter_than_ten_minutes_refuses_the_start_and_names_the_key() {
    let home = new_home().unwrap();
    write_config(&home, "silent_after_minutes = 9\n").unwrap();
    home.brig(["coordinator", "run"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: [HOME]/config.toml is not a valid configuration: TOML parse error at line 1, column 24
  |
1 | silent_after_minutes = 9
  |                        ^
9 is not from 10 to 4294967295

"#]]);
}

#[test]
fn the_settings_are_read_once_at_start() {
    let home = new_home().unwrap();
    write_config(
        &home,
        "worker_ports = \"os\"\nboard_port = \"os\"\nalert_command = []\n",
    )
    .unwrap();
    let coordinator = home.start_coordinator().unwrap();
    write_config(&home, "colour = \"red\"\n").unwrap();
    home.brig(["status"]).assert().code(0);
    let log = coordinator.log().unwrap();
    assert!(log.contains("worker_ports: OperatingSystem"), "{log}");
}

#[test]
fn without_brig_home_the_configuration_is_under_xdg_config_home() {
    let home = new_home().unwrap();
    let config_home = home.path().join("elsewhere");
    fs::create_dir_all(config_home.join("brig")).unwrap();
    fs::write(config_home.join("brig/config.toml"), "colour = 1\n").unwrap();
    home.brig(["coordinator", "run"])
        .env_remove("BRIG_HOME")
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", &config_home)
        .assert()
        .code(1)
        .stderr_eq(str![[r#"
error: [HOME]/elsewhere/brig/config.toml is not a valid configuration: [..]
...
"#]]);
}
