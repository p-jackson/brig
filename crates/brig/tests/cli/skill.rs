use std::collections::BTreeSet;
use std::fs;
use std::time::Duration;

use anyhow::{Context, Result};
use brig_testkit::{BrigHome, build_scenario};
use serde_json::Value;
use snapbox::str;

use crate::needs_you::read;
use crate::new_home;
use crate::status::{WithTrouble, serve};

const SKILL: &str = include_str!("../../skills/brig/SKILL.md");
const VALUES: [&str; 16] = [
    "blocked",
    "boundary",
    "brig",
    "different",
    "failed",
    "looping",
    "no_pane",
    "not_installed",
    "off",
    "pending",
    "port_taken",
    "ready",
    "verdict",
    "waiting-for-review",
    "worker",
    "text",
];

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

fn add_names_of_fields(value: &Value, names: &mut BTreeSet<String>) {
    match value {
        Value::Array(values) => {
            for value in values {
                add_names_of_fields(value, names);
            }
        }
        Value::Object(fields) => {
            for (name, value) in fields {
                names.insert(name.clone());
                add_names_of_fields(value, names);
            }
        }
        _ => {}
    }
}

fn fields_of(home: &BrigHome, commands: &[&[&str]]) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for command in commands {
        let output = read(home, &[command, &["--json"][..]].concat())?;
        add_names_of_fields(&output, &mut names);
    }
    Ok(names)
}

fn fields_named_in(text: &str) -> BTreeSet<String> {
    let spans = text.split('`').skip(1).step_by(2);
    let is_a_word = |span: &&str| {
        let mut letters = span.chars();
        !span.is_empty()
            && letters.all(|letter| letter.is_ascii_lowercase() || "_-".contains(letter))
    };
    let named = spans
        .filter(is_a_word)
        .filter(|span| !VALUES.contains(span));
    named.map(Into::into).collect()
}

fn part<'a>(from: &str, to: &str, text: &'a str) -> Result<&'a str> {
    let (_, rest) = text.split_once(from).context("the part has no start")?;
    let (part, _) = rest.split_once(to).context("the part has no end")?;
    Ok(part)
}

#[test]
fn every_field_the_skill_names_is_in_the_json_it_names_it_for() {
    let home = new_home().unwrap();
    build_scenario("refusals", home.paths()).unwrap();
    let mut others = {
        let _coordinator = home.start_coordinator().unwrap();
        fields_of(&home, &[&["refusal", "list"]]).unwrap()
    };
    let home = new_home().unwrap();
    build_scenario("in-progress", home.paths()).unwrap();
    let file = home.paths().config_file();
    let config = fs::read_to_string(file).unwrap();
    let kept = config.lines().filter(|line| !line.starts_with("alert_"));
    let kept: Vec<_> = kept.collect();
    let config = kept.join("\n");
    fs::write(file, format!("{config}\nalert_command = [\"false\"]\n")).unwrap();
    let mut of_status = {
        let _coordinator = home.start_coordinator().unwrap();
        home.brig(["alert", "test"]).assert().code(1);
        fields_of(&home, &[&["status"]]).unwrap()
    };
    let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
    coordinator.pass(Duration::from_mins(16)).unwrap();
    of_status.extend(fields_of(&home, &[&["status"]]).unwrap());
    let broken = new_home().unwrap();
    let _serving = serve(&broken, WithTrouble { is_read: false }).unwrap();
    let status = broken.brig(["status", "--json"]).assert().code(1);
    let status = serde_json::from_slice(&status.get_output().stdout).unwrap();
    add_names_of_fields(&status, &mut of_status);
    let commands: [&[&str]; 3] = [
        &["task", "list"],
        &["worker", "list"],
        &["task", "show", "6"],
    ];
    others.extend(fields_of(&home, &commands).unwrap());

    let of_step = |from, to| fields_named_in(part(from, to, SKILL).unwrap());
    let named = of_step("\n1. Run `brig status --json`", "\n3. ");
    assert!(named.contains("needs_you") && named.contains("lead_skills"));
    assert!(named.is_subset(&of_status), "{named:?} {of_status:?}");
    let named = of_step("\n3. These are not there", "\n## Commands");
    assert!(named.contains("cancelled_dependencies") && named.contains("is_listening"));
    assert!(named.is_subset(&others), "{named:?} {others:?}");
}
