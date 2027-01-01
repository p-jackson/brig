use brig_proto::host::{self, GetTaskUsageResponse, UsageOfClaim, UsageOfModel};

use crate::UsagePlace;

const MICROS_IN_ONE: u64 = 1_000_000;
const UNKNOWN: &str = "unknown";
const WHOSE_FIGURES: &str = "These are the Workers' own figures. The estimate is in US dollars at list price and is not a \
     charge";
const AFTER_THE_TASK: &str =
    "Not counted: what a Worker sent once it no longer held the Task, such as its closing answer";
const OTHER_SESSIONS: &str = "Not counted: the Lead's and the Operator's own sessions";
const MAY_BE_MISSING: &str = "Usage may be missing from then, and from some time after each start, until Claude Code reached \
     the Coordinator again";

/// Why a Task has no figures to show. None when it has some.
#[must_use]
pub fn no_usage_in_words(usage: &GetTaskUsageResponse) -> Option<&'static str> {
    let has_some = usage.total.as_ref().is_some_and(|all| all.requests > 0);
    let is_held = usage.claims.iter().any(|claim| claim.ended_at_ms.is_none());
    match (usage.claims.is_empty(), has_some) {
        (true, _) => Some("No Worker has held this Task, so it has no Usage"),
        (false, true) => None,
        (false, false) if is_held => Some("No Usage has come in for this Task yet"),
        (false, false) => Some("No Usage has come in for this Task"),
    }
}

/// What the figures of a Task are and what they leave out, one sentence or two in each.
#[must_use]
pub fn usage_notes(usage: &GetTaskUsageResponse) -> Vec<&'static str> {
    let has_ended = usage.claims.iter().any(|claim| claim.ended_at_ms.is_some());
    let mut notes = vec![WHOSE_FIGURES];
    notes.extend(has_ended.then_some(AFTER_THE_TASK));
    notes.push(OTHER_SESSIONS);
    notes
}

/// Where Usage may be missing because the Coordinator was down, and then what that means. Empty when
/// it was up all the time.
pub fn missed_usage_in_words<E>(
    usage: &GetTaskUsageResponse,
    time: impl Fn(i64) -> Result<String, E>,
) -> Result<Vec<String>, E> {
    let mut lines = Vec::new();
    for claim in &usage.claims {
        for missed in &claim.missed {
            let times = match missed.times {
                1 => String::new(),
                times => format!(" {times} times"),
            };
            lines.push(format!(
                "The Coordinator was down{times} between {} and {}, in {} of Worker {}",
                time(missed.from_ms)?,
                time(missed.until_ms)?,
                usage_line_in_words(missed.place(), missed.change.as_deref()),
                worker_in_words(usage, claim)
            ));
        }
    }
    if !lines.is_empty() {
        lines.push(MAY_BE_MISSING.into());
    }
    Ok(lines)
}

/// Which Worker held the Task under a Claim, and when.
pub fn claim_in_words<E>(
    usage: &GetTaskUsageResponse,
    claim: &UsageOfClaim,
    time: impl Fn(i64) -> Result<String, E>,
) -> Result<String, E> {
    let worker = worker_in_words(usage, claim);
    let from = time(claim.claimed_at_ms)?;
    Ok(match claim.ended_at_ms {
        None => format!("Worker {worker}, from {from} and still at it"),
        Some(ended_at) => format!("Worker {worker}, from {from} to {}", time(ended_at)?),
    })
}

fn worker_in_words(usage: &GetTaskUsageResponse, claim: &UsageOfClaim) -> String {
    let UsageOfClaim {
        worker, worker_id, ..
    } = claim;
    let is_another =
        |other: &UsageOfClaim| other.worker == *worker && other.worker_id != *worker_id;
    if usage.claims.iter().any(is_another) {
        format!("{worker} (id {worker_id})")
    } else {
        worker.clone()
    }
}

/// A Stage or a bucket as the Operator reads it.
#[must_use]
pub const fn usage_place_in_words(place: host::UsagePlace) -> &'static str {
    match UsagePlace::from_wire(place) {
        None => UNKNOWN,
        Some(UsagePlace::WaitingForOperator) => "waiting for the Operator",
        Some(UsagePlace::NoMoveFollowed) => "no Move followed",
        Some(UsagePlace::NoTaskHeld) => "no Task held",
        Some(stage) => stage.as_str(),
    }
}

/// The name of a line: its Stage or bucket, and its Change when it has one.
#[must_use]
pub fn usage_line_in_words(place: host::UsagePlace, change: Option<&str>) -> String {
    let place = usage_place_in_words(place);
    change.map_or_else(|| place.to_owned(), |change| format!("{place} {change}"))
}

/// The name of the line below the reviews of a Self-review, with how many reviews it holds that are
/// not named. No review can be called so, because the name of one has no space.
#[must_use]
pub fn rest_in_words(more_reviews: u64) -> String {
    match more_reviews {
        0 => "the rest".to_owned(),
        1 => "the rest, with 1 more review".to_owned(),
        more => format!("the rest, with {more} more reviews"),
    }
}

/// A model with the effort level it ran at.
#[must_use]
pub fn model_in_words(model: &UsageOfModel) -> String {
    match &model.effort {
        None => model.model.clone(),
        Some(effort) => format!("{} {effort}", model.model),
    }
}

/// Millionths of a US dollar as dollars, with every decimal, so that what is shown adds up.
#[must_use]
pub fn in_dollars(micros: u64) -> String {
    format!("{}.{:06}", micros / MICROS_IN_ONE, micros % MICROS_IN_ONE)
}

#[cfg(test)]
mod tests {
    use std::num::TryFromIntError;

    use brig_proto::host::{MissedUsage, UsageSpent};

    use super::*;

    fn claim(worker: &str, worker_id: i64, ended_at_ms: Option<i64>) -> UsageOfClaim {
        UsageOfClaim {
            worker: worker.into(),
            worker_id,
            claimed_at_ms: 1,
            ended_at_ms,
            ..Default::default()
        }
    }

    fn usage(claims: Vec<UsageOfClaim>, requests: u64) -> GetTaskUsageResponse {
        let total = UsageSpent {
            requests,
            ..Default::default()
        };
        GetTaskUsageResponse {
            claims,
            total: Some(total),
        }
    }

    fn time(at_ms: i64) -> Result<String, TryFromIntError> {
        Ok(format!("#{}", u8::try_from(at_ms)?))
    }

    #[test]
    fn a_task_with_no_figures_says_why() {
        let (held, ended) = (claim("ada", 1, None), claim("ada", 1, Some(2)));
        for (claims, requests, expected) in [
            (
                vec![],
                0,
                Some("No Worker has held this Task, so it has no Usage"),
            ),
            (
                vec![ended.clone()],
                0,
                Some("No Usage has come in for this Task"),
            ),
            (
                vec![ended.clone(), held.clone()],
                0,
                Some("No Usage has come in for this Task yet"),
            ),
            (vec![held], 1, None),
            (vec![ended], 1, None),
        ] {
            assert_eq!(no_usage_in_words(&usage(claims, requests)), expected);
        }
    }

    #[test]
    fn what_came_after_the_task_is_named_only_once_a_claim_has_ended() {
        let held = usage(vec![claim("ada", 1, None)], 1);
        assert_eq!(usage_notes(&held), [WHOSE_FIGURES, OTHER_SESSIONS]);
        let ended = usage(vec![claim("ada", 1, Some(2)), claim("ada", 1, None)], 1);
        let all = [WHOSE_FIGURES, AFTER_THE_TASK, OTHER_SESSIONS];
        assert_eq!(usage_notes(&ended), all);
    }

    #[test]
    fn workers_of_one_name_are_told_apart_and_one_that_came_back_is_not() {
        let twice = [claim("ada", 1, Some(2)), claim("ada", 1, None)];
        let of = |usage: &GetTaskUsageResponse| {
            let claims = usage.claims.iter();
            let claims = claims.map(|claim| claim_in_words(usage, claim, time).unwrap());
            claims.collect::<Vec<_>>()
        };
        let expected = [
            "Worker ada, from #1 to #2",
            "Worker ada, from #1 and still at it",
        ];
        assert_eq!(of(&usage(twice.into(), 1)), expected);
        let others = [
            claim("ada", 1, Some(2)),
            claim("grace", 2, Some(3)),
            claim("ada", 3, None),
        ];
        let expected = [
            "Worker ada (id 1), from #1 to #2",
            "Worker grace, from #1 to #3",
            "Worker ada (id 3), from #1 and still at it",
        ];
        assert_eq!(of(&usage(others.into(), 1)), expected);
    }

    #[test]
    fn a_downtime_says_when_and_in_what() {
        let missed = |times, place: UsagePlace, change: Option<&str>| MissedUsage {
            from_ms: 3,
            until_ms: 4,
            times,
            place: host::UsagePlace::from(place).into(),
            change: change.map(Into::into),
        };
        let held = UsageOfClaim {
            missed: vec![
                missed(1, UsagePlace::SelfReview, Some("api")),
                missed(2, UsagePlace::WaitingForOperator, None),
            ],
            ..claim("ada", 1, None)
        };
        let expected = [
            "The Coordinator was down between #3 and #4, in self-review api of Worker ada",
            "The Coordinator was down 2 times between #3 and #4, in waiting for the Operator of \
             Worker ada",
            MAY_BE_MISSING,
        ];
        let words = missed_usage_in_words(&usage(vec![held], 0), time);
        assert_eq!(words.unwrap(), expected);
        let words = missed_usage_in_words(&usage(vec![claim("ada", 1, None)], 1), time);
        assert_eq!(words.unwrap(), <[String; 0]>::default());
    }
}
