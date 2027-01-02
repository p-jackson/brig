use std::path::{Path, PathBuf};
use std::{fs, io, iter, mem};

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Command;
use clap::error::ErrorKind;

const FENCE: &str = "```";
const TOML: &str = "toml";

pub struct SkillsOf {
    pub program: &'static str,
    pub command: fn() -> Command,
    pub other_programs: &'static [&'static str],
    pub slash_commands: &'static [&'static str],
}

#[derive(Debug, Default)]
pub struct Written {
    pub fenced: Vec<String>,
    pub toml: Vec<String>,
    paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Default)]
struct Paragraph {
    spans: Vec<String>,
    prose: Vec<String>,
}

struct Block<'a> {
    indent: &'a str,
    language: &'a str,
    code: String,
}

impl Written {
    pub fn in_markdown(text: &str) -> Result<Self> {
        let mut written = Self::default();
        let mut paragraph = String::new();
        let mut open: Option<Block<'_>> = None;
        for line in text.lines() {
            let is_fence = line.trim_start().starts_with(FENCE);
            match open.take() {
                None if is_fence => {
                    written.add_paragraph(&mem::take(&mut paragraph))?;
                    let (indent, fence) = line.split_at(line.len() - line.trim_start().len());
                    open = Some(Block {
                        indent,
                        language: fence.trim_start_matches('`').trim(),
                        code: String::new(),
                    });
                }
                None if line.trim().is_empty() => {
                    written.add_paragraph(&mem::take(&mut paragraph))?;
                }
                None if line.trim_start().starts_with('|') => {
                    written.add_paragraph(&mem::take(&mut paragraph))?;
                    written.add_paragraph(line)?;
                }
                None => paragraph = format!("{paragraph} {}", line.trim()),
                Some(block) if is_fence => match block.language {
                    TOML => written.toml.push(block.code),
                    _ => written.fenced.push(block.code),
                },
                Some(mut block) => {
                    block.code += line.strip_prefix(block.indent).unwrap_or(line);
                    block.code.push('\n');
                    open = Some(block);
                }
            }
        }
        ensure!(open.is_none(), "a block of code has no end");
        written.add_paragraph(&paragraph)?;
        Ok(written)
    }

    fn add_paragraph(&mut self, text: &str) -> Result<()> {
        let mut paragraph = Paragraph::default();
        let mut rest = text;
        while let Some((before, from)) = rest.find('`').map(|start| rest.split_at(start)) {
            paragraph.prose.push(before.into());
            let after = from.trim_start_matches('`');
            let ticks = from.len() - after.len();
            let (span, later) = up_to_ticks(after, ticks)
                .with_context(|| format!("a code span has no end: {rest}"))?;
            paragraph.spans.push(span.into());
            rest = later;
        }
        paragraph.prose.push(rest.into());
        self.paragraphs.push(paragraph);
        Ok(())
    }
}

fn up_to_ticks(text: &str, ticks: usize) -> Option<(&str, &str)> {
    let mut from = 0;
    loop {
        let (before, run) = text.split_at(from + text.get(from..)?.find('`')?);
        let after = run.trim_start_matches('`');
        if run.len() - after.len() == ticks {
            return Some((before, after));
        }
        from = text.len() - after.len();
    }
}

impl SkillsOf {
    pub fn commands(&self, markdown: &str) -> Result<Vec<Vec<String>>> {
        let written = Written::in_markdown(markdown)?;
        let mut found = Vec::new();
        for paragraph in &written.paragraphs {
            self.add_commands_of(paragraph, &mut found)?;
        }
        for code in &written.fenced {
            let code = code.replace("\\\n", " ");
            for program in programs(&code)? {
                ensure!(
                    self.is_program(&program),
                    "`{program}` is not a program the skills run"
                );
            }
            for words in self.calls(&code)? {
                self.check(&words)?;
                found.push(words);
            }
        }
        Ok(found)
    }

    fn add_commands_of(&self, paragraph: &Paragraph, found: &mut Vec<Vec<String>>) -> Result<()> {
        let followed = paragraph.spans.len().saturating_sub(1);
        let between = paragraph.prose.iter().skip(1).take(followed);
        for (span, after) in paragraph.spans.iter().zip(between) {
            ensure!(
                span != self.program || !after.trim().is_empty(),
                "{} and its command stand in two code spans",
                self.program
            );
        }
        for prose in &paragraph.prose {
            ensure!(
                self.uses(prose).next().is_none() && !names_a_flag(prose),
                "a command or a flag stands outside code: {prose}"
            );
        }
        let mut last: Option<Vec<String>> = None;
        for span in &paragraph.spans {
            if span.starts_with("--") && names_a_flag(span) {
                let command = last.iter().flatten().cloned();
                let flag = words(&with_numbers_for_placeholders(span))?;
                let with_it: Vec<_> = command.chain(flag).collect();
                ensure!(last.is_some(), "`{span}` follows no command");
                self.check(&with_it)?;
                continue;
            }
            let first = span.split_whitespace().next().unwrap_or_default();
            ensure!(
                !names_a_flag(span)
                    || self.is_program(first)
                    || self.slash_commands.contains(&first),
                "`{span}` is a command without its program"
            );
            if span == self.program {
                continue;
            }
            for words in self.calls(span)? {
                let is_a_name = match words.as_slice() {
                    [name] => (self.command)().find_subcommand(name).is_some(),
                    _ => false,
                };
                if !is_a_name {
                    self.check(&words)?;
                }
                last = Some(words.clone());
                found.push(words);
            }
        }
        Ok(())
    }

    fn is_program(&self, name: &str) -> bool {
        name.rsplit('/').next() == Some(self.program) || self.other_programs.contains(&name)
    }

    fn check(&self, words: &[String]) -> Result<()> {
        let words = iter::once(self.program).chain(words.iter().map(String::as_str));
        match (self.command)().try_get_matches_from(words.clone()) {
            Err(error) if error.kind() != ErrorKind::DisplayHelp => {
                let words: Vec<_> = words.collect();
                Err(anyhow!("{}: {error}", words.join(" ")))
            }
            _ => Ok(()),
        }
    }

    fn uses<'a>(&self, text: &'a str) -> impl Iterator<Item = &'a str> {
        let goes_on = |letter: char| letter.is_alphanumeric() || "-_".contains(letter);
        text.match_indices(self.program)
            .map(|(at, name)| text.split_at(at + name.len()))
            .filter(move |(before, after)| {
                let name_start = before.len() - self.program.len();
                let before = before.get(..name_start).unwrap_or_default();
                !before.ends_with(|letter| goes_on(letter) || letter == '.')
                    && !after.starts_with(|letter| goes_on(letter) || letter == '/')
            })
            .map(|(_, after)| after)
    }

    fn calls(&self, code: &str) -> Result<Vec<Vec<String>>> {
        let code = with_numbers_for_placeholders(code);
        self.uses(&code)
            .map(|call| {
                ensure!(
                    call.starts_with(char::is_whitespace),
                    "{} is not followed by a command: {code}",
                    self.program
                );
                words(call)
            })
            .collect()
    }
}

fn names_a_flag(text: &str) -> bool {
    text.split("--")
        .skip(1)
        .any(|after| after.starts_with(|next: char| next.is_ascii_alphabetic()))
}

fn programs(code: &str) -> Result<Vec<String>> {
    let code = with_numbers_for_placeholders(code);
    let mut programs = Vec::new();
    let mut rest = code.as_str();
    while !rest.is_empty() {
        let (words, after) = command(rest)?;
        programs.extend(words.into_iter().next());
        rest = match after.strip_prefix("<<") {
            Some(here) => document_and_rest(here)?.1,
            None => after.get(1..).unwrap_or_default(),
        };
    }
    Ok(programs)
}

pub fn here_documents(code: &str) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut rest = code;
    while let Some((_, here)) = rest.split_once("<<") {
        let (document, after) = document_and_rest(here)?;
        found.push(document.into());
        rest = after;
    }
    Ok(found)
}

fn document_and_rest(here: &str) -> Result<(&str, &str)> {
    let (end, body) = here.split_once('\n').unwrap_or((here, ""));
    let end = format!("{}\n", end.trim().trim_matches('\''));
    let mut length = 0;
    for line in body.split_inclusive('\n') {
        if line == end {
            let (document, rest) = body.split_at(length);
            return Ok((document, rest.strip_prefix(line).unwrap_or(rest)));
        }
        length += line.len();
    }
    bail!("the text after `<<{here}` has no end")
}

#[must_use]
pub fn with_numbers_for_placeholders(code: &str) -> String {
    let mut pieces = code.split('<');
    let mut filled = String::from(pieces.next().unwrap_or_default());
    for piece in pieces {
        let named = piece.split_once('>').filter(|(name, _)| {
            !name.is_empty() && name.chars().all(|each| each.is_ascii_lowercase())
        });
        match named {
            Some((_, rest)) => filled = filled + "1" + rest,
            None => filled = filled + "<" + piece,
        }
    }
    filled
}

fn words(call: &str) -> Result<Vec<String>> {
    command(call).map(|(words, _)| words)
}

fn command(code: &str) -> Result<(Vec<String>, &str)> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut rest = "";
    for (at, next) in code.char_indices() {
        if quote == Some(next) {
            quote = None;
        } else if quote.is_some() {
            word.get_or_insert_default().push(next);
        } else if matches!(next, '"' | '\'') {
            quote = Some(next);
            word.get_or_insert_default();
        } else if matches!(next, '\n' | ';' | '|' | '&' | ')' | '<' | '>') {
            rest = code.split_at(at).1;
            break;
        } else if next.is_whitespace() {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(next);
        }
    }
    words.extend(word);
    ensure!(quote.is_none(), "a quote has no end: {code}");
    Ok((words, rest))
}

pub fn files_under(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(files_under(&path)?);
        } else {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}
