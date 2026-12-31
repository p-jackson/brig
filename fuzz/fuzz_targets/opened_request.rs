#![no_main]

mod branch;
mod key;
mod url;

use std::collections::BTreeSet;

use brig_domain::{CommitId, Move, MoveValues, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::{OpenedChange, OpenedRequest};
use libfuzzer_sys::fuzz_target;

use crate::branch::is_branch;
use crate::key::is_key;
use crate::url::is_url;

fn is_opened(sent: &OpenedChange) -> bool {
    is_key(&sent.change)
        && is_url(&sent.url)
        && is_branch(&sent.branch)
        && sent.head.parse::<CommitId>().is_ok()
}

fn are_different(all: impl Iterator<Item = String> + Clone) -> bool {
    all.clone().collect::<BTreeSet<_>>().len() == all.count()
}

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<OpenedRequest>(wire) else {
        return;
    };
    let mut sent = request.changes.clone();
    let is_move = (1..=12).contains(&sent.len())
        && sent.iter().all(is_opened)
        && are_different(sent.iter().map(|change| change.change.clone()))
        && are_different(sent.iter().map(|change| change.url.to_ascii_lowercase()))
        && are_different(sent.iter().map(|change| change.branch.clone()));
    let made = NewMove::try_from(request.clone());
    assert_eq!(made.is_ok(), is_move);
    let Ok(made) = made else {
        return;
    };
    assert_eq!(made.kind(), Move::Opened);
    assert_eq!(made.task_kind(), TaskKind::PullRequest);
    assert_eq!(made.task.0, request.task_id);
    assert_eq!(made.attachments(), []);
    assert!(made.repeats(&made));
    let MoveValues::Opened(opened) = made.values else {
        unreachable!("it is an `Opened` Move");
    };
    sent.sort_by(|one, other| one.change.cmp(&other.change));
    let kept = opened.into_iter().map(|(key, opened)| OpenedChange {
        change: key.as_str().into(),
        url: opened.url.to_string(),
        branch: opened.branch.as_str().into(),
        head: opened.head.as_str().into(),
    });
    assert!(kept.eq(sent));
});
