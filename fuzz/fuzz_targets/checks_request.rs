#![no_main]

mod key;

use brig_domain::{CommitId, Move, MoveValues, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::{self, ChecksRequest};
use libfuzzer_sys::fuzz_target;

use crate::key::is_key;

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<ChecksRequest>(wire) else {
        return;
    };
    let is_move = is_key(&request.change)
        && request.commit.parse::<CommitId>().is_ok()
        && (1..=3).contains(&request.result);
    let made = NewMove::try_from(request.clone());
    assert_eq!(made.is_ok(), is_move);
    let Ok(made) = made else {
        return;
    };
    assert_eq!(made.kind(), Move::Checks);
    assert_eq!(made.task_kind(), TaskKind::PullRequest);
    assert_eq!(made.task.0, request.task_id);
    let attachments = made.attachments();
    assert!(
        attachments
            .iter()
            .map(|id| id.0)
            .eq([request.checks_attachment_id])
    );
    assert!(made.repeats(&made));
    let MoveValues::Checks(checked) = made.values else {
        unreachable!("it is a checks Move");
    };
    assert_eq!(checked.change.as_str(), request.change);
    assert_eq!(checked.commit.as_str(), request.commit);
    let result = worker::ChecksResult::from(checked.result);
    assert_eq!(result, request.result());
});
