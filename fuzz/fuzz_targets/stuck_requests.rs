#![no_main]

use brig_domain::NewStuckReason;
use brig_proto::decode_strict;
use brig_proto::worker::{ResumeRequest, StuckRequest};
use libfuzzer_sys::fuzz_target;

const LONGEST_REASON: usize = 2_000;
const LONGEST_RESUME: usize = 11;

fuzz_target!(|wire: &[u8]| {
    if let Ok(request) = decode_strict::<StuckRequest>(wire) {
        let sent = request.clone();
        let is_a_reason = sent.reason.len() <= LONGEST_REASON
            && !sent.reason.chars().all(char::is_whitespace)
            && sent
                .reason
                .chars()
                .all(|each| each == '\n' || each == '\t' || !each.is_control());
        let stuck = NewStuckReason::try_from(request);
        assert_eq!(stuck.is_ok(), is_a_reason);
        if let Ok(stuck) = stuck {
            assert_eq!(stuck.task.0, sent.task_id);
            assert_eq!(stuck.text, sent.reason);
        }
    }
    if let Ok(request) = decode_strict::<ResumeRequest>(wire) {
        assert!(wire.len() <= LONGEST_RESUME);
        assert_eq!(wire.is_empty(), request.task_id == 0);
    }
});
