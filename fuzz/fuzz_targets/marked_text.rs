#![no_main]

use brig_proto::Mark;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|sent: ([u8; 16], &str)| {
    let (bits, text) = sent;
    let block = Mark::from_random_bits(bits).around("ada", text);
    let (opening, rest) = block.split_once('\n').unwrap_or_default();
    let closing = format!("{}\n", opening.replacen("begin", "end", 1));
    assert!(opening.starts_with("--- begin text by Worker ada, "));
    let inside = rest.strip_suffix(&closing);
    assert!(inside.is_some_and(|inside| inside.ends_with('\n')));
    assert!(inside.is_some_and(|inside| {
        inside
            .strip_prefix(text)
            .is_some_and(|added| added == if text.ends_with('\n') { "" } else { "\n" })
    }));
});
