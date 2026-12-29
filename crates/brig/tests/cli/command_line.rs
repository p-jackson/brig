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
        &["board", "--json"],
        &["board", "sign-in"],
        &["board", "sign-out", "now"],
        &["coordinator"],
        &["coordinator", "stop"],
        &["status", "--yaml"],
        &["coordinator", "run", "--json"],
        &["coordinator", "history", "--since", "yesterday"],
        &["coordinator", "history", "--since", "26-12-29"],
        &["coordinator", "history", "--since", "2026-1-2"],
        &["coordinator", "history", "--since", "+2026-12-29"],
        &["coordinator", "history", "--since", "2026- 12- 29"],
        &["coordinator", "history", "--since", "2026-02-30"],
        &["coordinator", "history", "--since", "2026-12-29T10:00"],
        &["project"],
        &["project", "add"],
        &["project", "rename", "web"],
        &["project", "remove", "web"],
        &["project", "archive", "web"],
        &["refusal"],
        &["refusal", "seen"],
        &["repo"],
        &["repo", "add"],
        &["repo", "add", "brig"],
        &["repo", "check"],
        &["repo", "edit", "brig"],
        &["repo", "remove", "brig"],
        &["skill"],
        &["skill", "remove"],
        &["task"],
        &["task", "add"],
        &["task", "add", "--project", "web", "--title", "Look"],
        &["task", "add", "--project", "web", "--kind", "report"],
        &["task", "add", "--kind", "report", "--title", "Look"],
        &[
            "task",
            "add",
            "--project",
            "web",
            "--kind",
            "essay",
            "--title",
            "Look",
        ],
        &[
            "task",
            "add",
            "--project",
            "web",
            "--kind",
            "report",
            "--title",
            "Look",
            "--description",
            "Why?",
            "--description-file",
            "why.md",
        ],
        &[
            "task",
            "add",
            "--project",
            "web",
            "--kind",
            "report",
            "--title",
            "Look",
            "--ticket",
            "ENG-1",
            "--description",
            "--part-of",
        ],
        &[
            "task",
            "add",
            "--project",
            "web",
            "--kind",
            "report",
            "--title",
            "Look",
            "--ticket",
            "ENG-1",
            "--description",
            "-h",
        ],
        &["task", "list", "--state", "Ready"],
        &["task", "show"],
        &["task", "show", "one"],
        &["task", "history"],
        &["task", "delete", "1"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}

#[test]
fn bad_usage_of_worker_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["worker"][..],
        &["worker", "add", "ada"],
        &["worker", "add", "--name"],
        &["worker", "add", "--repo", "web"],
        &["worker", "adopt", "ada"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}
