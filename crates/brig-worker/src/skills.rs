use std::fs;
use std::iter;
use std::path::{Path, PathBuf};

use brig_proto::worker::SensitiveArea;
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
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
const PROGRAM: &str = "brig-worker";
const FENCE: &str = "```";
const TOML: &str = "toml";
const OTHER_PROGRAMS: [&str; 6] = ["[", "curl", "echo", "gh", "git", "sleep"];
const REVIEWS: [&str; 3] = ["/code-review", "/security-review", "/brig-review-interface"];
const ABOUT_THE_ACCOUNT: &str = "Use any skill or connector the work needs. Hand work in only \
    through `brig-worker`. Leave nothing on the account that outlasts the Session: no published \
    artifact or document, no cloud scheduled task.";

#[derive(Debug, Default, PartialEq)]
struct Written {
    fenced: Vec<String>,
    toml: Vec<String>,
    spans: Vec<String>,
    prose: Vec<String>,
    is_program_apart: bool,
}

impl Written {
    fn in_markdown(text: &str) -> Self {
        let mut written = Self::default();
        let mut paragraph = String::new();
        let mut fenced = None;
        for line in text.lines() {
            let is_fence = line.trim_start().starts_with(FENCE);
            match &mut fenced {
                None if is_fence => {
                    written.add_paragraph(&std::mem::take(&mut paragraph));
                    let (indent, fence) = line.split_at(line.len() - line.trim_start().len());
                    let language = fence.trim_start_matches('`').trim();
                    fenced = Some((indent, language, String::new()));
                }
                None if line.trim().is_empty() => {
                    written.add_paragraph(&std::mem::take(&mut paragraph));
                }
                None => paragraph = format!("{paragraph} {}", line.trim()),
                Some((_, language, code)) if is_fence => {
                    let blocks = match *language {
                        TOML => &mut written.toml,
                        _ => &mut written.fenced,
                    };
                    blocks.push(std::mem::take(code));
                    fenced = None;
                }
                Some((indent, _, code)) => {
                    let line = line.strip_prefix(*indent).unwrap_or(line);
                    *code = format!("{code}{line}\n");
                }
            }
        }
        assert_eq!(fenced, None, "a block of code has no end");
        written.add_paragraph(&paragraph);
        written
    }

    fn add_paragraph(&mut self, text: &str) {
        let mut rest = text;
        let mut is_after_the_program = false;
        while let Some(start) = rest.find('`') {
            self.is_program_apart |= is_after_the_program && rest[..start].trim().is_empty();
            self.prose.push(rest[..start].into());
            let after = rest[start..].trim_start_matches('`');
            let ticks = &rest[start..rest.len() - after.len()];
            let end = after.match_indices('`').map(|(at, _)| at).find(|&at| {
                let run = &after[at..];
                let length = run.len() - run.trim_start_matches('`').len();
                !after[..at].ends_with('`') && length == ticks.len()
            });
            let end = end.unwrap_or_else(|| panic!("a code span has no end: {rest}"));
            self.spans.push(after[..end].into());
            is_after_the_program = &after[..end] == PROGRAM;
            rest = &after[end + ticks.len()..];
        }
        self.prose.push(rest.into());
    }
}

fn commands(markdown: &str) -> Result<Vec<Vec<String>>, String> {
    let written = Written::in_markdown(markdown);
    let mut found = Vec::new();
    if written.is_program_apart {
        return Err(format!("{PROGRAM} and its command stand in two code spans"));
    }
    for prose in &written.prose {
        if prose.contains(PROGRAM) || names_a_flag(prose) {
            return Err(format!("a command or a flag stands outside code: {prose}"));
        }
    }
    for span in &written.spans {
        let first = span.split_whitespace().next().unwrap_or_default();
        if names_a_flag(span) && !is_program(first) && !REVIEWS.contains(&first) {
            return Err(format!("`{span}` is a command without its program"));
        }
        if span != PROGRAM {
            for words in calls(span)? {
                if !(words.len() == 1 && is_command(&words[0])) {
                    check(&words)?;
                }
                found.push(words);
            }
        }
    }
    for code in &written.fenced {
        let code = code.replace("\\\n", " ");
        for program in programs(&code)? {
            if !is_program(&program) {
                return Err(format!("`{program}` is not a program the skills run"));
            }
        }
        for words in calls(&code)? {
            check(&words)?;
            found.push(words);
        }
    }
    Ok(found)
}

fn files(markdown: &str) -> Result<Vec<&'static str>, String> {
    let written = Written::in_markdown(markdown);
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
        let (kind, _) = kind.ok_or_else(|| format!("no command takes this file:\n{file}"))?;
        match areas_in(&file).find(|area| listed_area(area).is_none()) {
            Some(area) => Err(format!("`{area}` is not a Sensitive Area")),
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

fn names_a_flag(text: &str) -> bool {
    text.match_indices("--").any(|(at, dashes)| {
        let follows = text[at + dashes.len()..].chars().next();
        follows.is_some_and(|next| next.is_ascii_alphabetic())
    })
}

fn is_command(name: &str) -> bool {
    Cli::command().find_subcommand(name).is_some()
}

fn is_program(name: &str) -> bool {
    name.rsplit('/').next() == Some(PROGRAM) || OTHER_PROGRAMS.contains(&name)
}

fn programs(code: &str) -> Result<Vec<String>, String> {
    let code = with_numbers_for_placeholders(code);
    let mut programs = Vec::new();
    let mut rest = code.as_str();
    while !rest.is_empty() {
        let (words, after) = command(rest).ok_or_else(|| format!("a quote has no end: {code}"))?;
        programs.extend(words.into_iter().next());
        rest = match after.strip_prefix("<<") {
            Some(here) => after_the_document(here)?,
            None => after.get(1..).unwrap_or_default(),
        };
    }
    Ok(programs)
}

fn after_the_document(here: &str) -> Result<&str, String> {
    let (end, body) = here.split_once('\n').unwrap_or((here, ""));
    let end = format!("{}\n", end.trim().trim_matches('\''));
    let found = body.split_inclusive('\n').scan(0, |at, line| {
        *at += line.len();
        Some((*at, line))
    });
    let mut ends = found.filter(|(_, line)| *line == end);
    let (at, _) = ends
        .next()
        .ok_or_else(|| format!("the text after `<<{here}` has no end"))?;
    Ok(&body[at..])
}

fn check(words: &[String]) -> Result<(), String> {
    let mut areas = words.windows(2).filter(|pair| pair[0] == "--area");
    if let Some([_, area]) = areas.find(|pair| listed_area(&pair[1]).is_none()) {
        return Err(format!("`{area}` is not a Sensitive Area"));
    }
    match Cli::try_parse_from(iter::once(PROGRAM).chain(words.iter().map(String::as_str))) {
        Err(error) if error.kind() != ErrorKind::DisplayHelp => {
            Err(format!("{PROGRAM} {}: {error}", words.join(" ")))
        }
        _ => Ok(()),
    }
}

fn calls(code: &str) -> Result<Vec<Vec<String>>, String> {
    let code = with_numbers_for_placeholders(code);
    code.match_indices(PROGRAM)
        .map(|(at, _)| {
            let call = &code[at + PROGRAM.len()..];
            if call.starts_with(char::is_whitespace) {
                words(call).ok_or_else(|| format!("a quote has no end: {code}"))
            } else {
                Err(format!("{PROGRAM} is not followed by a command: {code}"))
            }
        })
        .collect()
}

fn with_numbers_for_placeholders(code: &str) -> String {
    let mut filled = String::new();
    let mut rest = code;
    while let Some(start) = rest.find('<') {
        filled.push_str(&rest[..start]);
        rest = &rest[start..];
        let name = rest[1..].split('>').next().unwrap_or_default();
        let is_placeholder = rest[1..].len() > name.len()
            && !name.is_empty()
            && name.chars().all(|each| each.is_ascii_lowercase());
        let (text, length) = if is_placeholder {
            ("1", name.len() + 2)
        } else {
            ("<", 1)
        };
        filled.push_str(text);
        rest = &rest[length..];
    }
    filled + rest
}

fn words(call: &str) -> Option<Vec<String>> {
    command(call).map(|(words, _)| words)
}

fn command(code: &str) -> Option<(Vec<String>, &str)> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut end = code.len();
    for (at, next) in code.char_indices() {
        if quote == Some(next) {
            quote = None;
        } else if quote.is_some() {
            word.get_or_insert_default().push(next);
        } else if matches!(next, '"' | '\'') {
            quote = Some(next);
            word.get_or_insert_default();
        } else if matches!(next, '\n' | ';' | '|' | '&' | ')' | '<' | '>') {
            end = at;
            break;
        } else if next.is_whitespace() {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(next);
        }
    }
    words.extend(word);
    quote.is_none().then_some((words, &code[end..]))
}

fn files_under(directory: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(directory).unwrap();
    let paths = entries.map(|entry| entry.unwrap().path());
    paths
        .flat_map(|path| {
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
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
    let mut files = files;
    files.sort();
    assert_eq!(named, files);
}

fn has_heading(text: &str, anchor: &str) -> bool {
    let headings = text.lines().filter_map(|line| line.strip_prefix("## "));
    headings
        .map(|heading| heading.to_lowercase().replace(' ', "-").replace('`', ""))
        .any(|heading| heading == anchor)
}
