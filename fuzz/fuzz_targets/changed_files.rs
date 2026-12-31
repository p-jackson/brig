#![no_main]

use brig_domain::{MOST_FILES_NAMED, WatchedPath, WatchedPaths};
use brig_proto::host::edit_repository_request::WatchedPathEdit as SentEdit;
use brig_proto::host::{EditRepositoryRequest, WatchedPath as SentPath};
use libfuzzer_sys::fuzz_target;

const LONGEST_NAME: usize = 1_024 + '…'.len_utf8();

fn watching(pattern: &str) -> Option<WatchedPath> {
    let path = SentPath {
        pattern: pattern.into(),
        label: "Mine".into(),
    };
    let request = EditRepositoryRequest {
        name: "brig".into(),
        watched_path_edit: Some(SentEdit::Add(path)),
        ..Default::default()
    };
    let edit = brig_domain::RepositoryEdit::try_from(request).ok()?;
    match edit.watched_path? {
        brig_domain::WatchedPathEdit::Add(path) => Some(path),
        _ => None,
    }
}

fuzz_target!(|listing: &[u8]| {
    let watched = WatchedPaths {
        own: watching("**").into_iter().collect(),
        switched_off: Vec::new(),
    };
    let files = listing
        .split(|&byte| byte == 0)
        .filter(|file| !file.is_empty());
    let count = files.count();
    let Ok(matched) = watched.matched_in(listing) else {
        unreachable!("every pattern was checked");
    };
    let named: usize = matched.iter().map(|path| path.files.len()).sum();
    assert!(named <= MOST_FILES_NAMED);
    for path in &matched {
        assert_ne!(path.files.len(), 0);
        assert!(usize::try_from(path.matches).is_ok_and(|matches| matches >= path.files.len()));
        for file in &path.files {
            assert!(file.len() <= LONGEST_NAME);
            assert!(!file.contains(char::is_control));
        }
    }
    let of_all = matched.iter().find(|path| path.pattern == "**");
    let of_all = of_all.map_or(0, |path| path.matches);
    assert_eq!(usize::try_from(of_all), Ok(count));
});
