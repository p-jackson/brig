#![no_main]

use brig_domain::NewAttachment;
use brig_proto::decode_strict;
use brig_proto::worker::AddAttachmentRequest;
use libfuzzer_sys::fuzz_target;

const MOST_BYTES: u32 = 64;
const LONGEST_KEY: usize = 32;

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
    let has_a_label = matches!(request.label, 1..=3 | 5..=7);
    let change = request.change.clone();
    let has_a_key = change.as_ref().is_none_or(|key| {
        key.len() <= LONGEST_KEY
            && key.starts_with(|first: char| first.is_ascii_lowercase())
            && key
                .chars()
                .all(|each| matches!(each, 'a'..='z' | '0'..='9' | '-'))
    });
    match NewAttachment::checked(request, MOST_BYTES) {
        Ok(attachment) => {
            assert!(is_a_document && has_a_label && has_a_key);
            let kept = attachment.change.map(|key| key.to_string());
            assert_eq!(kept, change);
            assert_eq!(attachment.text, sent);
        }
        Err(_) => assert!(!is_a_document || !has_a_label || !has_a_key),
    }
});
