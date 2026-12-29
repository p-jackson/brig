use std::fs;

use anyhow::Result;
use brig_testkit::BrigHome;
use snapbox::str;

use crate::new_home;

fn status(home: &BrigHome, arguments: &[&str]) -> Result<String> {
    let assert = home.brig(["status"]).args(arguments).assert().code(3);
    Ok(String::from_utf8(assert.get_output().stdout.clone())?)
}

fn assert_lead_skills(home: &BrigHome, words: &str, json: &str) -> Result<()> {
    let text = status(home, &[])?;
    let line = format!("\nLead's skills: {words}\n");
    assert!(text.ends_with(&line), "{text}");
    let text = status(home, &["--json"])?;
    let field = format!("\"lead_skills\": \"{json}\"");
    assert!(text.contains(&field), "{text}");
    Ok(())
}

#[test]
fn install_writes_both_skills_over_what_is_there() {
    let home = new_home().unwrap();
    let skills = home.path().join(".claude/skills");
    let another = skills.join("another/SKILL.md");
    for skill in ["another", "brig"] {
        fs::create_dir_all(skills.join(skill)).unwrap();
        fs::write(skills.join(skill).join("SKILL.md"), "the Operator's own").unwrap();
    }
    home.brig(["skill", "install"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Wrote [HOME]/.claude/skills/brig/SKILL.md
Wrote [HOME]/.claude/skills/brig-plan/SKILL.md

"#]])
        .stderr_eq("");
    for skill in ["brig", "brig-plan"] {
        let text = fs::read_to_string(skills.join(skill).join("SKILL.md")).unwrap();
        assert!(text.starts_with(&format!("---\nname: {skill}\n")), "{text}");
    }
    assert_eq!(fs::read_to_string(another).unwrap(), "the Operator's own");
}

#[test]
fn status_says_whether_the_installed_skills_are_the_ones_in_the_program() {
    let home = new_home().unwrap();
    let not_installed = "not installed: run `brig skill install`";
    let different =
        "different from the ones in this brig: run `brig skill install` to replace them";
    assert_lead_skills(&home, not_installed, "not_installed").unwrap();

    home.brig(["skill", "install"]).assert().code(0);
    assert_lead_skills(&home, "the ones in this brig", "current").unwrap();

    let skill = home.path().join(".claude/skills/brig-plan/SKILL.md");
    fs::write(&skill, "an older version").unwrap();
    assert_lead_skills(&home, different, "different").unwrap();
    fs::remove_file(&skill).unwrap();
    assert_lead_skills(&home, different, "different").unwrap();
}

#[test]
fn a_directory_that_cannot_be_written_is_named() {
    let home = new_home().unwrap();
    fs::write(home.path().join(".claude"), "a file").unwrap();
    home.brig(["skill", "install"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not write [HOME]/.claude/skills/brig/SKILL.md: [..]

"#]]);
}
