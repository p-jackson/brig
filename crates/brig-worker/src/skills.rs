use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use brig_proto::worker::SensitiveArea;
use brig_testkit::{SkillsOf, Written, with_numbers_for_placeholders};
use clap::CommandFactory;
use serde::de::DeserializeOwned;

use crate::Cli;
use crate::changes::{Call, Plan, area_in_words, listed_area};
use crate::moves::SelfReview;
use crate::opened::Opened;
use crate::verdict::Verdict;

const SKILLS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../brig/kits/brig-worker/skills"
);
const THE_WORKERS: SkillsOf = SkillsOf {
    program: "brig-worker",
    command: Cli::command,
    other_programs: &["[", "curl", "echo", "gh", "git", "sleep"],
    slash_commands: &["/code-review", "/security-review", "/brig-review-interface"],
};
const ABOUT_THE_ACCOUNT: &str = "Use any skill or connector the work needs. Hand work in only \
    through `brig-worker`. Leave nothing on the account that outlasts the Session: no published \
    artifact or document, no cloud scheduled task.";

fn commands(markdown: &str) -> Result<Vec<Vec<String>>> {
    let found = THE_WORKERS.commands(markdown)?;
    let pairs = found.iter().flat_map(|words| words.windows(2));
    let mut areas = pairs
        .filter(|pair| pair[0] == "--area")
        .map(|pair| &pair[1]);
    if let Some(area) = areas.find(|area| listed_area(area).is_none()) {
        bail!("`{area}` is not a Sensitive Area");
    }
    Ok(found)
}

fn files_under(directory: &Path) -> Vec<PathBuf> {
    brig_testkit::files_under(directory).unwrap()
}

fn files(markdown: &str) -> Result<Vec<&'static str>> {
    let written = Written::in_markdown(markdown)?;
    let files = written.toml.iter().map(|file| {
        let file = with_numbers_for_placeholders(file);
        let kinds = [
            ("plan", is_file_of::<Plan>(&file)),
            ("judgement-call", is_file_of::<Call>(&file)),
            ("self-review", is_file_of::<SelfReview>(&file)),
            ("verdict", is_file_of::<Verdict>(&file)),
            ("opened", is_file_of::<Opened>(&file)),
        ];
        let kind = kinds.into_iter().find(|(_, is_one)| *is_one);
        let (kind, _) = kind.with_context(|| format!("no command takes this file:\n{file}"))?;
        match areas_in(&file).find(|area| listed_area(area).is_none()) {
            Some(area) => bail!("`{area}` is not a Sensitive Area"),
            None => Ok(kind),
        }
    });
    files.collect()
}

fn is_file_of<T: DeserializeOwned>(text: &str) -> bool {
    toml::from_str::<T>(text).is_ok()
}

fn areas_in(file: &str) -> impl Iterator<Item = String> {
    let file: toml::Table = toml::from_str(file).unwrap();
    let changes = file.get("change").and_then(toml::Value::as_array).cloned();
    let areas = changes.into_iter().flatten().filter_map(|change| {
        let areas = change.get("areas")?.as_array()?;
        Some(areas.clone())
    });
    areas
        .flatten()
        .filter_map(|area| area.as_str().map(Into::into))
}

#[test]
fn every_command_the_skills_name_is_one_this_program_takes() {
    let mut found = Vec::new();
    for path in files_under(Path::new(SKILLS)) {
        let text = fs::read_to_string(&path).unwrap();
        let commands = commands(&text).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        found.extend(commands);
    }
    for command in Cli::command().get_subcommands() {
        let name = command.get_name();
        let is_found = found.iter().any(|words| words[0] == name);
        let is_for_others = ["hello", "check-in"].contains(&name);
        assert_ne!(is_found, is_for_others, "{name}");
    }
}

#[test]
fn every_file_the_skills_show_is_one_this_program_reads() {
    let mut found = Vec::new();
    for path in files_under(Path::new(SKILLS)) {
        let text = fs::read_to_string(&path).unwrap();
        let files = files(&text).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        found.extend(files);
    }
    for needed in ["plan", "judgement-call", "self-review", "verdict", "opened"] {
        assert!(found.contains(&needed), "{needed}");
    }
}

#[test]
fn a_file_that_this_program_does_not_read_is_found_out() {
    for toml in [
        "kind = \"design\"\nchosen = \"a\"",
        "kind = \"design\"\nchosen = \"a\"\nrejected = \"b\"\nwhy = \"c\"",
        "[[change]]\nkey = \"api\"\nrisk = \"severe\"\ninterface = false",
        "[[change]]\nkey = \"api\"\nrisk = \"low\"\ninterface = false\nareas = [\"monny\"]",
        "[[review]]\nreviewer = \"code\"\nresult = \"fail\"\nattachment = 1",
        "recommendation = \"review\"\nreasons = 1\n[[change]]\nkey = \"api\"\nread = true",
    ] {
        assert!(files(&format!("```toml\n{toml}\n```")).is_err(), "{toml}");
    }
}

#[test]
fn the_skill_names_every_sensitive_area_in_the_order_of_the_list() {
    let text = fs::read_to_string(Path::new(SKILLS).join("brig-work/sensitive-areas.md")).unwrap();
    let named: Vec<_> = text
        .lines()
        .filter_map(|line| Some(line.split_once("** (`")?.1.split_once('`')?.0))
        .collect();
    let listed: Vec<_> = (1..)
        .map_while(|number| SensitiveArea::try_from(number).ok())
        .map(area_in_words)
        .collect();
    assert_eq!(named, listed);
}

#[test]
fn the_skill_names_the_three_causes_that_only_a_worker_can_say() {
    let text = fs::read_to_string(Path::new(SKILLS).join("brig-work/verdict.md")).unwrap();
    let named: Vec<_> = text
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split_once('`'))
        .map(|(cause, _)| cause)
        .collect();
    assert_eq!(
        named,
        ["criterion-not-met", "finding-open", "rounds-exhausted"]
    );
    for cause in named {
        let verdict = format!(
            "recommendation = \"review-first\"\nreasons = 1\n\
             [[change]]\nkey = \"api\"\nread = true\ncauses = [\"{cause}\"]"
        );
        assert!(is_file_of::<Verdict>(&verdict), "{cause}");
    }
}

#[test]
fn a_command_is_found_however_it_is_written() {
    for (markdown, expected) in [
        ("Run `brig-worker next`.", "next"),
        ("Run `brig-worker\nnext` now.", "next"),
        ("Run ``brig-worker next`` now.", "next"),
        ("| `brig-worker attach` | adds |", "attach"),
        ("`brig-worker help wait`", "help wait"),
        ("`timeout 9 /bin/brig-worker task <task>`", "task 1"),
        ("- Do:\n\n  ```\n  brig-worker tasks\n  ```", "tasks"),
        (
            "```sh\nbrig-worker wait --task <task> \\\n  --hold=540\n```",
            "wait --task 1 --hold=540",
        ),
        ("`$(brig-worker task 2 | tail -1)`", "task 2"),
        (
            "```\nsleep 1 && brig-worker attachment 3\n```",
            "attachment 3",
        ),
        (
            "```\ncurl -d @- a <<'END'\nit's { nxt }\nEND\nbrig-worker tasks\n```",
            "tasks",
        ),
        (
            "- Do:\n\n  ```\n  gh api a <<'END'\n  nxt\n  END\n  brig-worker tasks\n  ```",
            "tasks",
        ),
        (
            "```\nbrig-worker stuck --task 1 --reason \"$(cat <<'END'\nIt's\nEND\n)\"\n```",
            "stuck --task 1 --reason $(cat <<'END'\nIt's\nEND\n)",
        ),
    ] {
        let found = commands(markdown).unwrap();
        let found: Vec<String> = found.iter().map(|words| words.join(" ")).collect();
        assert_eq!(found, [expected], "{markdown}");
    }
}

#[test]
fn a_command_that_this_program_does_not_take_is_found_out() {
    for markdown in [
        "`brig-worker nxt`",
        "`brig-worker nxt --task 1`",
        "`brig-worker wait --task 1 --held 5`",
        "`brig-worker wait --task 1 --hold 541`",
        "`brig-worker attach --task 1 --label note a.md`",
        "`brig-worker declare --task 1 --change api --area monny`",
        "`/code-reviewer --include-nits`",
        "`brig-worker next`, then `brig-worker nxt`",
        "```\nbrig-worker next\nbrig-worker wait --held 5\n```",
        "```\nbrig-worker next; brig-worker nxt\n```",
        "```\nbrig-worker wait\n```",
        "```\nworker=brig-worker\n$worker nxt\n```",
        "```\nbrig-worker stuck --task 1 --reason \"why\n```",
        "Run brig-worker next.",
        "    brig-worker next",
        "~~~\nbrig-worker next\n~~~",
        "Give it --hold 540.",
        "Give it `--hold 540`.",
        "Run `wait --hold 540`.",
        "Run `nxt --task 1`.",
        "Run `brig-worker` `next`.",
        "```\natach --tsk <task> a.md\n```",
        "```\nbrig-worker next\nresume\n```",
        "```\necho a && nxt\n```",
        "```\ncurl a <<'END'\nb\n```",
    ] {
        assert!(commands(markdown).is_err(), "{markdown}");
    }
}

#[test]
fn the_instruction_about_the_account_is_word_for_word() {
    let main = fs::read_to_string(Path::new(SKILLS).join("brig-work/SKILL.md")).unwrap();
    assert!(main.lines().any(|line| line == ABOUT_THE_ACCOUNT));
}

#[test]
fn the_files_of_brig_work_are_the_ones_it_says_to_open() {
    let skill = Path::new(SKILLS).join("brig-work");
    let files = files_under(&skill);
    let mut named = vec![skill.join("SKILL.md")];
    for path in &files {
        let text = fs::read_to_string(path).unwrap();
        for target in text.split("](").skip(1) {
            let target = target.split(')').next().unwrap_or_default();
            if let Some(heading) = target.strip_prefix('#') {
                assert!(has_heading(&text, heading), "{}: {target}", path.display());
            } else {
                named.push(skill.join(target));
            }
        }
    }
    named.sort();
    named.dedup();
    assert_eq!(named, files);
}

fn has_heading(text: &str, anchor: &str) -> bool {
    let headings = text.lines().filter_map(|line| line.strip_prefix("## "));
    headings
        .map(|heading| heading.to_lowercase().replace(' ', "-").replace('`', ""))
        .any(|heading| heading == anchor)
}
