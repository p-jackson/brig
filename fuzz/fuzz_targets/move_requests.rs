#![no_main]

use brig_domain::{Move, NewMove};
use brig_proto::decode_strict;
use brig_proto::worker::{PlanRequest, ReportRequest};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|wire: &[u8]| {
    if let Ok(request) = decode_strict::<PlanRequest>(wire) {
        let made = NewMove::from(request);
        assert_eq!(made.kind, Move::Plan);
        assert_eq!(made.task.0, request.task_id);
        assert_eq!(made.attachment.0, request.plan_attachment_id);
    }
    if let Ok(request) = decode_strict::<ReportRequest>(wire) {
        let made = NewMove::try_from(request.clone());
        assert_eq!(made.is_ok(), request.commit.is_none());
        if let Ok(made) = made {
            assert_eq!(made.kind, Move::Report);
            assert_eq!(made.task.0, request.task_id);
            assert_eq!(made.attachment.0, request.report_attachment_id);
        }
    }
});
