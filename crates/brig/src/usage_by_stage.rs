use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_domain::{
    UsagePlace, claim_in_words, in_dollars, missed_usage_in_words, model_in_words,
    no_usage_in_words, rest_in_words, usage_line_in_words, usage_notes,
};
use brig_proto::host::{self, GetTaskUsageRequest, GetTaskUsageResponse};
use serde::Serialize;

use crate::client::call;
use crate::output::{local_time, print_json};
use crate::task::UNKNOWN;

const HEADS: [&str; 8] = [
    "",
    "REQUESTS",
    "INPUT",
    "OUTPUT",
    "CACHE READ",
    "CACHE WRITE",
    "ESTIMATE",
    "MODELS",
];

#[derive(Serialize)]
struct Report {
    task_id: i64,
    claims: Vec<Claim>,
    total: Spent,
}

#[derive(Serialize)]
struct Claim {
    worker: String,
    worker_id: i64,
    brig_worker_version: String,
    kit_hash: String,
    claimed_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    ended_at_ms: Option<i64>,
    lines: Vec<Line>,
    coordinator_down: Vec<Down>,
}

#[derive(Serialize)]
struct Line {
    stage: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<String>,
    #[serde(flatten)]
    spent: Spent,
    #[serde(skip_serializing_if = "Option::is_none")]
    reviews: Option<SelfReview>,
}

#[derive(Serialize)]
struct SelfReview {
    by_skill: Vec<Review>,
    rest: Spent,
    more_reviews: u64,
}

#[derive(Serialize)]
struct Review {
    skill_name: String,
    #[serde(flatten)]
    spent: Spent,
}

#[derive(Serialize)]
struct Spent {
    requests: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    estimate_usd_micros: u64,
    models: Vec<ModelAndEffort>,
    more_models: u64,
}

#[derive(Serialize)]
struct ModelAndEffort {
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    requests: u64,
}

#[derive(Serialize)]
struct Down {
    from_ms: i64,
    until_ms: i64,
    times: u64,
    stage: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<String>,
}

pub fn show(paths: &Paths, id: i64, json: bool) -> Result<()> {
    let request = GetTaskUsageRequest { id };
    let usage = call(paths, async |client| client.get_task_usage(request).await)?;
    if json {
        return print_json(&Report::new(id, usage));
    }
    write(&usage, &mut io::stdout().lock())
}

fn write(usage: &GetTaskUsageResponse, out: &mut impl Write) -> Result<()> {
    if let Some(words) = no_usage_in_words(usage) {
        writeln!(out, "{words}")?;
    } else {
        write_table(usage, out)?;
        writeln!(out)?;
        for note in usage_notes(usage) {
            writeln!(out, "{note}")?;
        }
    }
    for line in missed_usage_in_words(usage, local_time)? {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn write_table(usage: &GetTaskUsageResponse, out: &mut impl Write) -> Result<()> {
    let mut tables = Vec::with_capacity(usage.claims.len());
    for claim in &usage.claims {
        tables.push((claim_in_words(usage, claim, local_time)?, rows_of(claim)));
    }
    let heads = HEADS.map(str::to_owned);
    let total = row("Total".into(), usage.total.as_ref());
    let rows = tables.iter().flat_map(|(_, rows)| rows);
    let rows = rows.chain([&heads, &total]);
    let widths = rows.fold([0; HEADS.len()], |mut widest, row| {
        for (widest, cell) in widest.iter_mut().zip(row) {
            *widest = cell.len().max(*widest);
        }
        widest
    });
    writeln!(out, "{}", aligned(&heads, &widths))?;
    for (heading, rows) in &tables {
        writeln!(out, "{heading}")?;
        for row in rows {
            writeln!(out, "{}", aligned(row, &widths))?;
        }
    }
    writeln!(out, "{}", aligned(&total, &widths))?;
    Ok(())
}

fn aligned(row: &[String; HEADS.len()], widths: &[usize; HEADS.len()]) -> String {
    let [name, numbers @ .., models] = row;
    let [widest_name, widest_numbers @ .., _] = widths;
    let numbers = numbers.iter().zip(widest_numbers);
    let numbers: Vec<_> = numbers
        .map(|(number, width)| format!("{number:>width$}"))
        .collect();
    let line = format!("{name:widest_name$}  {}  {models}", numbers.join("  "));
    line.trim_end().to_owned()
}

fn rows_of(claim: &host::UsageOfClaim) -> Vec<[String; HEADS.len()]> {
    let mut rows = Vec::new();
    for line in &claim.lines {
        let name = usage_line_in_words(line.place(), line.change.as_deref());
        rows.push(row(format!("  {name}"), line.spent.as_ref()));
        for review in &line.reviews {
            rows.push(row(
                format!("    {}", review.skill_name),
                review.spent.as_ref(),
            ));
        }
        if let Some(rest) = &line.rest {
            let name = rest_in_words(line.more_reviews);
            rows.push(row(format!("    {name}"), Some(rest)));
        }
    }
    rows
}

fn row(name: String, spent: Option<&host::UsageSpent>) -> [String; HEADS.len()] {
    let spent = spent.cloned().unwrap_or_default();
    let models = spent.models.iter().map(model_in_words);
    let models = models.collect::<Vec<_>>().join(", ");
    let models = match spent.more_models {
        0 => models,
        more => format!("{models} and {more} more"),
    };
    [
        name,
        spent.requests.to_string(),
        spent.input_tokens.to_string(),
        spent.output_tokens.to_string(),
        spent.cache_read_tokens.to_string(),
        spent.cache_write_tokens.to_string(),
        in_dollars(spent.estimate_usd_micros),
        models,
    ]
}

impl Report {
    fn new(task_id: i64, usage: GetTaskUsageResponse) -> Self {
        Self {
            task_id,
            claims: usage.claims.into_iter().map(Claim::from).collect(),
            total: usage.total.unwrap_or_default().into(),
        }
    }
}

fn stage_of(place: host::UsagePlace) -> &'static str {
    UsagePlace::from_wire(place).map_or(UNKNOWN, UsagePlace::as_str)
}

impl From<host::UsageOfClaim> for Claim {
    fn from(claim: host::UsageOfClaim) -> Self {
        Self {
            worker: claim.worker,
            worker_id: claim.worker_id,
            brig_worker_version: claim.brig_worker_version,
            kit_hash: claim.kit_hash,
            claimed_at_ms: claim.claimed_at_ms,
            ended_at_ms: claim.ended_at_ms,
            lines: claim.lines.into_iter().map(Line::from).collect(),
            coordinator_down: claim.missed.into_iter().map(Down::from).collect(),
        }
    }
}

impl From<host::UsageLine> for Line {
    fn from(line: host::UsageLine) -> Self {
        let stage = stage_of(line.place());
        let by_skill = line.reviews.into_iter().map(|review| Review {
            skill_name: review.skill_name,
            spent: review.spent.unwrap_or_default().into(),
        });
        let reviews = line.rest.map(|rest| SelfReview {
            by_skill: by_skill.collect(),
            rest: rest.into(),
            more_reviews: line.more_reviews,
        });
        Self {
            stage,
            change: line.change,
            spent: line.spent.unwrap_or_default().into(),
            reviews,
        }
    }
}

impl From<host::UsageSpent> for Spent {
    fn from(spent: host::UsageSpent) -> Self {
        let models = spent.models.into_iter().map(|model| ModelAndEffort {
            model: model.model,
            effort: model.effort,
            requests: model.requests,
        });
        Self {
            requests: spent.requests,
            input_tokens: spent.input_tokens,
            output_tokens: spent.output_tokens,
            cache_read_tokens: spent.cache_read_tokens,
            cache_write_tokens: spent.cache_write_tokens,
            estimate_usd_micros: spent.estimate_usd_micros,
            models: models.collect(),
            more_models: spent.more_models,
        }
    }
}

impl From<host::MissedUsage> for Down {
    fn from(missed: host::MissedUsage) -> Self {
        Self {
            from_ms: missed.from_ms,
            until_ms: missed.until_ms,
            times: missed.times,
            stage: stage_of(missed.place()),
            change: missed.change,
        }
    }
}
