#![no_main]

use brig_domain::{CommitId, Move, MoveValues, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::ImplementRequest;
use libfuzzer_sys::fuzz_target;

const LONGEST_KEY: usize = 32;

fn is_key(key: &str) -> bool {
    key.len() <= LONGEST_KEY
        && key.starts_with(|first: char| first.is_ascii_lowercase())
        && key
            .chars()
            .all(|each| matches!(each, 'a'..='z' | '0'..='9' | '-'))
}

fn is_commit(text: &str) -> bool {
    text.parse::<CommitId>().is_ok()
}

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<ImplementRequest>(wire) else {
        return;
    };
    let is_move = is_key(&request.change)
        && is_commit(&request.head)
        && request.base.as_deref().is_none_or(is_commit);
    let made = NewMove::try_from(request.clone());
    assert_eq!(made.is_ok(), is_move);
    let Ok(made) = made else {
        return;
    };
    assert_eq!(made.kind(), Move::Implement);
    assert_eq!(made.task_kind(), TaskKind::PullRequest);
    assert_eq!(made.task.0, request.task_id);
    assert_eq!(made.attachment.0, request.evidence_attachment_id);
    assert_eq!(made.changes(), []);
    assert!(made.repeats(&made));
    let MoveValues::Implement(built) = made.values else {
        unreachable!("it is an implement Move");
    };
    assert_eq!(built.change.as_str(), request.change);
    assert_eq!(built.head.as_str(), request.head);
    assert_eq!(
        built.base.as_ref().map(CommitId::as_str),
        request.base.as_deref()
    );
});
