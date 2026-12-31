use std::collections::BTreeMap;

use crate::{ChangeProgress, ChecksResult, Progress, ReviewResult, Reviewer};

/// What a mark on a claimed Task is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Examination {
    /// The repository's own checks.
    Checks,
    /// One of the reviews of a Self-review.
    Review(Reviewer),
}

/// What came of it, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// It passed, or it could not be done, which counts as passed.
    Passed,
    /// It has no result that still counts.
    Missing,
    /// It did not pass.
    NotPassed,
}

impl Progress {
    /// What the checks and the reviews came to. While the Stage is about one Change these are the
    /// results that still count for that one. Otherwise they are those of every Change, given all
    /// that the plan has now, and the worst of each wins. None straight after a send-back.
    #[must_use]
    pub fn marks(&self, changes: &[ChangeProgress]) -> BTreeMap<Examination, Outcome> {
        let mut marks = BTreeMap::new();
        if self.is_sent_back {
            return marks;
        }
        let of_one = self.change.as_ref();
        let is_shown = |change: &&ChangeProgress| of_one.is_none_or(|key| change.key == *key);
        for change in changes.iter().filter(is_shown) {
            for (examination, outcome) in change.outcomes() {
                let worst = marks.entry(examination).or_insert(outcome);
                *worst = outcome.max(*worst);
            }
        }
        if of_one.is_some() {
            marks.retain(|_, outcome| *outcome != Outcome::Missing);
        }
        marks
    }
}

impl ChangeProgress {
    fn outcomes(&self) -> Vec<(Examination, Outcome)> {
        let is_built = self.is_implemented();
        let checks = self.checks.as_ref();
        let checks = checks.filter(|_| is_built && self.are_checks_current());
        let has_passed = checks.map(|checks| checks.result != ChecksResult::Fail);
        let mut outcomes = vec![(Examination::Checks, Outcome::of(has_passed))];
        for reviewer in self.required_reviews() {
            let review = self.reviews.get(&reviewer);
            let review = review.filter(|review| is_built && self.is_current(review));
            let has_passed = review.map(|review| review.result != ReviewResult::Changes);
            outcomes.push((Examination::Review(reviewer), Outcome::of(has_passed)));
        }
        outcomes
    }
}

impl Outcome {
    const fn of(has_passed: Option<bool>) -> Self {
        match has_passed {
            Some(true) => Self::Passed,
            Some(false) => Self::NotPassed,
            None => Self::Missing,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::slice;

    use super::*;
    use crate::progress::tests::{checked, implemented, planned, reviewed, through};
    use crate::{LastVerdict, Move, Recommendation, RiskLevel, TaskKind};
    use Examination::{Checks, Review};
    use Outcome::{Missing, NotPassed, Passed};

    const CODE: Examination = Review(Reviewer::Code);
    const SECURITY: Examination = Review(Reviewer::Security);
    const INTERFACE: Examination = Review(Reviewer::Interface);

    fn marks(last: Move, changes: &[ChangeProgress]) -> Vec<(Examination, Outcome)> {
        let progress = Progress::of(TaskKind::PullRequest, Some(last), None, changes);
        progress.unwrap().marks(changes).into_iter().collect()
    }

    fn after_a_verdict(
        recommendation: Recommendation,
        is_sent_back: bool,
        changes: &[ChangeProgress],
    ) -> Vec<(Examination, Outcome)> {
        let verdict = LastVerdict {
            recommendation,
            is_sent_back,
        };
        let last = Some(Move::Verdict);
        let progress = Progress::of(TaskKind::PullRequest, last, Some(verdict), changes);
        progress.unwrap().marks(changes).into_iter().collect()
    }

    #[test]
    fn a_result_counts_until_the_change_has_another_commit() {
        let mut change = planned("api");
        let shown = |change: &ChangeProgress| marks(Move::Plan, slice::from_ref(change));
        assert_eq!(shown(&change), []);
        implemented(&mut change, 'a', "one");
        assert_eq!(shown(&change), []);
        checked(&mut change, 'a', ChecksResult::Fail);
        assert_eq!(shown(&change), [(Checks, NotPassed)]);
        checked(&mut change, 'a', ChecksResult::NoneFound);
        assert_eq!(shown(&change), [(Checks, Passed)]);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        assert_eq!(shown(&change), [(Checks, Passed), (CODE, NotPassed)]);

        implemented(&mut change, 'b', "one");
        assert_eq!(shown(&change), [(CODE, NotPassed)], "the diff is the same");
        implemented(&mut change, 'c', "two");
        assert_eq!(shown(&change), []);
        checked(&mut change, 'c', ChecksResult::Pass);
        assert_eq!(shown(&change), [(Checks, Passed)]);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        change.commits.as_mut().unwrap().is_due_again = true;
        assert_eq!(shown(&change), [], "it has to be built again");
    }

    #[test]
    fn a_review_stops_counting_when_more_is_declared() {
        let mut change = through("api");
        change.values.touches_interface = true;
        assert_eq!(
            marks(Move::SelfReview, &[change.clone()]),
            [(Checks, Passed)]
        );
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        reviewed(&mut change, Reviewer::Interface, ReviewResult::CouldNotRun);
        let expected = [(Checks, Passed), (CODE, NotPassed), (INTERFACE, Passed)];
        assert_eq!(marks(Move::SelfReview, &[change]), expected);
    }

    #[test]
    fn only_the_change_the_stage_is_about_is_marked_until_a_verdict_is_due() {
        let mut failing = planned("web");
        implemented(&mut failing, 'b', "two");
        checked(&mut failing, 'b', ChecksResult::Fail);
        let mut lowest = planned("api");
        implemented(&mut lowest, 'a', "one");
        let changes = [lowest, failing.clone()];
        assert_eq!(marks(Move::Checks, &changes), []);
        let changes = [through("api"), failing];
        assert_eq!(marks(Move::Checks, &changes), [(Checks, NotPassed)]);
        let changes = [through("api"), through("web")];
        let expected = [(Checks, Passed), (CODE, Passed)];
        assert_eq!(marks(Move::SelfReview, &changes), expected);
    }

    #[test]
    fn a_waiting_task_is_marked_for_every_change_and_the_worst_wins() {
        let waiting = |changes: &[_]| after_a_verdict(Recommendation::ReviewFirst, false, changes);
        let all_passed = [(Checks, Passed), (CODE, Passed)];
        assert_eq!(waiting(&[through("api"), through("web")]), all_passed);

        let mut failing = through("web");
        checked(&mut failing, 'a', ChecksResult::Fail);
        for changes in [
            [through("api"), failing.clone()],
            [failing.clone(), through("api")],
        ] {
            assert_eq!(waiting(&changes), [(Checks, NotPassed), (CODE, Passed)]);
        }
        let mut unbuilt = planned("docs");
        unbuilt.values.risk_level = RiskLevel::High;
        let expected = [(Checks, Missing), (CODE, Missing), (SECURITY, Missing)];
        assert_eq!(waiting(&[through("api"), unbuilt.clone()]), expected);
        let expected = [(Checks, NotPassed), (CODE, Missing), (SECURITY, Missing)];
        assert_eq!(waiting(&[through("api"), failing, unbuilt]), expected);
    }

    #[test]
    fn a_task_that_opens_is_marked_for_every_change_and_one_sent_back_for_none() {
        let changes = [through("api"), through("web")];
        let expected = [(Checks, Passed), (CODE, Passed)];
        let opening = after_a_verdict(Recommendation::Open, false, &changes);
        assert_eq!(opening, expected);
        let sent_back = after_a_verdict(Recommendation::ReviewFirst, true, &changes);
        assert_eq!(sent_back, []);
    }

    #[test]
    fn a_task_with_no_changes_has_no_marks() {
        for (kind, last) in [
            (TaskKind::PullRequest, None),
            (TaskKind::Report, None),
            (TaskKind::Report, Some(Move::Plan)),
        ] {
            let progress = Progress::of(kind, last, None, &[]).unwrap();
            assert!(progress.marks(&[]).is_empty());
        }
    }
}
