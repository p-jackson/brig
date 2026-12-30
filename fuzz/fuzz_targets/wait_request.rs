#![no_main]

use brig_domain::NewWait;
use brig_proto::decode_strict;
use brig_proto::worker::WaitRequest;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<WaitRequest>(wire) else {
        return;
    };
    let wait = NewWait::try_from(request);
    assert_eq!(wait.is_ok(), (1..=540_000).contains(&request.hold_ms));
    if let Ok(wait) = wait {
        assert_eq!(wait.task.0, request.task_id);
        assert_eq!(wait.hold.as_millis(), u128::from(request.hold_ms));
    }
});
