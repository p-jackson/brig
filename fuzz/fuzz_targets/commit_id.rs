#![no_main]

use brig_domain::CommitId;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let is_one = text.chars().count() == 40
        && text
            .chars()
            .all(|digit| digit.is_ascii_hexdigit() && !digit.is_uppercase());
    let id = text.parse::<CommitId>();
    assert_eq!(id.is_ok(), is_one);
    if let Ok(id) = id {
        assert_eq!(id.as_str(), text);
    }
});
