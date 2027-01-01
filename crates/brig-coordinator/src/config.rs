use std::fs;
use std::io::{self, ErrorKind};
use std::num::NonZeroU16;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use brig_domain::LinearWorkspace;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use crate::CommandLine;

/// Why the configuration file was refused.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file is there and cannot be read.
    #[error("could not read {}", path.display())]
    Unreadable {
        /// The configuration file.
        path: PathBuf,
        /// What reading it ended in.
        source: io::Error,
    },
    /// The file is not TOML, has an unknown key or has a value that is not allowed.
    #[error("{} is not a valid configuration", path.display())]
    Invalid {
        /// The configuration file.
        path: PathBuf,
        /// What is wrong, and on which line.
        source: toml::de::Error,
    },
}

/// The settings in `config.toml`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The largest Attachment, in bytes: from 64 KiB to 3 MiB.
    #[serde(deserialize_with = "whole_number::<_, 65_536, 3_145_728>")]
    pub attachment_bytes: u32,
    /// How many Attachments a Worker may write under one Claim.
    #[serde(deserialize_with = "whole_number::<_, 1, { u32::MAX }>")]
    pub attachments_per_claim: u32,
    /// How many calls a Worker may make in a minute, and at once.
    #[serde(deserialize_with = "whole_number::<_, 1, { u32::MAX }>")]
    pub worker_calls_per_minute: u32,
    /// How many Usage rows are kept for a Worker in an hour.
    #[serde(deserialize_with = "whole_number::<_, 1, { u32::MAX }>")]
    pub usage_rows_per_hour: u32,
    /// Where a new Worker's port comes from.
    #[serde(deserialize_with = "worker_ports")]
    pub worker_ports: WorkerPorts,
    /// Where the board listens.
    #[serde(deserialize_with = "board_port")]
    pub board_port: BoardPort,
    /// Opens the Operator's browser, with the address added as the last argument.
    pub browser_command: CommandLine,
    /// Sends an Alert, with `{title}` and `{body}` in its arguments filled in. None when Alerts are
    /// off, which an empty list says.
    #[serde(deserialize_with = "command_or_none")]
    pub alert_command: Option<CommandLine>,
    /// How many minutes a Worker that holds a Task may go unheard before it counts as silent: at
    /// least 10.
    #[serde(deserialize_with = "whole_number::<_, 10, { u32::MAX }>")]
    pub silent_after_minutes: u32,
    /// How many days after its end a Task is folded away: at least 1.
    #[serde(deserialize_with = "whole_number::<_, 1, { u32::MAX }>")]
    pub fold_ended_after_days: u32,
    /// The Operator's Linear workspace. None when it is not set, and then the board links no Ticket
    /// in Linear.
    #[serde(deserialize_with = "linear_workspace")]
    pub linear_workspace: Option<LinearWorkspace>,
}

/// Where a new Worker's port comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerPorts {
    /// The lowest free port in the range.
    Range(RangeInclusive<u16>),
    /// Whichever port the operating system gives.
    OperatingSystem,
}

/// Where the board listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardPort {
    /// This port, at every start.
    Number(NonZeroU16),
    /// Whichever port the operating system gives.
    OperatingSystem,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NumberOrText {
    Number(i64),
    Text(String),
}

const OPENS_THE_BROWSER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};
const SENDS_AN_ALERT: (&str, &[&str]) = if cfg!(target_os = "macos") {
    (
        "osascript",
        &[
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            "{title}",
            "{body}",
        ],
    )
} else {
    ("notify-send", &["{title}", "{body}"])
};
const BOARD_PORT: NonZeroU16 = NonZeroU16::new(24_700).unwrap();

impl Default for Config {
    fn default() -> Self {
        Self {
            attachment_bytes: 1_048_576,
            attachments_per_claim: 200,
            worker_calls_per_minute: 60,
            usage_rows_per_hour: 20_000,
            worker_ports: WorkerPorts::Range(24_800..=24_999),
            board_port: BoardPort::Number(BOARD_PORT),
            browser_command: CommandLine::new(OPENS_THE_BROWSER, &[]),
            alert_command: Some(CommandLine::new(SENDS_AN_ALERT.0, SENDS_AN_ALERT.1)),
            silent_after_minutes: 15,
            fold_ended_after_days: 14,
            linear_workspace: None,
        }
    }
}

impl Config {
    /// Reads the configuration file. A file that is not there gives the defaults.
    pub fn read(path: &Path) -> Result<Self, ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                let path = path.to_owned();
                return Err(ConfigError::Unreadable { path, source });
            }
        };
        toml::from_str(&text).map_err(|source| ConfigError::Invalid {
            path: path.to_owned(),
            source,
        })
    }
}

fn whole_number<'de, D: Deserializer<'de>, const LEAST: u32, const MOST: u32>(
    deserializer: D,
) -> Result<u32, D::Error> {
    let number = i64::deserialize(deserializer)?;
    u32::try_from(number)
        .ok()
        .filter(|number| (LEAST..=MOST).contains(number))
        .ok_or_else(|| D::Error::custom(format!("{number} is not from {LEAST} to {MOST}")))
}

fn command_or_none<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<CommandLine>, D::Error> {
    let words = Vec::<String>::deserialize(deserializer)?;
    (!words.is_empty())
        .then(|| words.try_into().map_err(D::Error::custom))
        .transpose()
}

fn linear_workspace<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<LinearWorkspace>, D::Error> {
    let name = String::deserialize(deserializer)?;
    name.parse().map(Some).map_err(D::Error::custom)
}

fn worker_ports<'de, D: Deserializer<'de>>(deserializer: D) -> Result<WorkerPorts, D::Error> {
    let text = String::deserialize(deserializer)?;
    if text == "os" {
        return Ok(WorkerPorts::OperatingSystem);
    }
    port_range(&text).map(WorkerPorts::Range).ok_or_else(|| {
        D::Error::custom("expected a range of ports such as \"24800-24999\", or \"os\"")
    })
}

fn port_range(text: &str) -> Option<RangeInclusive<u16>> {
    let (first, last) = text.split_once('-')?;
    let ports = first.parse().ok()?..=last.parse().ok()?;
    (*ports.start() > 0 && !ports.is_empty()).then_some(ports)
}

fn board_port<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BoardPort, D::Error> {
    let port = match NumberOrText::deserialize(deserializer) {
        Ok(NumberOrText::Number(number)) => u16::try_from(number)
            .ok()
            .and_then(NonZeroU16::new)
            .map(BoardPort::Number),
        Ok(NumberOrText::Text(text)) if text == "os" => Some(BoardPort::OperatingSystem),
        Ok(NumberOrText::Text(_)) | Err(_) => None,
    };
    port.ok_or_else(|| D::Error::custom("expected a port from 1 to 65535, or \"os\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Config, ConfigError> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, text).unwrap();
        Config::read(&path)
    }

    fn command(words: &[&str]) -> CommandLine {
        let words: Vec<_> = words.iter().map(|&word| word.to_owned()).collect();
        words.try_into().unwrap()
    }

    fn refusal(text: &str) -> String {
        match read(text) {
            Err(ConfigError::Invalid { source, .. }) => source.to_string(),
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn an_absent_file_and_an_empty_one_give_the_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let absent = Config::read(&directory.path().join("config.toml")).unwrap();
        let defaults = Config {
            attachment_bytes: 1024 * 1024,
            attachments_per_claim: 200,
            worker_calls_per_minute: 60,
            usage_rows_per_hour: 20_000,
            worker_ports: WorkerPorts::Range(24_800..=24_999),
            board_port: BoardPort::Number(24_700.try_into().unwrap()),
            browser_command: command(&[if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            }]),
            alert_command: Some(command(if cfg!(target_os = "macos") {
                &[
                    "osascript",
                    "-e",
                    "on run argv",
                    "-e",
                    "display notification (item 2 of argv) with title (item 1 of argv)",
                    "-e",
                    "end run",
                    "{title}",
                    "{body}",
                ]
            } else {
                &["notify-send", "{title}", "{body}"]
            })),
            silent_after_minutes: 15,
            fold_ended_after_days: 14,
            linear_workspace: None,
        };
        assert_eq!(absent, defaults);
        assert_eq!(read("").unwrap(), defaults);
    }

    #[test]
    fn every_key_is_read() {
        let config = read(
            "attachment_bytes = 65536\nattachments_per_claim = 1\nworker_calls_per_minute = 2\n\
             usage_rows_per_hour = 3\nworker_ports = \"os\"\nboard_port = \"os\"\n\
             browser_command = [\"firefox\", \"--new-window\"]\n\
             alert_command = [\"herdr\", \"{title}\"]\nsilent_after_minutes = 10\n\
             fold_ended_after_days = 1\nlinear_workspace = \"acme\"\n",
        );
        let expected = Config {
            attachment_bytes: 65_536,
            attachments_per_claim: 1,
            worker_calls_per_minute: 2,
            usage_rows_per_hour: 3,
            worker_ports: WorkerPorts::OperatingSystem,
            board_port: BoardPort::OperatingSystem,
            browser_command: command(&["firefox", "--new-window"]),
            alert_command: Some(command(&["herdr", "{title}"])),
            silent_after_minutes: 10,
            fold_ended_after_days: 1,
            linear_workspace: Some("acme".parse().unwrap()),
        };
        assert_eq!(config.unwrap(), expected);
    }

    #[test]
    fn one_key_leaves_the_others_at_their_defaults() {
        let config = read("worker_ports = \"1-1\"").unwrap();
        let expected = Config {
            worker_ports: WorkerPorts::Range(1..=1),
            ..Config::default()
        };
        assert_eq!(config, expected);
    }

    #[test]
    fn an_unknown_key_is_refused_by_name() {
        assert!(refusal("colour = 1").contains("unknown field `colour`"));
        assert!(refusal("[colour]").contains("unknown field `colour`"));
    }

    #[test]
    fn a_number_out_of_range_is_refused() {
        read("attachment_bytes = 3145728").unwrap();
        for value in ["65535", "3145729", "-1", "4295032832"] {
            let refusal = refusal(&format!("attachment_bytes = {value}"));
            let expected = format!("{value} is not from 65536 to 3145728");
            assert!(refusal.contains(&expected), "{refusal}");
        }
        for key in [
            "attachments_per_claim",
            "worker_calls_per_minute",
            "usage_rows_per_hour",
            "fold_ended_after_days",
        ] {
            for value in ["0", "-1", "4294967296"] {
                let refusal = refusal(&format!("{key} = {value}"));
                let expected = format!("{value} is not from 1 to 4294967295");
                assert!(refusal.contains(&expected), "{refusal}");
                assert!(refusal.contains(key), "{refusal}");
            }
        }
        for value in ["9", "0", "-15", "4294967296"] {
            let refusal = refusal(&format!("silent_after_minutes = {value}"));
            let expected = format!("{value} is not from 10 to 4294967295");
            assert!(refusal.contains(&expected), "{refusal}");
            assert!(refusal.contains("silent_after_minutes"), "{refusal}");
        }
    }

    #[test]
    fn a_value_of_another_type_is_refused() {
        for text in [
            "attachment_bytes = \"1 MiB\"",
            "attachments_per_claim = 1.5",
            "silent_after_minutes = 12.5",
            "fold_ended_after_days = 1.5",
            "worker_ports = 24800",
        ] {
            assert!(refusal(text).contains("invalid type"), "{text}");
        }
    }

    #[test]
    fn a_workspace_that_is_not_one_part_of_a_path_is_refused() {
        for name in ["", "..", "acme/team", "acme?a", "https://linear.app/acme/"] {
            let refusal = refusal(&format!("linear_workspace = \"{name}\""));
            let expected = "expected the <name> in linear.app/<name>/";
            assert!(refusal.contains(expected), "{refusal}");
            assert!(refusal.contains("| linear_workspace"), "{refusal}");
        }
        assert!(refusal("linear_workspace = 1").contains("invalid type"));
    }

    #[test]
    fn ports_that_are_not_a_range_are_refused() {
        for ports in ["", "24800", "2-1", "0-1", "1-65536", "a-b", "1-2-3", "OS"] {
            let refusal = refusal(&format!("worker_ports = \"{ports}\""));
            assert!(refusal.contains("expected a range of ports"), "{refusal}");
        }
    }

    #[test]
    fn the_board_has_one_port() {
        for port in [1, 65_535] {
            let config = read(&format!("board_port = {port}")).unwrap();
            let expected = BoardPort::Number(port.try_into().unwrap());
            assert_eq!(config.board_port, expected);
        }
        for port in ["0", "65536", "-1", "1.5", "\"24700\"", "\"OS\"", "[]"] {
            let refusal = refusal(&format!("board_port = {port}"));
            assert!(
                refusal.contains("expected a port from 1 to 65535"),
                "{refusal}"
            );
        }
    }

    #[test]
    fn an_empty_alert_command_turns_alerts_off() {
        assert_eq!(read("alert_command = []").unwrap().alert_command, None);
        for words in ["[\"\"]", "[\"\", \"{title}\"]"] {
            let refusal = refusal(&format!("alert_command = {words}"));
            let expected = "expected a list that starts with a program";
            assert!(refusal.contains(expected), "{refusal}");
        }
        for words in ["\"notify-send\"", "false", "[1]"] {
            let refusal = refusal(&format!("alert_command = {words}"));
            assert!(refusal.contains("invalid type"), "{refusal}");
        }
    }

    #[test]
    fn a_command_names_a_program() {
        for words in ["[]", "[\"\"]", "[\"\", \"firefox\"]"] {
            let refusal = refusal(&format!("browser_command = {words}"));
            let expected = "expected a list that starts with a program";
            assert!(refusal.contains(expected), "{refusal}");
        }
        for words in ["\"xdg-open\"", "[1]"] {
            let refusal = refusal(&format!("browser_command = {words}"));
            assert!(refusal.contains("invalid type"), "{refusal}");
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let error = Config::read(directory.path()).unwrap_err();
        assert!(matches!(error, ConfigError::Unreadable { .. }));
    }
}
