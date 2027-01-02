use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use brig_domain::{Priority, RiskLevel, TaskKind};
use brig_proto::host::{self, NewTask};
use serde::de::Error;
use serde::{Deserialize, Deserializer};

use crate::task::read_description;

#[derive(Debug, thiserror::Error)]
pub enum BadBatch {
    #[error("{origin} is not a batch of Tasks")]
    Toml {
        origin: String,
        source: toml::de::Error,
    },
    #[error("Task `{0}`: it has both `description` and `description_file`")]
    TwoDescriptions(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    task: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: String,
    project: String,
    #[serde(deserialize_with = "kind")]
    kind: TaskKind,
    repo: Option<String>,
    title: String,
    description: Option<String>,
    description_file: Option<PathBuf>,
    ticket: Option<String>,
    #[serde(default)]
    part_of: bool,
    #[serde(default, deserialize_with = "risk_level")]
    min_risk: Option<RiskLevel>,
    #[serde(default, deserialize_with = "priority")]
    priority: Option<Priority>,
    #[serde(default)]
    depends_on: Vec<Dependency>,
    follow_up: Option<i64>,
}

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "expected the key of a Task in this batch, or the id of one that is there already"
)]
enum Dependency {
    Id(i64),
    Key(String),
}

fn kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<TaskKind, D::Error> {
    one_of(deserializer, TaskKind::WORDS)
}

fn risk_level<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<RiskLevel>, D::Error> {
    one_of(deserializer, RiskLevel::WORDS).map(Some)
}

fn priority<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Priority>, D::Error> {
    one_of(deserializer, Priority::WORDS).map(Some)
}

fn one_of<'de, D: Deserializer<'de>, T: FromStr>(
    deserializer: D,
    words: &'static [&'static str],
) -> Result<T, D::Error> {
    let word = String::deserialize(deserializer)?;
    word.parse()
        .map_err(|_| D::Error::unknown_variant(&word, words))
}

pub fn read(file: &Path) -> Result<Vec<NewTask>> {
    let is_stdin = file == Path::new("-");
    let origin = if is_stdin {
        "stdin".into()
    } else {
        file.display().to_string()
    };
    let bytes = if is_stdin {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).map(|_| bytes)
    } else {
        fs::read(file)
    };
    let bytes = bytes.with_context(|| format!("could not read {origin}"))?;
    parse(&bytes, origin)
}

pub fn parse(bytes: &[u8], origin: String) -> Result<Vec<NewTask>> {
    let batch: Batch =
        toml::from_slice(bytes).map_err(|source| BadBatch::Toml { origin, source })?;
    batch.task.into_iter().map(Entry::into_new_task).collect()
}

impl Entry {
    fn into_new_task(self) -> Result<NewTask> {
        let description = match (self.description, self.description_file) {
            (Some(_), Some(_)) => return Err(BadBatch::TwoDescriptions(self.key).into()),
            (None, Some(path)) => {
                Some(read_description(&path).with_context(|| format!("Task `{}`", self.key))?)
            }
            (text, None) => text,
        };
        let mut task = NewTask {
            key: Some(self.key),
            project: self.project,
            kind: host::TaskKind::from(self.kind).into(),
            repository: self.repo,
            title: self.title,
            description,
            ticket: self.ticket,
            is_part_of_ticket: self.part_of,
            minimum_risk: self
                .min_risk
                .map(|level| host::RiskLevel::from(level).into()),
            priority: self
                .priority
                .map(|priority| host::Priority::from(priority).into()),
            follow_up: self.follow_up,
            ..Default::default()
        };
        for dependency in self.depends_on {
            match dependency {
                Dependency::Id(id) => task.depends_on.push(id),
                Dependency::Key(key) => task.depends_on_keys.push(key),
            }
        }
        Ok(task)
    }
}
