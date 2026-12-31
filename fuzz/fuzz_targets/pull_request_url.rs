#![no_main]

mod url;

use brig_domain::{GitHubRepository, PullRequestUrl};
use libfuzzer_sys::fuzz_target;

use crate::url::is_url;

fuzz_target!(|text: &str| {
    let url = text.parse::<PullRequestUrl>();
    assert_eq!(url.is_ok(), is_url(text));
    let Ok(url) = url else {
        return;
    };
    assert_eq!(url.to_string(), text);
    let mut path = text.split('/').skip(3);
    let mut part = || path.next().unwrap_or_default().to_ascii_uppercase();
    let (owner, name) = (part(), part());
    let its_own = GitHubRepository { owner, name };
    assert!(url.is_in(&its_own));
    let name = format!("{}x", its_own.name);
    let another = GitHubRepository { name, ..its_own };
    assert!(!url.is_in(&another));
});
