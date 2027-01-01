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
        &["alert"],
        &["alert", "test", "--json"],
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
        &["repo", "refresh-token"],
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
fn bad_usage_of_repo_edit_and_remove_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["repo", "edit", "brig"][..],
        &["repo", "edit", "--no-kits"],
        &["repo", "edit", "brig", "--name", "site"],
        &["repo", "edit", "brig", "--kit", "a", "--no-kits"],
        &["repo", "edit", "brig", "--setup", "a", "--no-setup"],
        &["repo", "remove"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}

#[test]
fn bad_usage_of_task_edit_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["task", "edit"][..],
        &["task", "edit", "1"],
        &["task", "edit", "--title", "Look"],
        &["task", "edit", "1", "--project", "web"],
        &["task", "edit", "1", "--kind", "report"],
        &["task", "edit", "1", "--ticket", "ENG-1", "--no-ticket"],
        &["task", "edit", "1", "--part-of", "--no-part-of"],
        &["task", "edit", "1", "--repo", "brig", "--no-repo"],
        &["task", "edit", "1", "--min-risk", "low", "--no-min-risk"],
        &[
            "task",
            "edit",
            "1",
            "--description",
            "Why?",
            "--no-description",
        ],
        &["task", "edit", "1", "--description", "--part-of"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}

#[test]
fn bad_usage_of_follow_up_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["follow-up"][..],
        &["follow-up", "done"],
        &["follow-up", "undo", "one"],
        &["follow-up", "show", "1"],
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
        &["worker", "add", "--repo"],
        &["worker", "adopt", "ada"],
        &["worker", "recreate"],
        &["worker", "recreate", "ada", "--kit", "one"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}

#[test]
fn bad_usage_of_watched_path_exits_2() {
    let home = new_home().unwrap();
    for arguments in [
        &["watched-path"][..],
        &["watched-path", "add", "brig", "docs/**"],
        &["watched-path", "add", "brig", "--label", "Rules"],
        &["watched-path", "remove", "brig"],
        &["watched-path", "off", "brig"],
        &["watched-path", "on", "Procfile"],
        &["watched-path", "list"],
        &["watched-path", "edit", "brig", "docs/**"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
}

#[test]
fn a_verdict_is_sent_back_or_rejected_by_id_and_no_command_approves_one() {
    let home = new_home().unwrap();
    for arguments in [
        &["task", "reject"][..],
        &["task", "send-back"],
        &["task", "approve", "1"],
        &["approve", "1"],
    ] {
        home.brig(arguments).assert().code(2).stdout_eq("");
    }
    let help = home.brig(["task", "--help"]).assert().code(0);
    let help = String::from_utf8(help.get_output().stdout.clone()).unwrap();
    assert!(help.contains("send-back") && help.contains("reject"));
    assert!(!help.to_ascii_lowercase().contains("approve"));
}
