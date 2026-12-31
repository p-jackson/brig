#![no_main]

mod declared;

use brig_domain::NewDeclaration;
use brig_proto::decode_strict;
use brig_proto::worker::{ChangeValues, DeclareRequest};
use libfuzzer_sys::fuzz_target;

use crate::declared::{are_values, is_name, sorted};

const LONGEST_KEY: usize = 32;

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<DeclareRequest>(wire) else {
        return;
    };
    let sent = ChangeValues {
        risk_level: request.risk_level.unwrap_or(1),
        sensitive_areas: request.sensitive_areas.clone(),
        custom_sensitive_areas: request.custom_sensitive_areas.clone(),
        judgement_calls: request.judgement_call.clone().into_iter().collect(),
        touches_interface: request.touches_interface,
    };
    let nothing = ChangeValues {
        risk_level: 1,
        ..Default::default()
    };
    let adds_something = request.risk_level.is_some() || sent != nothing;
    let is_declaration =
        adds_something && is_name(&request.change, LONGEST_KEY) && are_values(&sent);
    let (task, change) = (request.task_id, request.change.clone());
    let declaration = NewDeclaration::try_from(request);
    assert_eq!(declaration.is_ok(), is_declaration);
    let Ok(declaration) = declaration else {
        return;
    };
    assert_eq!(declaration.task.0, task);
    assert_eq!(declaration.change.as_str(), change);
    let Ok(before) = brig_domain::ChangeValues::try_from(nothing) else {
        return;
    };
    let after = before.with(&declaration.added);
    let again = after
        .clone()
        .and_then(|values| values.with(&declaration.added));
    assert_eq!(again, after);
    let after = after.map(ChangeValues::from);
    assert_eq!(after, Ok(sorted(sent)));
});
