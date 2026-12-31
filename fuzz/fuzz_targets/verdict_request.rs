#![no_main]

mod key;

use std::collections::BTreeSet;

use brig_domain::{CommitId, Move, MoveValues, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::{self, ChangeInVerdict, VerdictRequest};
use libfuzzer_sys::fuzz_target;

use crate::key::is_key;

const MOST_FILES: usize = 50;
const LONGEST_PATH: usize = 1_024;

fn is_path(text: &str) -> bool {
    text.len() <= LONGEST_PATH && !text.trim().is_empty() && !text.contains(char::is_control)
}

fn are_different<T: Ord>(all: &[T]) -> bool {
    all.iter().collect::<BTreeSet<_>>().len() == all.len()
}

fn is_said(sent: &ChangeInVerdict) -> bool {
    let commit = sent.commit.as_ref();
    is_key(&sent.change)
        && commit.is_none_or(|commit| commit.parse::<CommitId>().is_ok())
        && (sent.files.is_empty() || (commit.is_some() && sent.should_be_read))
        && sent.files.len() <= MOST_FILES
        && sent.files.iter().all(|file| is_path(file))
        && are_different(&sent.files)
        && sent.causes.iter().all(|cause| (4..=6).contains(cause))
        && are_different(&sent.causes)
}

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<VerdictRequest>(wire) else {
        return;
    };
    let mut sent = request.changes.clone();
    let keys: Vec<_> = sent.iter().map(|change| &change.change).collect();
    let is_move = (1..=2).contains(&request.recommendation)
        && (1..=12).contains(&sent.len())
        && sent.iter().all(is_said)
        && are_different(&keys);
    let made = NewMove::try_from(request.clone());
    assert_eq!(made.is_ok(), is_move);
    let Ok(made) = made else {
        return;
    };
    assert_eq!(made.kind(), Move::Verdict);
    assert_eq!(made.task_kind(), TaskKind::PullRequest);
    assert_eq!(made.task.0, request.task_id);
    assert!(made.repeats(&made));
    assert_eq!(
        made.attachment.map(|id| id.0),
        Some(request.reasons_attachment_id)
    );
    let MoveValues::Verdict(verdict) = made.values else {
        unreachable!("it is a Verdict Move");
    };
    let recommendation = worker::Recommendation::from(verdict.recommendation);
    assert_eq!(recommendation, request.recommendation());
    sent.sort_by(|one, other| one.change.cmp(&other.change));
    for change in &mut sent {
        change.causes.sort_unstable();
    }
    let kept = verdict.changes.into_iter();
    let kept = kept.map(|(key, said)| ChangeInVerdict {
        change: key.as_str().into(),
        commit: said.commit.map(|commit| commit.as_str().into()),
        should_be_read: said.should_be_read,
        files: said.files,
        causes: said
            .causes
            .into_iter()
            .map(|cause| worker::Cause::from(cause).into())
            .collect(),
    });
    assert!(kept.eq(sent));
});
