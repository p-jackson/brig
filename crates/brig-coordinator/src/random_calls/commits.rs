use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use crate::implementing::tests::git;

struct Commit {
    parent: Option<usize>,
    file: &'static str,
    text: &'static str,
}

const fn commit(parent: Option<usize>, file: &'static str, text: &'static str) -> Commit {
    Commit { parent, file, text }
}

const COMMITS: [Commit; 10] = [
    commit(None, "README.md", "Start"),
    commit(Some(0), "a.rs", "a"),
    commit(Some(1), "b.rs", "b"),
    commit(Some(2), "c.rs", "c"),
    commit(Some(0), "a.rs", "another a"),
    commit(Some(4), "b.rs", "b"),
    commit(Some(5), "c.rs", "c"),
    commit(Some(1), WATCHED, "use flake"),
    commit(Some(3), "d.rs", "d"),
    commit(Some(0), "b.rs", "b"),
];

const WATCHED: &str = ".envrc";

pub const COUNT: usize = COMMITS.len();
pub const UNKNOWN: &str = "ffffffffffffffffffffffffffffffffffffffff";

pub static IDS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let directory = tempfile::tempdir().unwrap();
    let sandbox = directory.path().join("sandbox");
    make_sandbox(&sandbox);
    (0..COUNT)
        .map(|commit| git(&sandbox, &["rev-parse", &format!("refs/heads/c{commit}")]))
        .collect()
});

pub fn index_of(id: &str) -> Option<usize> {
    IDS.iter().position(|known| known == id)
}

pub fn is_built_on(commit: usize, base: usize) -> bool {
    let mut at = Some(commit);
    while let Some(here) = at {
        if here == base {
            return true;
        }
        at = COMMITS[here].parent;
    }
    false
}

pub fn ancestors(commit: usize) -> impl DoubleEndedIterator<Item = usize> {
    (0..COUNT).filter(move |&it| it != commit && is_built_on(commit, it))
}

pub fn built_on(base: usize) -> impl Iterator<Item = usize> {
    (0..COUNT).filter(move |&commit| is_built_on(commit, base))
}

pub fn between(base: usize, head: usize) -> impl Iterator<Item = usize> {
    (0..COUNT).filter(move |&it| is_built_on(head, it) && !is_built_on(base, it))
}

fn files_at(commit: usize) -> BTreeMap<&'static str, &'static str> {
    let mut files = BTreeMap::new();
    let mut at = Some(commit);
    while let Some(here) = at {
        let Commit { parent, file, text } = COMMITS[here];
        files.entry(file).or_insert(text);
        at = parent;
    }
    files
}

pub type Diff = BTreeMap<&'static str, (Option<&'static str>, &'static str)>;

pub fn diff(base: usize, head: usize) -> Diff {
    let before = files_at(base);
    files_at(head)
        .into_iter()
        .map(|(file, text)| (file, (before.get(file).copied(), text)))
        .filter(|(_, (before, text))| *before != Some(*text))
        .collect()
}

pub fn is_watched(diff: &Diff) -> bool {
    diff.contains_key(WATCHED)
}

pub fn make_sandbox(at: &Path) {
    let mut stream = String::new();
    for (index, commit) in COMMITS.iter().enumerate() {
        let Commit { parent, file, text } = commit;
        let mark = index + 1;
        writeln!(stream, "commit refs/heads/c{index}\nmark :{mark}").unwrap();
        writeln!(stream, "committer Ada <ada@example.com> 1 +0000").unwrap();
        writeln!(stream, "data 6\nChange").unwrap();
        if let Some(parent) = parent {
            writeln!(stream, "from :{}", parent + 1).unwrap();
        }
        let length = text.len();
        writeln!(stream, "M 100644 inline {file}\ndata {length}\n{text}").unwrap();
    }
    fs::create_dir(at).unwrap();
    git(at, &["init", "--quiet", "--bare", "--template="]);
    let mut import = Command::new("git")
        .current_dir(at)
        .args(["fast-import", "--quiet"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = import.stdin.take().unwrap();
    input.write_all(stream.as_bytes()).unwrap();
    drop(input);
    assert!(import.wait().unwrap().success());
}
