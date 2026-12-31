#![no_main]

mod declared;

use brig_domain::{Move, NewMove, TaskKind};
use brig_proto::decode_strict;
use brig_proto::worker::{ChangeValues, PlanRequest};
use libfuzzer_sys::fuzz_target;

use crate::declared::{are_values, has_one_twice, is_name, sorted};

const MOST_CHANGES: usize = 12;
const LONGEST_KEY: usize = 32;

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<PlanRequest>(wire) else {
        return;
    };
    let sent = request.changes.clone();
    let (task, attachment) = (request.task_id, request.plan_attachment_id);
    let keys: Vec<_> = sent.iter().map(|change| &change.key).collect();
    let is_a_plan = sent.len() <= MOST_CHANGES
        && !has_one_twice(&keys)
        && sent.iter().all(|change| {
            is_name(&change.key, LONGEST_KEY) && change.values.as_ref().is_some_and(are_values)
        });
    let made = NewMove::try_from(request);
    assert_eq!(made.is_ok(), is_a_plan);
    if let Ok(made) = made {
        assert_eq!(made.kind(), Move::Plan);
        assert_eq!(made.task.0, task);
        assert_eq!(made.attachment.map(|id| id.0), Some(attachment));
        assert_eq!(made.task_kind() == TaskKind::Report, sent.is_empty());
        assert_eq!(made.changes().len(), sent.len());
        for (kept, sent) in made.changes().iter().zip(sent) {
            assert_eq!(kept.key.as_str(), sent.key);
            let kept = ChangeValues::from(kept.values.clone());
            assert_eq!(kept, sorted(sent.values.unwrap_or_default()));
        }
    }
});
