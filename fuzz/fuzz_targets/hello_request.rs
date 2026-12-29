#![no_main]

use brig_proto::decode_strict;
use brig_proto::worker::HelloRequest;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|wire: &[u8]| {
    let accepted = decode_strict::<HelloRequest>(wire).is_ok();
    assert_eq!(accepted, wire.is_empty());
});
