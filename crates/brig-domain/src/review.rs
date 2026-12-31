use std::collections::BTreeMap;

use brig_proto::worker::ReviewerResult;

use crate::words::words;
use crate::{AttachmentId, Malformed};

/// What the repository's own checks said of a Change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksResult {
    /// They passed.
    Pass,
    /// They did not pass.
    Fail,
    /// The repository has none, which counts as passed.
    NoneFound,
}

words!(ChecksResult {
    Pass = "pass",
    Fail = "fail",
    NoneFound = "none-found",
});

/// One of the reviewers of a Self-review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reviewer {
    /// Reads the code for mistakes. Every Change needs it.
    Code,
    /// Looks for ways in which the Change makes the software less safe.
    Security,
    /// Looks at the interface.
    Interface,
}

words!(Reviewer {
    Code = "code",
    Security = "security",
    Interface = "interface",
});

/// What a reviewer said of a Change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewResult {
    /// Nothing in it has to change.
    Pass,
    /// Something in it has to change.
    Changes,
    /// The application could not be run to look at it, which counts as passed. Only the interface
    /// review says so.
    CouldNotRun,
}

words!(ReviewResult {
    Pass = "pass",
    Changes = "changes",
    CouldNotRun = "could-not-run",
});

/// The result of one reviewer as a Self-review Move carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GivenReview {
    /// The result.
    pub result: ReviewResult,
    /// The Attachment with its findings, which is that of no other reviewer.
    pub attachment: AttachmentId,
}

pub fn given_reviews(
    sent: Vec<ReviewerResult>,
) -> Result<BTreeMap<Reviewer, GivenReview>, Malformed> {
    let mut reviews: BTreeMap<Reviewer, GivenReview> = BTreeMap::new();
    for sent in sent {
        let reviewer = Reviewer::from_worker(sent.reviewer());
        let reviewer = reviewer.ok_or(Malformed::Unspecified { field: "reviewer" })?;
        let result = ReviewResult::from_worker(sent.result());
        let result = result.ok_or(Malformed::Unspecified { field: "result" })?;
        if result == ReviewResult::CouldNotRun && reviewer != Reviewer::Interface {
            return Err(Malformed::CouldNotRun);
        }
        let attachment = AttachmentId(sent.attachment_id);
        if reviews.values().any(|other| other.attachment == attachment) {
            let field = "attachment_id";
            return Err(Malformed::Twice { field });
        }
        if reviews
            .insert(reviewer, GivenReview { result, attachment })
            .is_some()
        {
            return Err(Malformed::Twice { field: "reviewer" });
        }
    }
    Ok(reviews)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(reviewer: i32, result: i32, attachment_id: i64) -> ReviewerResult {
        ReviewerResult {
            reviewer,
            result,
            attachment_id,
        }
    }

    #[test]
    fn each_reviewer_answers_once_with_an_attachment_of_its_own() {
        let given = given_reviews(vec![sent(3, 3, 7), sent(1, 1, 5), sent(2, 2, 6)]).unwrap();
        let given: Vec<_> = given
            .into_iter()
            .map(|(reviewer, given)| (reviewer, given.result, given.attachment.0))
            .collect();
        let expected = [
            (Reviewer::Code, ReviewResult::Pass, 5),
            (Reviewer::Security, ReviewResult::Changes, 6),
            (Reviewer::Interface, ReviewResult::CouldNotRun, 7),
        ];
        assert_eq!(given, expected);

        let twice = |field| Err(Malformed::Twice { field });
        let refused = given_reviews(vec![sent(1, 1, 5), sent(1, 2, 6)]);
        assert_eq!(refused, twice("reviewer"));
        let refused = given_reviews(vec![sent(1, 1, 5), sent(2, 1, 5)]);
        assert_eq!(refused, twice("attachment_id"));
        let unspecified = |field| Err(Malformed::Unspecified { field });
        for unknown in [0, 4] {
            let refused = given_reviews(vec![sent(unknown, 1, 5)]);
            assert_eq!(refused, unspecified("reviewer"));
            let refused = given_reviews(vec![sent(3, unknown, 5)]);
            assert_eq!(refused, unspecified("result"));
        }
    }

    #[test]
    fn only_the_interface_review_could_not_run() {
        for reviewer in [1, 2] {
            let refused = given_reviews(vec![sent(reviewer, 3, 5)]);
            assert_eq!(refused, Err(Malformed::CouldNotRun));
        }
    }

    #[test]
    fn every_word_is_read_back() {
        for &word in ChecksResult::WORDS {
            assert_eq!(word.parse().map(ChecksResult::as_str), Ok(word));
        }
        for &word in Reviewer::WORDS {
            assert_eq!(word.parse().map(Reviewer::as_str), Ok(word));
        }
        for &word in ReviewResult::WORDS {
            assert_eq!(word.parse().map(ReviewResult::as_str), Ok(word));
        }
    }
}
