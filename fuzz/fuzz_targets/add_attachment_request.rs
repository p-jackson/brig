#![no_main]

use brig_domain::NewAttachment;
use brig_proto::decode_strict;
use brig_proto::worker::AddAttachmentRequest;
use libfuzzer_sys::fuzz_target;

const MOST_BYTES: u32 = 64;

fuzz_target!(|wire: &[u8]| {
    let Ok(request) = decode_strict::<AddAttachmentRequest>(wire) else {
        return;
    };
    let sent = request.text.clone();
    let is_a_document = (1..=64).contains(&sent.len())
        && !sent.chars().all(char::is_whitespace)
        && sent
            .chars()
            .all(|each| each == '\n' || each == '\t' || !each.is_control());
    let has_a_label = (1..=3).contains(&request.label);
    match NewAttachment::checked(request, MOST_BYTES) {
        Ok(attachment) => {
            assert!(is_a_document && has_a_label);
            assert_eq!(attachment.text, sent);
        }
        Err(_) => assert!(!is_a_document || !has_a_label),
    }
});
