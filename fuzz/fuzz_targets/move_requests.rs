#![no_main]

mod branch;

use brig_domain::{BranchName, CommitId, Move, MoveValues, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::ReportRequest;
use libfuzzer_sys::fuzz_target;

use crate::branch::is_branch;

fn is_commit(text: &str) -> bool {
    text.len() == 40
        && text
            .chars()
            .all(|digit| matches!(digit, '0'..='9' | 'a'..='f'))
}

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<ReportRequest>(wire) else {
        return;
    };
    let made = NewMove::try_from(request.clone());
    let (commit, branch) = (request.commit.as_deref(), request.branch.as_deref());
    let is_move = commit.is_none_or(is_commit) && branch.is_none_or(is_branch);
    assert_eq!(made.is_ok(), is_move);
    let Ok(made) = made else {
        return;
    };
    assert_eq!(made.kind(), Move::Report);
    assert_eq!(made.task_kind(), TaskKind::Report);
    assert_eq!(made.task.0, request.task_id);
    assert_eq!(
        made.attachment.map(|id| id.0),
        Some(request.report_attachment_id)
    );
    assert!(made.repeats(&made));
    assert_eq!(made.commit_to_keep().map(CommitId::as_str), commit);
    let MoveValues::Report(work) = &made.values else {
        unreachable!("it is a report Move");
    };
    assert_eq!(work.branch.as_ref().map(BranchName::as_str), branch);
});
