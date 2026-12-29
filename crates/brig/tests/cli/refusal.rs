use snapbox::str;

use crate::new_home;

#[test]
fn nothing_was_refused_at_first_and_a_refusal_of_the_host_side_is_not_listed() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["project", "add", "Web"]).assert().code(1);
    home.brig(["refusal", "list"])
        .assert()
        .code(0)
        .stdout_eq("")
        .stderr_eq("");
    home.brig(["refusal", "list", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "refusals": []
}

"#]])
        .stderr_eq("");
}
