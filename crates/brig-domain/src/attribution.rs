use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ops::AddAssign;
use std::time::Duration;

use brig_proto::host;
use jiff::Timestamp;

use crate::words::words;
use crate::{ChangeKey, ClaimId, Move, TaskId, UsageRow};

const MILLISECOND: Duration = Duration::from_millis(1);
const OWN_SKILL: &str = "brig-work";
const MOST_NAMED: usize = 20;
const MOST_NAMED_IN_ALL: usize = 10_000;

/// What the Usage of a request went on: a Stage, or one of the three buckets beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UsagePlace {
    /// Planning.
    Plan,
    /// Building a Change.
    Implement,
    /// Running the repository's checks on a Change.
    Checks,
    /// Reviewing a Change.
    SelfReview,
    /// Recommending what to do with the Changes.
    Verdict,
    /// Opening the pull requests.
    Open,
    /// Everything between a report Task's plan and its report.
    Report,
    /// The time between a Verdict to review first and the Operator's Decision.
    WaitingForOperator,
    /// The time after the last Move of a Claim.
    NoMoveFollowed,
    /// The time when the Worker held no Task.
    NoTaskHeld,
}

words!(host UsagePlace {
    Plan = "plan",
    Implement = "implement",
    Checks = "checks",
    SelfReview = "self-review",
    Verdict = "verdict",
    Open = "open",
    Report = "report",
    WaitingForOperator = "waiting-for-operator",
    NoMoveFollowed = "no-move-followed",
    NoTaskHeld = "no-task-held",
});

impl From<Move> for UsagePlace {
    fn from(ended_by: Move) -> Self {
        match ended_by {
            Move::Plan => Self::Plan,
            Move::Report => Self::Report,
            Move::Implement => Self::Implement,
            Move::Checks => Self::Checks,
            Move::SelfReview => Self::SelfReview,
            Move::Verdict => Self::Verdict,
            Move::Opened => Self::Open,
        }
    }
}

/// What the Usage of a request went on, with the Change and the round of the Move that says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpentOn {
    /// The Stage or the bucket.
    pub place: UsagePlace,
    /// The Change the Move is about. None when it is about the whole Task, and for a bucket.
    pub change: Option<ChangeKey>,
    /// The round the Move counts in. Only checks and Self-review have one.
    pub round: Option<u32>,
}

impl SpentOn {
    /// A bucket, which has neither a Change nor a round.
    #[must_use]
    pub const fn bucket(place: UsagePlace) -> Self {
        Self {
            place,
            change: None,
            round: None,
        }
    }

    fn is_line_of(&self, other: &Self) -> bool {
        self.place == other.place && self.change == other.change
    }
}

/// An accepted Move, as far as it ties requests to a Stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedMove {
    /// Which Move it was.
    pub kind: Move,
    /// The Change it was about.
    pub change: Option<ChangeKey>,
    /// The round it counted in.
    pub round: Option<u32>,
    /// When it was accepted.
    pub accepted_at: Timestamp,
    /// Whether it was a Verdict that asked for the Operator's review.
    pub asks_for_review: bool,
    /// When the Operator answered it. None while there is no Decision.
    pub decided_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Span {
    until: Timestamp,
    spent_on: SpentOn,
}

/// A Claim as the requests made under it see it: one stretch of time for each Move, one for each
/// wait for the Operator, and the rest. What counts is when a request began, because that is before
/// every call it made. One that began in the same millisecond as what ends a stretch is after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimInTime {
    /// The Claim.
    pub id: ClaimId,
    /// The Task it is on.
    pub task: TaskId,
    /// When the Worker took the Task.
    pub claimed_at: Timestamp,
    /// When it ended, however it did. None while the Worker holds the Task.
    pub ended_at: Option<Timestamp>,
    spans: Vec<Span>,
    rest: UsagePlace,
}

impl ClaimInTime {
    /// A Claim with no Move.
    #[must_use]
    pub const fn new(
        id: ClaimId,
        task: TaskId,
        claimed_at: Timestamp,
        ended_at: Option<Timestamp>,
    ) -> Self {
        Self {
            id,
            task,
            claimed_at,
            ended_at,
            spans: Vec::new(),
            rest: UsagePlace::NoMoveFollowed,
        }
    }

    /// The same Claim with its Moves, in the order they were accepted.
    #[must_use]
    pub fn with_moves(mut self, moves: impl IntoIterator<Item = AcceptedMove>) -> Self {
        let waiting = UsagePlace::WaitingForOperator;
        self.spans.clear();
        self.rest = UsagePlace::NoMoveFollowed;
        for made in moves {
            self.spans.push(Span {
                until: made.accepted_at,
                spent_on: SpentOn {
                    place: made.kind.into(),
                    change: made.change,
                    round: made.round,
                },
            });
            self.rest = UsagePlace::NoMoveFollowed;
            match made.decided_at {
                _ if !made.asks_for_review => {}
                None => self.rest = waiting,
                Some(until) => self.spans.push(Span {
                    until,
                    spent_on: SpentOn::bucket(waiting),
                }),
            }
        }
        self.spans.sort_by_key(|span| span.until);
        self
    }

    /// What a request that began at this time, when the Worker held the Task, went on.
    #[must_use]
    pub fn spent_on(&self, at: Timestamp) -> SpentOn {
        let span = self.spans.get(self.ended_before(at));
        span.map_or_else(|| SpentOn::bucket(self.rest), |span| span.spent_on.clone())
    }

    fn ended_before(&self, at: Timestamp) -> usize {
        self.spans.partition_point(|span| span.until <= at)
    }

    fn is_held_at(&self, at: Timestamp) -> bool {
        self.claimed_at <= at && self.ended_at.is_none_or(|ended_at| at < ended_at)
    }

    /// The times when the Coordinator was down under this Claim, by what their Usage would have gone
    /// on and in the order of the first of each. They are given in the order they were in. The
    /// Coordinator accepts nothing while it is down, so each is all in one Stage or bucket, and it
    /// was still up when the one before ended.
    #[must_use]
    pub fn missed(&self, downtimes: &[Downtime]) -> Vec<MissedUsage> {
        let mut all: Vec<MissedUsage> = Vec::new();
        for missed in downtimes.iter().filter_map(|down| self.missed_in(down)) {
            match all
                .iter_mut()
                .find(|it| it.spent_on.is_line_of(&missed.spent_on))
            {
                None => all.push(missed),
                Some(it) => {
                    it.times += 1;
                    it.from = it.from.min(missed.from);
                    it.until = it.until.max(missed.until);
                }
            }
        }
        all
    }

    fn missed_in(&self, down: &Downtime) -> Option<MissedUsage> {
        let last = down.until - MILLISECOND;
        if !self.is_held_at(last) {
            return None;
        }
        let before = self.ended_before(last).checked_sub(1);
        let began_at = before
            .and_then(|last| self.spans.get(last))
            .map_or(self.claimed_at, |span| span.until.max(self.claimed_at));
        Some(MissedUsage {
            from: down.from.max(began_at),
            until: down.until,
            times: 1,
            spent_on: self.spent_on(last),
        })
    }
}

/// Everything one Worker ever claimed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaimsOfWorker(Vec<(ClaimInTime, Timestamp)>);

impl ClaimsOfWorker {
    /// Takes the Claims in any order.
    #[must_use]
    pub fn new(mut claims: Vec<ClaimInTime>) -> Self {
        claims.sort_by_key(|claim| (claim.claimed_at, claim.id.0));
        let mut latest_end = Timestamp::MIN;
        let claims = claims.into_iter().map(|claim| {
            latest_end = latest_end.max(claim.ended_at.unwrap_or(Timestamp::MAX));
            (claim, latest_end)
        });
        Self(claims.collect())
    }

    /// The Claim the Worker held at this time: of those that had not ended, the last it had taken.
    /// There is more than one only after the host's clock was set back.
    #[must_use]
    pub fn held_at(&self, at: Timestamp) -> Option<&ClaimInTime> {
        let taken = self.0.partition_point(|(claim, _)| claim.claimed_at <= at);
        let taken = self.0.get(..taken)?.iter().rev();
        let mut may_hold = taken.take_while(|&&(_, latest_end)| at < latest_end);
        may_hold
            .find(|(claim, _)| claim.is_held_at(at))
            .map(|(claim, _)| claim)
    }
}

/// A time when the Coordinator was not running, or not known to have been.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Downtime {
    /// When it was last known to run.
    pub from: Timestamp,
    /// When it started again.
    pub until: Timestamp,
}

/// One run of the Coordinator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoordinatorRun {
    /// When it started.
    pub started_at: Timestamp,
    /// When it last said that it was alive.
    pub last_alive_at: Timestamp,
}

impl Downtime {
    /// The times between these runs, which are in the order they started in.
    #[must_use]
    pub fn between(runs: &[CoordinatorRun]) -> Vec<Self> {
        let pairs = runs.iter().zip(runs.iter().skip(1));
        let gaps = pairs.map(|(before, after)| Self {
            from: before.last_alive_at,
            until: after.started_at,
        });
        gaps.filter(|down| down.from < down.until).collect()
    }
}

/// The times inside a Stage or a bucket when the Coordinator was down, so that Usage may be missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissedUsage {
    /// The earliest the first can have begun.
    pub from: Timestamp,
    /// When the Coordinator started again after the last. Claude Code takes a while longer to reach
    /// it again.
    pub until: Timestamp,
    /// How many there were.
    pub times: u64,
    /// What the Usage would have gone on.
    pub spent_on: SpentOn,
}

/// A model with the effort level it ran at. None when the request had none.
pub type ModelAndEffort = (String, Option<String>);

/// What some requests add up to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spent {
    /// How many there were.
    pub requests: u64,
    /// The input tokens that no cache held.
    pub input_tokens: u64,
    /// The output tokens.
    pub output_tokens: u64,
    /// The input tokens read from the cache.
    pub cache_read_tokens: u64,
    /// The input tokens written to the cache.
    pub cache_write_tokens: u64,
    /// What they would have cost at list price, in millionths of a US dollar.
    pub estimate_usd_micros: u64,
    /// How many requests each model made at each effort level.
    pub models: BTreeMap<ModelAndEffort, u64>,
}

impl Spent {
    fn add(&mut self, row: UsageRow) {
        self.requests += 1;
        self.input_tokens += u64::from(row.input_tokens);
        self.output_tokens += u64::from(row.output_tokens);
        self.cache_read_tokens += u64::from(row.cache_read_tokens);
        self.cache_write_tokens += u64::from(row.cache_write_tokens);
        self.estimate_usd_micros += u64::from(row.estimate_usd_micros);
        *self.models.entry((row.model, row.effort)).or_default() += 1;
    }

    /// At most this many of the models that ran, those of the most requests first, and how many more
    /// there were.
    #[must_use]
    pub fn most_used_models(&self, most: usize) -> (Vec<(&ModelAndEffort, u64)>, usize) {
        let mut models: Vec<_> = self
            .models
            .iter()
            .map(|(name, &count)| (name, count))
            .collect();
        models.sort_by_key(|&(_, requests)| Reverse(requests));
        let more = models.len().saturating_sub(most);
        models.truncate(most);
        (models, more)
    }

    /// The same as it is sent, with at most this many models.
    #[must_use]
    pub fn to_proto(&self, most: usize) -> host::UsageSpent {
        let (models, more_models) = self.most_used_models(most);
        let models = models.into_iter();
        host::UsageSpent {
            requests: self.requests,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            estimate_usd_micros: self.estimate_usd_micros,
            models: models
                .map(|((model, effort), requests)| host::UsageOfModel {
                    model: model.clone(),
                    effort: effort.clone(),
                    requests,
                })
                .collect(),
            more_models: more_models as u64,
        }
    }
}

impl AddAssign<&Self> for Spent {
    fn add_assign(&mut self, other: &Self) {
        self.requests += other.requests;
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
        self.estimate_usd_micros += other.estimate_usd_micros;
        for (model, requests) in &other.models {
            *self.models.entry(model.clone()).or_default() += requests;
        }
    }
}

impl<'a> FromIterator<&'a Spent> for Spent {
    fn from_iter<I: IntoIterator<Item = &'a Spent>>(parts: I) -> Self {
        let mut all = Self::default();
        for part in parts {
            all += part;
        }
        all
    }
}

/// The Usage of one Stage of a Claim on one Change, over all its rounds, or of a bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageLine {
    /// The Stage or the bucket.
    pub place: UsagePlace,
    /// The Change. None for a Stage about the whole Task, and for a bucket.
    pub change: Option<ChangeKey>,
    outside_reviews: Spent,
    reviews: BTreeMap<String, Spent>,
}

/// The reviews of a Self-review, and what it took beside them. They add up to its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewsInUsage<'a> {
    /// What each review took, by the name of its skill and in the order of the names.
    pub reviews: Vec<(&'a str, &'a Spent)>,
    /// How many more there were. What they took is in `rest`.
    pub more: usize,
    /// Everything else: starting the reviews, waiting for them and acting on them.
    pub rest: Spent,
}

impl UsageLine {
    fn new(place: UsagePlace, change: Option<ChangeKey>) -> Self {
        Self {
            place,
            change,
            outside_reviews: Spent::default(),
            reviews: BTreeMap::new(),
        }
    }

    fn add(&mut self, mut row: UsageRow) {
        let skill = row.skill_name.take();
        let is_review = |skill: &String| self.place == UsagePlace::SelfReview && skill != OWN_SKILL;
        match skill.filter(is_review) {
            Some(skill) => self.reviews.entry(skill).or_default().add(row),
            None => self.outside_reviews.add(row),
        }
    }

    /// All of it.
    #[must_use]
    pub fn spent(&self) -> Spent {
        let parts = self.reviews.values();
        parts.chain([&self.outside_reviews]).collect()
    }

    /// Its reviews, of which at most this many are named: those of the most requests. None when no
    /// request in it was a review's.
    #[must_use]
    pub fn reviews(&self, most: usize) -> Option<ReviewsInUsage<'_>> {
        if self.reviews.is_empty() {
            return None;
        }
        let mut reviews: Vec<_> = self
            .reviews
            .iter()
            .map(|(name, it)| (&**name, it))
            .collect();
        reviews.sort_by_key(|(_, spent)| Reverse(spent.requests));
        let more = reviews.split_off(reviews.len().min(most));
        reviews.sort_by_key(|&(name, _)| name);
        let rest = more.iter().map(|&(_, spent)| spent);
        Some(ReviewsInUsage {
            reviews,
            more: more.len(),
            rest: rest.chain([&self.outside_reviews]).collect(),
        })
    }

    /// The same as it is sent, with at most this many reviews, and at most as many models for it, for
    /// each of them and for the rest.
    #[must_use]
    pub fn to_proto(&self, most: usize) -> host::UsageLine {
        let reviews = self.reviews(most);
        let more = reviews.as_ref().map_or(0, |reviews| reviews.more);
        host::UsageLine {
            place: host::UsagePlace::from(self.place).into(),
            change: self.change.as_ref().map(ToString::to_string),
            spent: Some(self.spent().to_proto(most)),
            rest: reviews.as_ref().map(|reviews| reviews.rest.to_proto(most)),
            reviews: reviews
                .into_iter()
                .flat_map(|reviews| reviews.reviews)
                .map(|(skill_name, spent)| host::UsageOfReview {
                    skill_name: skill_name.into(),
                    spent: Some(spent.to_proto(most)),
                })
                .collect(),
            more_reviews: more as u64,
        }
    }

    fn most_names(&self, most: usize) -> usize {
        let reviews = self.reviews.values();
        let models = reviews.clone().chain([&self.outside_reviews]);
        let models: usize = models.map(|spent| spent.models.len()).sum();
        let of_sum = models.min(most);
        if self.reviews.is_empty() {
            return of_sum;
        }
        let mut names: Vec<_> = reviews
            .map(|spent| 1 + spent.models.len().min(most))
            .collect();
        names.sort_unstable_by_key(|&names| Reverse(names));
        2 * of_sum + names.iter().take(most).sum::<usize>()
    }
}

/// How many reviews and models each sum of these lines can name, so that an answer that holds them
/// all stays short: 20, or fewer when that would be more than 10,000 names in all. A Worker chooses
/// both kinds of name, and can use a new one for every request.
#[must_use]
pub fn most_to_name<'a>(lines: &(impl Iterator<Item = &'a UsageLine> + Clone)) -> usize {
    let is_short = |&most: &usize| {
        let names = lines.clone().map(|line| line.most_names(most));
        names.sum::<usize>() <= MOST_NAMED_IN_ALL
    };
    (0..=MOST_NAMED).rev().find(is_short).unwrap_or_default()
}

/// The Usage of one Claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageOfClaim {
    claim: ClaimInTime,
    lines: Vec<UsageLine>,
}

impl UsageOfClaim {
    /// That of a Claim before any request is added.
    #[must_use]
    pub fn of(claim: ClaimInTime) -> Self {
        let mut lines: Vec<UsageLine> = Vec::new();
        for Span { spent_on, .. } in &claim.spans {
            let is_it =
                |line: &UsageLine| line.place == spent_on.place && line.change == spent_on.change;
            if spent_on.place != UsagePlace::WaitingForOperator && !lines.iter().any(is_it) {
                lines.push(UsageLine::new(spent_on.place, spent_on.change.clone()));
            }
        }
        lines.sort_by_key(|line| line.place);
        for bucket in [UsagePlace::WaitingForOperator, UsagePlace::NoMoveFollowed] {
            lines.push(UsageLine::new(bucket, None));
        }
        Self { claim, lines }
    }

    /// Adds a request made while the Worker held the Task under this Claim.
    pub fn add(&mut self, row: UsageRow) {
        let SpentOn { place, change, .. } = self.claim.spent_on(row.began_at());
        let mut lines = self.lines.iter_mut();
        if let Some(line) = lines.find(|line| line.place == place && line.change == change) {
            line.add(row);
        }
    }

    /// The Claim.
    #[must_use]
    pub const fn claim(&self) -> &ClaimInTime {
        &self.claim
    }

    /// A line for each Stage that ended and its Change, also when no request was made in it. The
    /// Stages are in the order of the work, and the Changes of one in the order they came to it.
    /// The two buckets a Task can have are last.
    #[must_use]
    pub fn lines(&self) -> &[UsageLine] {
        &self.lines
    }
}

impl From<MissedUsage> for host::MissedUsage {
    fn from(missed: MissedUsage) -> Self {
        Self {
            from_ms: missed.from.as_millisecond(),
            until_ms: missed.until.as_millisecond(),
            times: missed.times,
            place: host::UsagePlace::from(missed.spent_on.place).into(),
            change: missed.spent_on.change.map(|key| key.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::option;
    use proptest::prelude::*;
    use proptest::sample::select;

    use super::*;

    const ALL_MOVES: [Move; 7] = [
        Move::Plan,
        Move::Report,
        Move::Implement,
        Move::Checks,
        Move::SelfReview,
        Move::Verdict,
        Move::Opened,
    ];

    fn at(millisecond: i64) -> Timestamp {
        Timestamp::from_millisecond(millisecond).unwrap()
    }

    fn accepted(kind: Move, change: &str, millisecond: i64) -> AcceptedMove {
        let change = (!change.is_empty()).then(|| change.to_owned().try_into().unwrap());
        AcceptedMove {
            kind,
            change,
            round: None,
            accepted_at: at(millisecond),
            asks_for_review: false,
            decided_at: None,
        }
    }

    fn asked(millisecond: i64, decided_at: Option<i64>) -> AcceptedMove {
        AcceptedMove {
            asks_for_review: true,
            decided_at: decided_at.map(at),
            ..accepted(Move::Verdict, "", millisecond)
        }
    }

    fn claim(id: i64, claimed_at: i64, ended_at: Option<i64>) -> ClaimInTime {
        ClaimInTime::new(
            ClaimId(id),
            TaskId(10 + id),
            at(claimed_at),
            ended_at.map(at),
        )
    }

    fn words(claim: &ClaimInTime, millisecond: i64) -> String {
        let SpentOn { place, change, .. } = claim.spent_on(at(millisecond));
        let change = change.map_or(String::new(), |change| format!(" {change}"));
        format!("{}{change}", place.as_str())
    }

    fn check(claim: &ClaimInTime, expected: &[(i64, &str)]) {
        for &(millisecond, expected) in expected {
            assert_eq!(words(claim, millisecond), expected, "at {millisecond}");
        }
    }

    fn row(millisecond: i64, skill: Option<&str>) -> UsageRow {
        let number = u32::try_from(millisecond).unwrap();
        UsageRow {
            requested_at: at(millisecond),
            session_id: "session".into(),
            request_id: millisecond.to_string(),
            model: format!("model-{}", millisecond % 3),
            effort: (millisecond % 2 == 0).then(|| "low".into()),
            speed: "normal".into(),
            source: "repl_main_thread".into(),
            skill_name: skill.map(Into::into),
            agent_name: None,
            input_tokens: number,
            output_tokens: 2 * number,
            cache_read_tokens: 100_000_000,
            cache_write_tokens: 3 * number,
            duration_ms: 0,
            estimate_usd_micros: 1_000_000_000 - number,
        }
    }

    #[test]
    fn a_request_belongs_to_the_move_that_next_follows_it() {
        let built = |round, millisecond| AcceptedMove {
            round: Some(round),
            ..accepted(Move::Checks, "api", millisecond)
        };
        let claim = claim(1, 0, Some(90)).with_moves([
            accepted(Move::Plan, "", 10),
            accepted(Move::Implement, "api", 20),
            built(1, 30),
            accepted(Move::Implement, "api", 40),
            built(2, 50),
            accepted(Move::SelfReview, "api", 60),
            accepted(Move::Verdict, "", 70),
            accepted(Move::Opened, "", 90),
        ]);
        let expected = [
            (0, "plan"),
            (9, "plan"),
            (10, "implement api"),
            (19, "implement api"),
            (20, "checks api"),
            (30, "implement api"),
            (40, "checks api"),
            (50, "self-review api"),
            (60, "verdict"),
            (69, "verdict"),
            (70, "open"),
            (89, "open"),
        ];
        check(&claim, &expected);
        assert_eq!(claim.spent_on(at(29)).round, Some(1));
        assert_eq!(claim.spent_on(at(30)).round, None);
        assert_eq!(claim.spent_on(at(49)).round, Some(2));
    }

    #[test]
    fn what_follows_the_last_move_of_a_claim_has_no_move() {
        for ended_at in [None, Some(50)] {
            let held = claim(1, 0, ended_at);
            check(&held, &[(0, "no-move-followed"), (49, "no-move-followed")]);
            let planned = held.with_moves([accepted(Move::Plan, "", 10)]);
            check(&planned, &[(9, "plan"), (10, "no-move-followed")]);
            let to_open = planned.with_moves([accepted(Move::Verdict, "", 10)]);
            check(&to_open, &[(9, "verdict"), (10, "no-move-followed")]);
        }
    }

    #[test]
    fn a_report_takes_everything_after_its_plan() {
        let moves = [accepted(Move::Plan, "", 10), accepted(Move::Report, "", 50)];
        let claim = claim(1, 0, Some(50)).with_moves(moves);
        check(&claim, &[(9, "plan"), (10, "report"), (49, "report")]);
    }

    #[test]
    fn a_verdict_to_review_first_waits_until_its_decision() {
        let waits = claim(1, 0, None).with_moves([asked(10, None)]);
        let waiting = "waiting-for-operator";
        check(&waits, &[(9, "verdict"), (10, waiting), (99, waiting)]);
        let released = claim(1, 0, Some(30)).with_moves([asked(10, None)]);
        check(&released, &[(29, waiting)]);
        let rejected = claim(1, 0, Some(30)).with_moves([asked(10, Some(30))]);
        check(&rejected, &[(10, waiting), (29, waiting)]);
        let answered = claim(1, 0, None).with_moves([asked(10, Some(20))]);
        check(&answered, &[(19, waiting), (20, "no-move-followed")]);
        let approved = [asked(10, Some(20)), accepted(Move::Opened, "", 30)];
        let approved = claim(1, 0, Some(30)).with_moves(approved);
        check(&approved, &[(19, waiting), (20, "open"), (29, "open")]);
    }

    #[test]
    fn what_follows_a_send_back_or_a_dropped_approval_goes_to_the_next_move() {
        let waiting = "waiting-for-operator";
        let claim = claim(1, 0, Some(80)).with_moves([
            asked(10, Some(20)),
            accepted(Move::Implement, "api", 30),
            asked(40, Some(50)),
            accepted(Move::Plan, "", 60),
            asked(65, Some(70)),
            accepted(Move::Opened, "", 80),
        ]);
        let expected = [
            (19, waiting),
            (20, "implement api"),
            (30, "verdict"),
            (40, waiting),
            (50, "plan"),
            (60, "verdict"),
            (65, waiting),
            (70, "open"),
        ];
        check(&claim, &expected);
    }

    #[test]
    fn a_worker_holds_a_task_from_when_it_was_taken_until_the_claim_ended() {
        let claims = ClaimsOfWorker::new(vec![
            claim(3, 30, None),
            claim(1, 10, Some(20)),
            claim(2, 20, Some(25)),
        ]);
        let held = |millisecond| claims.held_at(at(millisecond)).map(|claim| claim.id.0);
        let expected = [
            (0, None),
            (9, None),
            (10, Some(1)),
            (19, Some(1)),
            (20, Some(2)),
            (24, Some(2)),
            (25, None),
            (29, None),
            (30, Some(3)),
            (99, Some(3)),
        ];
        for (millisecond, expected) in expected {
            assert_eq!(held(millisecond), expected, "at {millisecond}");
        }
        assert_eq!(ClaimsOfWorker::default().held_at(at(5)), None);
    }

    #[test]
    fn a_host_clock_that_was_set_back_spoils_only_the_claim_it_was_wrong_for() {
        let claims = ClaimsOfWorker::new(vec![
            claim(1, 900, Some(20)),
            claim(2, 30, Some(40)),
            claim(3, 50, None),
        ]);
        let held = |millisecond| claims.held_at(at(millisecond)).map(|claim| claim.id.0);
        assert_eq!(held(35), Some(2));
        assert_eq!(held(45), None);
        assert_eq!(held(55), Some(3));
        assert_eq!(held(950), Some(3));
        let open = ClaimsOfWorker::new(vec![claim(1, 900, Some(950)), claim(2, 30, None)]);
        let held = |millisecond| open.held_at(at(millisecond)).map(|claim| claim.id.0);
        assert_eq!(
            [held(899), held(900), held(950)],
            [Some(2), Some(1), Some(2)]
        );
        let moves = [
            accepted(Move::Plan, "", 900),
            accepted(Move::Implement, "api", 20),
            accepted(Move::Checks, "api", 30),
        ];
        let claim = claim(1, 0, Some(40)).with_moves(moves);
        check(&claim, &[(15, "implement api"), (25, "checks api")]);
    }

    #[test]
    fn downtime_is_what_lies_between_two_runs() {
        let run = |started_at, last_alive_at| CoordinatorRun {
            started_at: at(started_at),
            last_alive_at: at(last_alive_at),
        };
        let down = |from, until| Downtime {
            from: at(from),
            until: at(until),
        };
        let runs = [
            run(0, 10),
            run(15, 15),
            run(20, 40),
            run(40, 50),
            run(45, 60),
        ];
        assert_eq!(Downtime::between(&runs), [down(10, 15), down(15, 20)]);
        assert_eq!(Downtime::between(&runs[..1]), []);
        assert_eq!(Downtime::between(&[]), []);
    }

    #[test]
    fn a_downtime_is_missed_in_the_one_stage_that_it_is_inside() {
        let moves = [
            accepted(Move::Plan, "", 20),
            accepted(Move::Implement, "api", 60),
            asked(70, None),
        ];
        let claim = claim(1, 10, Some(90)).with_moves(moves);
        let missed = |from, until| {
            let down = Downtime {
                from: at(from),
                until: at(until),
            };
            let missed = claim.missed_in(&down)?;
            let (from, until) = (missed.from, missed.until);
            let times = (from.as_millisecond(), until.as_millisecond());
            Some((times, missed.spent_on.place))
        };
        assert_eq!(missed(30, 40), Some(((30, 40), UsagePlace::Implement)));
        assert_eq!(missed(15, 40), Some(((20, 40), UsagePlace::Implement)));
        assert_eq!(missed(5, 15), Some(((10, 15), UsagePlace::Plan)));
        let waiting = UsagePlace::WaitingForOperator;
        assert_eq!(missed(75, 80), Some(((75, 80), waiting)));
        assert_eq!(missed(5, 10), None);
        assert_eq!(missed(85, 95), None);
    }

    #[test]
    fn the_downtimes_of_one_stage_and_change_are_counted_together() {
        let claim = claim(1, 0, None).with_moves([
            accepted(Move::Implement, "api", 100),
            accepted(Move::Implement, "page", 200),
            accepted(Move::Implement, "api", 300),
        ]);
        let down = |from| Downtime {
            from: at(from),
            until: at(from + 1),
        };
        let downtimes = [10, 20, 150, 250, 310].map(down);
        let missed = claim.missed(&downtimes).into_iter().map(|missed| {
            let (from, until) = (missed.from, missed.until);
            let change = missed.spent_on.change.map(|key| key.to_string());
            let times = (from.as_millisecond(), until.as_millisecond());
            (times, missed.times, change)
        });
        let expected = [
            ((10, 251), 3, Some("api".to_owned())),
            ((150, 151), 1, Some("page".to_owned())),
            ((310, 311), 1, None),
        ];
        assert_eq!(missed.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_request_goes_by_when_it_began() {
        let moves = [
            accepted(Move::Plan, "", 1_000),
            accepted(Move::Implement, "api", 2_000),
        ];
        let mut usage = UsageOfClaim::of(claim(1, 0, None).with_moves(moves));
        for (ended_at, duration_ms) in [(1_100, 200), (1_100, 100), (2_500, 1_501), (2_100, 0)] {
            usage.add(UsageRow {
                duration_ms,
                ..row(ended_at, None)
            });
        }
        let counted = usage.lines().iter().map(|line| line.spent().requests);
        assert_eq!(counted.collect::<Vec<_>>(), [2, 1, 0, 1]);
    }

    fn names(usage: &UsageOfClaim) -> Vec<String> {
        let lines = usage.lines().iter();
        let name = |line: &UsageLine| match &line.change {
            None => line.place.as_str().to_owned(),
            Some(change) => format!("{} {change}", line.place.as_str()),
        };
        lines.map(name).collect()
    }

    #[test]
    fn there_is_a_line_for_each_stage_and_change_in_the_order_of_the_work() {
        let usage = UsageOfClaim::of(claim(1, 0, None).with_moves([
            accepted(Move::Plan, "", 10),
            accepted(Move::Implement, "table", 20),
            accepted(Move::Implement, "api", 30),
            accepted(Move::Checks, "table", 40),
            accepted(Move::Implement, "table", 50),
            accepted(Move::Plan, "", 60),
            asked(70, Some(80)),
        ]));
        let expected = [
            "plan",
            "implement table",
            "implement api",
            "checks table",
            "verdict",
            "waiting-for-operator",
            "no-move-followed",
        ];
        assert_eq!(names(&usage), expected);
    }

    #[test]
    fn a_self_review_is_split_by_skill_and_the_rest_is_what_no_review_did() {
        let moves = [
            accepted(Move::Plan, "", 10),
            accepted(Move::SelfReview, "api", 20),
        ];
        let mut usage = UsageOfClaim::of(claim(1, 0, None).with_moves(moves));
        usage.add(row(5, Some("code-review")));
        usage.add(row(12, None));
        assert_eq!(usage.lines()[0].reviews(20), None);
        assert_eq!(usage.lines()[1].reviews(20), None);
        for (millisecond, skill) in [
            (13, "security-review"),
            (14, "brig-work"),
            (15, "code-review"),
            (16, "code-review"),
        ] {
            usage.add(row(millisecond, Some(skill)));
        }
        let [_, line, ..] = usage.lines() else {
            panic!("there are fewer lines");
        };
        let reviews = line.reviews(20).unwrap();
        let counted = reviews.reviews.iter();
        let counted: Vec<_> = counted.map(|(name, it)| (*name, it.requests)).collect();
        assert_eq!(counted, [("code-review", 2), ("security-review", 1)]);
        assert_eq!((reviews.more, reviews.rest.requests), (0, 2));
        assert_eq!(line.spent().requests, 5);
    }

    #[test]
    fn no_more_than_20_reviews_and_models_are_named() {
        let moves = [accepted(Move::SelfReview, "api", 1_000)];
        let mut usage = UsageOfClaim::of(claim(1, 0, None).with_moves(moves));
        for number in 1..=23 {
            let skill = format!("skill-{number}");
            for again in 0..=i64::from(number > 3) {
                usage.add(UsageRow {
                    model: format!("model-{number}"),
                    ..row(100 * again + number, Some(&skill))
                });
            }
        }
        let line = &usage.lines()[0];
        let reviews = line.reviews(20).unwrap();
        assert_eq!((reviews.reviews.len(), reviews.more), (20, 3));
        assert_eq!(reviews.rest.requests, 3);
        assert!(reviews.reviews.iter().all(|(_, spent)| spent.requests == 2));
        let spent = line.spent();
        let (models, more) = spent.most_used_models(20);
        assert_eq!((models.len(), more), (20, 3));
        assert!(models.iter().all(|&(_, requests)| requests == 2));
        assert_eq!(most_to_name(&[line, line].into_iter()), 20);
        let many = std::iter::repeat_n(line, 300);
        let most = most_to_name(&many);
        let names = |most| {
            many.clone()
                .map(|line| line.most_names(most))
                .sum::<usize>()
        };
        assert!(names(most) <= MOST_NAMED_IN_ALL && names(most + 1) > MOST_NAMED_IN_ALL);
    }

    #[derive(Debug, Clone)]
    struct Worked {
        after: i64,
        moves: Vec<(i64, Move, bool, Option<i64>, usize)>,
        ends_after: Option<i64>,
    }

    fn worked() -> impl Strategy<Value = Vec<Worked>> {
        let wait = 0..4_i64;
        let kind = select(&ALL_MOVES[..]);
        let made = (
            wait.clone(),
            kind,
            any::<bool>(),
            option::of(0..4_i64),
            0..3_usize,
        );
        let claim = (wait.clone(), vec(made, 0..8), wait);
        let claims = vec(claim, 0..4);
        (claims, any::<bool>()).prop_map(|(claims, is_held)| {
            let last = claims.len().saturating_sub(1);
            let claims = claims.into_iter().enumerate();
            claims
                .map(|(number, (after, moves, ends_after))| Worked {
                    after,
                    moves,
                    ends_after: (number != last || !is_held).then_some(ends_after),
                })
                .collect()
        })
    }

    type Events = Vec<(i64, SpentOn)>;

    fn timed(worked: &[Worked]) -> (Vec<(ClaimInTime, Events, UsagePlace)>, i64) {
        let mut now = 1;
        let mut claims = Vec::new();
        for (id, work) in (1..).zip(worked) {
            now += work.after;
            let claimed_at = now;
            let (mut moves, mut events) = (Vec::new(), Events::new());
            let mut rest = UsagePlace::NoMoveFollowed;
            for (round, (after, kind, asks, decided_after, change)) in (1..).zip(&work.moves) {
                now += after;
                let change = ["", "api", "table"][*change];
                let mut made = AcceptedMove {
                    round: Some(round),
                    asks_for_review: *asks,
                    ..accepted(*kind, change, now)
                };
                let spent_on = SpentOn {
                    place: (*kind).into(),
                    change: made.change.clone(),
                    round: made.round,
                };
                events.push((now, spent_on));
                rest = UsagePlace::NoMoveFollowed;
                match decided_after {
                    _ if !asks => {}
                    None => rest = UsagePlace::WaitingForOperator,
                    Some(after) => {
                        now += after;
                        made.decided_at = Some(at(now));
                        let waiting = SpentOn::bucket(UsagePlace::WaitingForOperator);
                        events.push((now, waiting));
                    }
                }
                moves.push(made);
            }
            let ended_at = work.ends_after.map(|after| {
                now += after;
                now
            });
            let claim = claim(id, claimed_at, ended_at).with_moves(moves);
            claims.push((claim, events, rest));
        }
        (claims, now + 3)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        #[test]
        fn every_request_is_in_one_line_and_the_lines_add_up(worked in worked()) {
            let (claims, end) = timed(&worked);
            let of_worker = claims.iter().map(|(claim, ..)| claim.clone()).collect();
            let of_worker = ClaimsOfWorker::new(of_worker);
            let usage = claims.iter().map(|(claim, ..)| UsageOfClaim::of(claim.clone()));
            let mut usage: Vec<_> = usage.collect();
            let mut by_hand: BTreeMap<(i64, UsagePlace, String), Spent> = BTreeMap::new();
            let (mut all, mut outside) = (Spent::default(), Spent::default());
            for now in 0..=end {
                let row = row(now, (now % 4 == 0).then_some("code-review"));
                all.add(row.clone());
                let holding: Vec<_> = claims
                    .iter()
                    .filter(|(claim, ..)| {
                        let ended_at = claim.ended_at.unwrap_or(Timestamp::MAX);
                        claim.claimed_at <= at(now) && at(now) < ended_at
                    })
                    .collect();
                let held = of_worker.held_at(at(now));
                prop_assert!(holding.len() <= 1);
                prop_assert_eq!(held, holding.first().map(|(claim, ..)| claim));
                let Some((claim, events, rest)) = holding.first() else {
                    outside.add(row);
                    continue;
                };
                let next = events.iter().find(|(ended_at, _)| *ended_at > now);
                let expected = next.map_or(SpentOn::bucket(*rest), |(_, it)| it.clone());
                prop_assert_eq!(claim.spent_on(at(now)), expected.clone());
                let change = expected.change.map_or(String::new(), |key| key.to_string());
                let line = (claim.id.0, expected.place, change);
                by_hand.entry(line).or_default().add(row.clone());
                let of_claim = usage.iter_mut().find(|usage| usage.claim.id == claim.id);
                of_claim.unwrap().add(row);
            }
            let mut sum = outside;
            for of_claim in &usage {
                for line in of_claim.lines() {
                    let spent = line.spent();
                    sum += &spent;
                    let change = line.change.as_ref().map_or(String::new(), ToString::to_string);
                    let key = (of_claim.claim.id.0, line.place, change);
                    prop_assert_eq!(&spent, &by_hand.remove(&key).unwrap_or_default());
                    if let Some(reviews) = line.reviews(20) {
                        let parts = reviews.reviews.iter().map(|&(_, spent)| spent);
                        prop_assert_eq!(parts.chain([&reviews.rest]).collect::<Spent>(), spent);
                    }
                }
            }
            prop_assert!(by_hand.is_empty());
            prop_assert_eq!(sum, all);
        }
    }
}
