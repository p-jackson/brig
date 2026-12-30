#![no_main]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use brig_domain::{DefaultWatchedPath, RepositoryEdit, WatchedPathEdit, WatchedPaths};
use brig_proto::host::edit_repository_request::WatchedPathEdit as SentEdit;
use brig_proto::host::{EditRepositoryRequest, WatchedPath};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|sent: &[u8]| {
    let mut lines = sent.splitn(2, |&byte| byte == b'\n');
    let pattern = lines.next().and_then(|line| str::from_utf8(line).ok());
    let (Some(pattern), Some(path)) = (pattern, lines.next()) else {
        return;
    };
    let files = [OsStr::from_bytes(path)];
    let edit = RepositoryEdit::try_from(EditRepositoryRequest {
        name: "brig".into(),
        watched_path_edit: Some(SentEdit::Add(WatchedPath {
            pattern: pattern.into(),
            label: "Mine".into(),
        })),
        ..Default::default()
    });
    let Ok(Some(WatchedPathEdit::Add(own))) = edit.map(|edit| edit.watched_path) else {
        return;
    };
    assert!(!pattern.contains(['{', '}', '\\']));
    let paths = WatchedPaths {
        own: vec![own],
        switched_off: DefaultWatchedPath::all()
            .map(|default| default.pattern.into())
            .collect(),
    };
    let found = paths.matching(&files);
    assert!(found.is_ok());
    let is_match = found.is_ok_and(|found| !found.is_empty());
    if !pattern.contains(['*', '?', '[']) {
        assert_eq!(is_match, pattern.as_bytes() == path);
    }
    if is_match && pattern.split('/').all(|part| part != "**") {
        let parts = |text: &[u8]| text.split(|&byte| byte == b'/').count();
        assert_eq!(parts(pattern.as_bytes()), parts(path));
    }
});
