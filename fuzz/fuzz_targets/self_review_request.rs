#![no_main]

mod key;

use std::collections::BTreeSet;

use brig_domain::{Move, MoveValues, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::{self, ReviewerResult, SelfReviewRequest};
use libfuzzer_sys::fuzz_target;

use crate::key::is_key;

const INTERFACE: i32 = 3;
const COULD_NOT_RUN: i32 = 3;

fn is_result(sent: &ReviewerResult) -> bool {
    (1..=3).contains(&sent.reviewer)
        && (1..=3).contains(&sent.result)
        && (sent.result != COULD_NOT_RUN || sent.reviewer == INTERFACE)
}

fn names_a_reviewer_twice(sent: &[ReviewerResult]) -> bool {
    sent.iter().enumerate().any(|(place, one)| {
        sent.iter()
            .skip(place + 1)
            .any(|other| other.reviewer == one.reviewer)
    })
}

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<SelfReviewRequest>(wire) else {
        return;
    };
    let mut sent = request.results.clone();
    let is_move =
        is_key(&request.change) && sent.iter().all(is_result) && !names_a_reviewer_twice(&sent);
    let made = NewMove::try_from(request.clone());
    assert_eq!(made.is_ok(), is_move);
    let Ok(made) = made else {
        return;
    };
    assert_eq!(made.kind(), Move::SelfReview);
    assert_eq!(made.task_kind(), TaskKind::PullRequest);
    assert_eq!(made.task.0, request.task_id);
    assert!(made.repeats(&made));
    sent.sort_by_key(|sent| sent.reviewer);
    let attachments = made.attachments();
    let named: BTreeSet<_> = sent.iter().map(|sent| sent.attachment_id).collect();
    assert!(attachments.iter().map(|id| id.0).eq(named));
    let MoveValues::SelfReview(reviewed) = made.values else {
        unreachable!("it is a Self-review Move");
    };
    assert_eq!(reviewed.change.as_str(), request.change);
    let kept = reviewed.reviews.into_iter();
    let kept = kept.map(|(reviewer, given)| ReviewerResult {
        reviewer: worker::Reviewer::from(reviewer).into(),
        result: worker::ReviewResult::from(given.result).into(),
        attachment_id: given.attachment.0,
    });
    assert!(kept.eq(sent));
});
