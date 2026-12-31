#![no_main]

mod branch;

use brig_domain::BranchName;
use libfuzzer_sys::fuzz_target;

use crate::branch::is_branch;

fuzz_target!(|text: &str| {
    let name = text.parse::<BranchName>();
    assert_eq!(name.is_ok(), is_branch(text));
    if let Ok(name) = name {
        assert_eq!(name.as_str(), text);
    }
});
