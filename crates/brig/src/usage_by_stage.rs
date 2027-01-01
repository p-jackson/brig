use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_domain::UsagePlace;
use brig_proto::host::{self, GetTaskUsageRequest, GetTaskUsageResponse};
use serde::Serialize;

use crate::client::call;
use crate::output::{local_time, print_json};
use crate::task::UNKNOWN;
use crate::usage::in_dollars;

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
    let report = Report::new(id, usage);
    if json {
        return print_json(&report);
    }
    report.write(&mut io::stdout().lock())
}

impl Report {
    fn new(task_id: i64, usage: GetTaskUsageResponse) -> Self {
        Self {
            task_id,
            claims: usage.claims.into_iter().map(Claim::from).collect(),
            total: usage.total.unwrap_or_default().into(),
        }
    }

    fn write(&self, out: &mut impl Write) -> Result<()> {
        if self.claims.is_empty() {
            writeln!(out, "No Worker has held this Task, so it has no Usage")?;
            return Ok(());
        }
        if self.total.requests == 0 {
            writeln!(out, "No Usage has come in for this Task")?;
        } else {
            self.write_table(out)?;
        }
        for claim in &self.claims {
            for down in &claim.coordinator_down {
                let times = match down.times {
                    1 => String::new(),
                    times => format!(" {times} times"),
                };
                writeln!(
                    out,
                    "The Coordinator was down{times} between {} and {}, in {} of Worker {}",
                    local_time(down.from_ms)?,
                    local_time(down.until_ms)?,
                    in_words(down.stage, down.change.as_deref()),
                    self.name_of(claim)
                )?;
            }
        }
        if self
            .claims
            .iter()
            .any(|claim| !claim.coordinator_down.is_empty())
        {
            writeln!(
                out,
                "Usage may be missing from then, and from some time after each start, until Claude \
                 Code reached the Coordinator again"
            )?;
        }
        Ok(())
    }

    fn name_of(&self, claim: &Claim) -> String {
        let Claim {
            worker, worker_id, ..
        } = claim;
        let is_another = |other: &Claim| other.worker == *worker && other.worker_id != *worker_id;
        if self.claims.iter().any(is_another) {
            return format!("{worker} (id {worker_id})");
        }
        worker.clone()
    }

    fn write_table(&self, out: &mut impl Write) -> Result<()> {
        let mut tables = Vec::with_capacity(self.claims.len());
        for claim in &self.claims {
            tables.push((claim.heading(&self.name_of(claim))?, claim.rows()));
        }
        let heads = HEADS.map(str::to_owned);
        let total = self.total.row("Total".into());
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
        writeln!(
            out,
            "\nThese are the Workers' own figures. The estimate is in US dollars at list price and \
             is not a charge"
        )?;
        if self.claims.iter().any(|claim| claim.ended_at_ms.is_some()) {
            writeln!(
                out,
                "Not counted: what a Worker sent once it no longer held the Task, such as its closing \
                 answer"
            )?;
        }
        Ok(())
    }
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

fn in_words(stage: &str, change: Option<&str>) -> String {
    let stage = match stage {
        "waiting-for-operator" => "waiting for the Operator",
        "no-move-followed" => "no Move followed",
        stage => stage,
    };
    change.map_or_else(|| stage.to_owned(), |change| format!("{stage} {change}"))
}

impl Claim {
    fn heading(&self, name: &str) -> Result<String> {
        let claimed_at = local_time(self.claimed_at_ms)?;
        let until = match self.ended_at_ms {
            None => "and still at it".to_owned(),
            Some(ended_at) => format!("to {}", local_time(ended_at)?),
        };
        Ok(format!("Worker {name}, from {claimed_at} {until}"))
    }

    fn rows(&self) -> Vec<[String; HEADS.len()]> {
        let mut rows = Vec::new();
        for line in &self.lines {
            let name = in_words(line.stage, line.change.as_deref());
            rows.push(line.spent.row(format!("  {name}")));
            let Some(reviews) = &line.reviews else {
                continue;
            };
            for Review { skill_name, spent } in &reviews.by_skill {
                rows.push(spent.row(format!("    {skill_name}")));
            }
            let more = match reviews.more_reviews {
                0 => String::new(),
                1 => ", with 1 more review".to_owned(),
                more => format!(", with {more} more reviews"),
            };
            rows.push(reviews.rest.row(format!("    the rest{more}")));
        }
        rows
    }
}

impl Spent {
    fn row(&self, name: String) -> [String; HEADS.len()] {
        let models = self.models.iter().map(|model| match &model.effort {
            None => model.model.clone(),
            Some(effort) => format!("{} {effort}", model.model),
        });
        let models = models.collect::<Vec<_>>().join(", ");
        let models = match self.more_models {
            0 => models,
            more => format!("{models} and {more} more"),
        };
        [
            name,
            self.requests.to_string(),
            self.input_tokens.to_string(),
            self.output_tokens.to_string(),
            self.cache_read_tokens.to_string(),
            self.cache_write_tokens.to_string(),
            in_dollars(self.estimate_usd_micros),
            models,
        ]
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
