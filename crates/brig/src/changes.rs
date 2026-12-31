use std::io::{self, Write};

use brig_domain::{JudgementCallKind, RiskLevel, SensitiveArea};
use brig_proto::{Mark, host};
use serde::Serialize;

use crate::attachment::WorkersText;
use crate::task::UNKNOWN;

#[derive(Serialize)]
pub struct Change {
    key: String,
    risk_level: &'static str,
    touches_interface: bool,
    sensitive_areas: Vec<&'static str>,
    custom_sensitive_areas: Vec<WorkersText>,
    judgement_calls: Vec<JudgementCall>,
    base: Option<String>,
    head: Option<String>,
    is_due_again: bool,
    watched_paths: Vec<WatchedPath>,
}

#[derive(Serialize)]
struct WatchedPath {
    pattern: String,
    label: String,
    files: Vec<WorkersText>,
    matches: u64,
}

#[derive(Serialize)]
struct JudgementCall {
    kind: &'static str,
    chosen: WorkersText,
    rejected: WorkersText,
}

impl From<host::Change> for Change {
    fn from(change: host::Change) -> Self {
        let values = change.values.unwrap_or_default();
        let text = |text| WorkersText {
            worker: change.worker.clone(),
            text,
        };
        let area = |area| SensitiveArea::from_wire(area).map_or(UNKNOWN, SensitiveArea::as_str);
        let kind = |call: &host::JudgementCall| {
            JudgementCallKind::from_wire(call.kind()).map_or(UNKNOWN, JudgementCallKind::as_str)
        };
        Self {
            risk_level: risk_in_words(values.risk_level()),
            touches_interface: values.touches_interface,
            sensitive_areas: values.sensitive_areas().map(area).collect(),
            custom_sensitive_areas: values
                .custom_sensitive_areas
                .into_iter()
                .map(text)
                .collect(),
            judgement_calls: values
                .judgement_calls
                .into_iter()
                .map(|call| JudgementCall {
                    kind: kind(&call),
                    chosen: text(call.chosen),
                    rejected: text(call.rejected),
                })
                .collect(),
            base: change.base,
            head: change.head,
            is_due_again: change.is_due_again,
            watched_paths: change
                .watched_paths
                .into_iter()
                .map(|path| WatchedPath {
                    pattern: path.pattern,
                    label: path.label,
                    files: path.files.into_iter().map(text).collect(),
                    matches: path.matches,
                })
                .collect(),
            key: change.key,
        }
    }
}

pub fn risk_in_words(level: host::RiskLevel) -> &'static str {
    RiskLevel::from_wire(level).map_or(UNKNOWN, RiskLevel::as_str)
}

pub fn print_change(out: &mut impl Write, mark: &Mark, change: &Change) -> io::Result<()> {
    writeln!(out, "  {}", change.key)?;
    writeln!(out, "    Risk Level: {}", change.risk_level)?;
    let interface = if change.touches_interface {
        "yes"
    } else {
        "no"
    };
    writeln!(out, "    Touches the interface: {interface}")?;
    if let (Some(base), Some(head)) = (&change.base, &change.head) {
        writeln!(out, "    Base: {base}")?;
        writeln!(out, "    Head: {head}")?;
    }
    if change.is_due_again {
        writeln!(out, "    Due again: the Change below it has moved")?;
    }
    if !change.sensitive_areas.is_empty() {
        let areas = change.sensitive_areas.join(", ");
        writeln!(out, "    Sensitive Areas: {areas}")?;
    }
    if let Some(WorkersText { worker, .. }) = change.custom_sensitive_areas.first() {
        let names = change.custom_sensitive_areas.iter();
        let names: Vec<_> = names.map(|name| name.text.as_str()).collect();
        writeln!(out, "    Custom Sensitive Areas:")?;
        write!(out, "{}", mark.around(worker, &names.join("\n")))?;
    }
    for call in &change.judgement_calls {
        writeln!(out, "    Judgement Call: {}", call.kind)?;
        let (chosen, rejected) = (&call.chosen, &call.rejected);
        let text = format!("Chosen: {}\nRejected: {}", chosen.text, rejected.text);
        write!(out, "{}", mark.around(&chosen.worker, &text))?;
    }
    for path in &change.watched_paths {
        print_watched_path(out, mark, path)?;
    }
    Ok(())
}

fn print_watched_path(out: &mut impl Write, mark: &Mark, path: &WatchedPath) -> io::Result<()> {
    let (pattern, label, matches) = (&path.pattern, &path.label, path.matches);
    let files = if matches == 1 { "file" } else { "files" };
    let listed = path.files.len();
    let listed = if u64::try_from(listed).is_ok_and(|listed| listed < matches) {
        format!(", {listed} listed")
    } else {
        String::new()
    };
    writeln!(
        out,
        "    Watched Path: {pattern}  {label}  {matches} {files}{listed}"
    )?;
    if let Some(WorkersText { worker, .. }) = path.files.first() {
        let files: Vec<_> = path.files.iter().map(|file| file.text.as_str()).collect();
        write!(out, "{}", mark.around(worker, &files.join("\n")))?;
    }
    Ok(())
}
