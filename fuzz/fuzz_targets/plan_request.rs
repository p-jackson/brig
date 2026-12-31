#![no_main]

mod declared;

use std::collections::BTreeMap;

use brig_domain::{
    ChangeProgress, DroppedChange, Move, NewMove, PlannedChange, TaskKind, revised_by,
};
use brig_proto::decode_strict;
use brig_proto::worker::{ChangeValues, PlanRequest};
use libfuzzer_sys::fuzz_target;

use crate::declared::{are_values, has_one_twice, is_name, sorted};

const MOST_CHANGES: usize = 12;
const LONGEST_KEY: usize = 32;

fn in_progress(planned: &PlannedChange) -> ChangeProgress {
    ChangeProgress {
        key: planned.key.clone(),
        values: planned.values.clone(),
        is_watched: false,
        commits: None,
        checks: None,
        reviews: BTreeMap::new(),
    }
}

fn check_as_a_revision(made: &NewMove) {
    let planned = made.changes();
    let all: Vec<_> = planned.iter().map(in_progress).collect();
    let is_same = |revised: Vec<PlannedChange>| revised == planned;
    assert!(revised_by(planned, &[], &[]).is_ok_and(is_same));
    assert!(revised_by(planned, &all, &[]).is_ok_and(is_same));
    let Some((first, others)) = planned.split_first() else {
        return;
    };
    let dropped = DroppedChange {
        key: first.key.clone(),
        values: first.values.clone(),
        is_watched: false,
    };
    assert!(revised_by(planned, &[], &[dropped]).is_err());
    for other in others {
        let renamed = PlannedChange {
            key: first.key.clone(),
            values: other.values.clone(),
        };
        let before = &first.values;
        let Ok(revised) = revised_by(&[renamed], &all, &[]) else {
            continue;
        };
        for revised in revised {
            let after = revised.values;
            assert!(after.risk_level >= before.risk_level);
            assert!(after.sensitive_areas.is_superset(&before.sensitive_areas));
            let custom = &after.custom_sensitive_areas;
            assert!(custom.is_superset(&before.custom_sensitive_areas));
            let mut calls = before.judgement_calls.iter();
            assert!(calls.all(|call| after.judgement_calls.contains(call)));
            assert!(after.judgement_calls.len() <= 8);
            assert!(after.touches_interface || !before.touches_interface);
        }
    }
}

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
        check_as_a_revision(&made);
    }
});
