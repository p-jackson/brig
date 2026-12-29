use snapbox::str;

use crate::new_home;

#[test]
fn version_shows_the_version_and_the_commit() {
    let home = new_home().unwrap();
    home.brig(["--version"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
brig [VERSION] ([COMMIT])

"#]])
        .stderr_eq("");
}

#[test]
fn bad_usage_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &[][..],
        &["stats"],
        &["coordinator"],
        &["coordinator", "stop"],
        &["status", "--yaml"],
        &["coordinator", "run", "--json"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}
