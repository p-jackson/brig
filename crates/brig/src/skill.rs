use std::env;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

pub const LEAD_SKILLS: [(&str, &str); 2] = [
    ("brig/SKILL.md", include_str!("../skills/brig/SKILL.md")),
    (
        "brig-plan/SKILL.md",
        include_str!("../skills/brig-plan/SKILL.md"),
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadSkills {
    Current,
    Different,
    NotInstalled,
}

impl LeadSkills {
    pub fn installed() -> Self {
        directory().map_or(Self::NotInstalled, |directory| {
            Self::in_directory(&directory)
        })
    }

    pub fn in_words(self) -> &'static str {
        match self {
            Self::Current => "the ones in this brig",
            Self::Different => {
                "different from the ones in this brig: run `brig skill install` to replace them"
            }
            Self::NotInstalled => "not installed: run `brig skill install`",
        }
    }

    fn in_directory(directory: &Path) -> Self {
        let found = LEAD_SKILLS.map(|(path, text)| match fs::read(directory.join(path)) {
            Ok(installed) if installed == text.as_bytes() => Self::Current,
            Err(error) if error.kind() == ErrorKind::NotFound => Self::NotInstalled,
            _ => Self::Different,
        });
        match found {
            [first, second] if first == second => first,
            _ => Self::Different,
        }
    }
}

pub fn install() -> Result<()> {
    let directory = directory().context("there is no home directory: set HOME")?;
    let mut stdout = io::stdout().lock();
    for (path, text) in LEAD_SKILLS {
        let path = directory.join(path);
        write(&path, text).with_context(|| format!("could not write {}", path.display()))?;
        writeln!(stdout, "Wrote {}", path.display())?;
    }
    Ok(())
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

fn directory() -> Option<PathBuf> {
    let home = env::home_dir().filter(|home| home.is_absolute())?;
    Some(home.join(".claude/skills"))
}
