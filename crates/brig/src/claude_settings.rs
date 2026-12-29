use std::env;
use std::fs;
use std::io::ErrorKind;

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

const CHECK_IN: &str = "brig-worker check-in";
const CHECK_IN_SECONDS: u32 = 5;
const AFTER_A_TOOL: [&str; 2] = ["PostToolUse", "PostToolUseFailure"];
const ATTRIBUTION: &str = "attribution";

pub struct Additions<'a> {
    pub attribution: Option<&'a Value>,
    pub coordinator_url: &'a str,
    pub token: &'a str,
}

pub fn attribution_of_the_operator() -> Result<Option<Value>> {
    let Some(home) = env::home_dir() else {
        return Ok(None);
    };
    let path = home.join(".claude/settings.json");
    let could_not_read = || format!("could not read {}", path.display());
    let text = match fs::read_to_string(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        read => read.with_context(could_not_read)?,
    };
    let mut settings: Map<String, Value> =
        serde_json::from_str(&text).with_context(could_not_read)?;
    Ok(settings.remove(ATTRIBUTION))
}

pub fn merge(settings: &str, additions: &Additions) -> Result<String> {
    let mut settings: Map<String, Value> =
        serde_json::from_str(settings).context("they are not a JSON object")?;
    if let Some(attribution) = additions.attribution {
        settings.insert(ATTRIBUTION.into(), attribution.clone());
    }
    settings.insert("autoMemoryEnabled".into(), false.into());
    let variables = object_in(&mut settings, "env")?;
    for (name, value) in [
        ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
        ("OTEL_LOGS_EXPORTER", "otlp"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", additions.coordinator_url),
        (
            "OTEL_EXPORTER_OTLP_HEADERS",
            &format!("authorization=Bearer {}", additions.token),
        ),
    ] {
        variables.insert(name.into(), value.into());
    }
    let hooks = object_in(&mut settings, "hooks")?;
    for event in AFTER_A_TOOL {
        hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .with_context(|| format!("`{event}` is not a list"))?
            .push(json!({
                "hooks": [
                    { "type": "command", "command": CHECK_IN, "timeout": CHECK_IN_SECONDS }
                ]
            }));
    }
    Ok(serde_json::to_string_pretty(&settings)?)
}

fn object_in<'a>(
    settings: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>> {
    settings
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .with_context(|| format!("`{key}` is not an object"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(settings: &Value, attribution: Option<&Value>) -> Result<Value> {
        let additions = Additions {
            attribution,
            coordinator_url: "http://host.docker.internal:24800",
            token: "c0ffee",
        };
        Ok(serde_json::from_str(&merge(
            &settings.to_string(),
            &additions,
        )?)?)
    }

    fn check_in() -> Value {
        json!({ "hooks": [{ "type": "command", "command": "brig-worker check-in", "timeout": 5 }] })
    }

    #[test]
    fn what_brig_adds_to_a_file_with_nothing_in_it() {
        let expected = json!({
            "autoMemoryEnabled": false,
            "env": {
                "CLAUDE_CODE_ENABLE_TELEMETRY": "1",
                "OTEL_LOGS_EXPORTER": "otlp",
                "OTEL_EXPORTER_OTLP_PROTOCOL": "grpc",
                "OTEL_EXPORTER_OTLP_ENDPOINT": "http://host.docker.internal:24800",
                "OTEL_EXPORTER_OTLP_HEADERS": "authorization=Bearer c0ffee",
            },
            "hooks": { "PostToolUse": [check_in()], "PostToolUseFailure": [check_in()] },
        });
        assert_eq!(merged(&json!({}), None).unwrap(), expected);
    }

    #[test]
    fn everything_that_was_there_is_kept() {
        let own = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "own" }] });
        let status = json!({ "type": "command", "command": "sbx-claude-hook claude-status" });
        let settings = json!({
            "attribution": { "commit": "sbx" },
            "autoMemoryEnabled": true,
            "env": { "KEPT": "yes", "OTEL_LOGS_EXPORTER": "none" },
            "hooks": { "Stop": [own], "PostToolUse": [own] },
            "statusLine": status,
        });
        let attribution = json!({ "commit": "", "pr": "" });
        let merged = merged(&settings, Some(&attribution)).unwrap();
        assert_eq!(merged["attribution"], attribution);
        assert_eq!(merged["autoMemoryEnabled"], json!(false));
        assert_eq!(merged["env"]["KEPT"], json!("yes"));
        assert_eq!(merged["env"]["OTEL_LOGS_EXPORTER"], json!("otlp"));
        assert_eq!(merged["hooks"]["Stop"], json!([own]));
        assert_eq!(merged["hooks"]["PostToolUse"], json!([own, check_in()]));
        assert_eq!(merged["statusLine"], status);
    }

    #[test]
    fn settings_brig_cannot_add_to_are_refused() {
        for settings in [
            json!([]),
            json!({ "env": [] }),
            json!({ "hooks": [] }),
            json!({ "hooks": { "PostToolUse": {} } }),
        ] {
            assert!(merged(&settings, None).is_err(), "{settings}");
        }
    }
}
