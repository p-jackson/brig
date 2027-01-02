use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use brig_testkit::{SkillsOf, Written, files_under, here_documents, with_numbers_for_placeholders};
use clap::{Command, CommandFactory};

use crate::Cli;
use crate::batch;
use crate::skill::LEAD_SKILLS;

const SKILLS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/skills");
const THE_LEADS: SkillsOf = SkillsOf {
    program: "brig",
    command: Cli::command,
    other_programs: &[],
    slash_commands: &[],
};
const TIERS: [&str; 3] = ["Freely", "Only on the Operator's word", "Never"];
const ADDS_A_BATCH: &str = "brig task add --file -";

fn without_the_front_matter(skill: &str) -> Result<&str> {
    let front_matter = skill.strip_prefix("---\n").context("it has none")?;
    let (_, text) = front_matter
        .split_once("\n---\n")
        .context("it has no end")?;
    Ok(text)
}

fn tiers(reference: &str) -> Result<BTreeMap<String, Vec<&'static str>>> {
    let mut tiers = BTreeMap::<_, Vec<_>>::new();
    let mut tier = None;
    for line in reference.lines() {
        if let Some(heading) = line.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            tier = TIERS.into_iter().find(|tier| *tier == heading);
        } else if let Some(tier) = tier
            && line.starts_with('|')
        {
            for words in THE_LEADS.commands(line)? {
                let command = command_of(&words);
                let gives_json = tier == TIERS[0] && takes_json(&command);
                ensure!(
                    !gives_json || words.iter().any(|word| word == "--json"),
                    "{command} is shown without `--json`"
                );
                tiers.entry(command).or_default().push(tier);
            }
        }
    }
    Ok(tiers)
}

fn command_of(words: &[String]) -> String {
    let mut command = &Cli::command();
    let mut name = Vec::new();
    for word in words {
        let Some(found) = command.find_subcommand(word) else {
            break;
        };
        name.push(word.as_str());
        command = found;
    }
    name.join(" ")
}

fn takes_json(name: &str) -> bool {
    let program = Cli::command();
    let command = name.split(' ').try_fold(&program, Command::find_subcommand);
    let mut arguments = command.unwrap().get_arguments();
    arguments.any(|argument| argument.get_long() == Some("json"))
}

fn add_names_under(command: &Command, name: &str, names: &mut Vec<String>) {
    if !command.is_subcommand_required_set() {
        names.push(name.into());
    }
    for below in command.get_subcommands() {
        let name = format!("{name} {}", below.get_name());
        add_names_under(below, name.trim_start(), names);
    }
}

fn names_of_commands(program: &Command) -> Vec<String> {
    let mut names = Vec::new();
    add_names_under(program, "", &mut names);
    names.sort();
    names
}

fn assert_each_has_one_tier(program: &Command, reference: &str) {
    let tiers = tiers(reference).unwrap();
    let names: Vec<_> = tiers.keys().cloned().collect();
    assert_eq!(names, names_of_commands(program));
    for (name, tiers) in tiers {
        assert_eq!(tiers.len(), 1, "{name}: {tiers:?}");
    }
}

fn the_reference() -> &'static str {
    let [(_, reference), _] = LEAD_SKILLS;
    without_the_front_matter(reference).unwrap()
}

#[test]
fn every_command_and_flag_the_skills_name_is_one_this_program_takes() {
    for (path, skill) in LEAD_SKILLS {
        let text = without_the_front_matter(skill).unwrap();
        let commands = THE_LEADS.commands(text);
        let commands = commands.unwrap_or_else(|why| panic!("{path}: {why}"));
        assert!(!commands.is_empty(), "{path}");
    }
}

#[test]
fn every_command_of_this_program_is_in_the_reference_in_one_tier() {
    assert_each_has_one_tier(&Cli::command(), the_reference());
}

#[test]
#[should_panic(expected = "assertion `left == right` failed")]
fn a_new_command_without_a_tier_is_found_out() {
    let new = Cli::command().mut_subcommand("task", |task| task.subcommand(Command::new("pause")));
    assert_each_has_one_tier(&new, the_reference());
}

#[test]
#[should_panic(expected = "project add: [\"Only on the Operator's word\", \"Never\"]")]
fn a_command_in_two_tiers_is_found_out() {
    let again = "### Never\n\n| `brig project add <name>` | |";
    let twice = format!("{}\n{again}\n", the_reference());
    assert_each_has_one_tier(&Cli::command(), &twice);
}

#[test]
fn a_read_without_json_is_found_out() {
    assert!(tiers("### Freely\n\n| `brig task list` | |").is_err());
    assert!(tiers("### Freely\n\n| `brig repo check <name>` | |").is_ok());
}

#[test]
fn a_command_or_a_flag_that_this_program_does_not_take_is_found_out() {
    for markdown in [
        "`brig task approve <task>`",
        "`brig task list --jsn`",
        "`brig task list --json`, also with `--stage ready`",
        "`brig task list --json`, also with `--state open`",
        "| `brig task list` | |\n| `--all` | |",
        "Add `--json`.",
        "Run brig status.",
        "```\nbrig status\nherdr pane list\n```",
    ] {
        assert!(THE_LEADS.commands(markdown).is_err(), "{markdown}");
    }
    for markdown in [
        "`brig task list --json`, also with `--state ready` or `--all`",
        "See `~/.local/share/brig/` and brig-plan, or the `brig` skill.",
    ] {
        assert!(THE_LEADS.commands(markdown).is_ok(), "{markdown}");
    }
}

#[test]
fn the_batch_the_skill_shows_is_read_and_keeps_to_one_line_for_each_word() {
    let mut batches = Vec::new();
    for (_, skill) in LEAD_SKILLS {
        for code in Written::in_markdown(skill).unwrap().fenced {
            if code.starts_with(ADDS_A_BATCH) {
                assert!(code.starts_with("brig task add --file - <<'END'\n"));
                batches.extend(here_documents(&code).unwrap());
            }
        }
    }
    let [batch] = batches.as_slice() else {
        panic!("the skills show {} batches", batches.len());
    };
    let batch = with_numbers_for_placeholders(batch);
    let tasks = batch::parse(batch.as_bytes(), "the skill".into()).unwrap();
    assert!(tasks.iter().any(|task| !task.depends_on_keys.is_empty()));
    assert!(tasks.iter().any(|task| !task.depends_on.is_empty()));
    for line in batch.lines() {
        let is_a_word = line.split_once(" = ").is_some_and(|(word, value)| {
            word.chars()
                .all(|each| each.is_ascii_lowercase() || each == '_')
                && !value.starts_with("\"\"\"")
                && !value.contains('\'')
        });
        assert!(line.is_empty() || line == "[[task]]" || is_a_word, "{line}");
    }
}

#[test]
fn every_file_of_the_skills_is_installed() {
    let directory = Path::new(SKILLS);
    let found = files_under(directory).unwrap();
    let mut installed = LEAD_SKILLS.map(|(path, _)| directory.join(path));
    installed.sort();
    assert_eq!(found, installed);
    for (path, text) in LEAD_SKILLS {
        assert_eq!(fs::read_to_string(directory.join(path)).unwrap(), text);
    }
}
