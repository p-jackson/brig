use std::path::Path;

use brig_proto::host::EditRepositoryRequest;
use brig_proto::host::edit_repository_request::WatchedPathEdit as SentEdit;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::{Malformed, RepositoryName};

/// The most Watched Paths of its own a Repository has.
pub const MOST_WATCHED_PATHS: usize = 200;
pub const LONGEST_LABEL: usize = 100;
const LONGEST_PATTERN: usize = 200;

const DEFAULTS: &[(&str, &[&str])] = &[
    (
        "CI and release pipeline",
        &[
            ".github/workflows/**",
            ".github/actions/**",
            ".gitlab-ci.yml",
            ".circleci/**",
            ".buildkite/**",
            "Jenkinsfile",
        ],
    ),
    (
        "Deployment, hosting and infrastructure",
        &[
            "**/Dockerfile*",
            "**/compose*.y*ml",
            "**/docker-compose*.y*ml",
            "**/*.tf",
            "**/*.tfvars",
            "Procfile",
            "fly.toml",
            "vercel.json",
            "netlify.toml",
        ],
    ),
    (
        "Scripts that run unasked",
        &[
            ".husky/**",
            ".pre-commit-config.yaml",
            "lefthook.yml",
            ".npmrc",
            ".yarnrc*",
            ".devcontainer/**",
            ".vscode/tasks.json",
            ".vscode/settings.json",
            ".envrc",
            "**/build.rs",
        ],
    ),
    (
        "New dependencies and third-party code",
        &[".gitmodules", "LICEN[CS]E*", "COPYING*"],
    ),
    (
        "Database schema and bulk data changes",
        &[
            "**/migrations/**",
            "**/db/migrate/**",
            "**/alembic/versions/**",
            "**/schema.rb",
            "**/structure.sql",
            "**/schema.prisma",
        ],
    ),
    (
        "Agent, review and repository rules",
        &[
            "**/AGENTS.md",
            "**/CLAUDE.md",
            ".claude/**",
            ".agents/**",
            ".codex/**",
            ".cursor/**",
            ".mcp.json",
            "**/CODEOWNERS",
            ".gitattributes",
        ],
    ),
    (
        "Secrets, cryptography and security controls",
        &["**/.env", "**/.env.*", "**/*.pem", "**/*.key"],
    ),
];

/// A text that is not a file path pattern.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotAPattern {
    /// It is empty, or over its cap.
    #[error("a pattern is 1 to {LONGEST_PATTERN} bytes")]
    Length,
    /// It has a character no pattern has.
    #[error("a pattern has no control character and none of `{{`, `}}` and `\\`")]
    Character,
    /// It says what not to match.
    #[error("a pattern has no negation: it neither starts with `!` nor has a `[!` or a `[^`")]
    Negation,
    /// It can match no path, because of how it is split by `/`.
    #[error(
        "a pattern is matched against the path from the Repository's root, so no part of it \
         between `/` is empty, `.` or `..`"
    )]
    Part,
    /// It has a `[` with no `]` before the next `/`.
    #[error("a `[` needs a `]` in the same part of the path")]
    OpenClass,
    /// It has a class such as `[[:alpha:]]`.
    #[error("a class lists its characters, and none is named as in `[[:alpha:]]`")]
    NamedClass,
    /// It could not be compiled.
    #[error("{0}")]
    Glob(String),
}

/// A file path pattern the Operator gave a Repository, checked when it was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WatchedPath {
    /// The pattern, which is matched against the whole path from the Repository's root.
    pub pattern: String,
    /// Why it is there, in one line.
    pub label: String,
}

/// A file path pattern every Repository has until it is switched off there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DefaultWatchedPath {
    /// The pattern, which is also its name.
    pub pattern: &'static str,
    /// The name of the Sensitive Area it backs up.
    pub label: &'static str,
}

impl DefaultWatchedPath {
    /// Every default, by Sensitive Area.
    pub fn all() -> impl Iterator<Item = Self> {
        DEFAULTS.iter().flat_map(|&(label, patterns)| {
            patterns.iter().map(move |&pattern| Self { pattern, label })
        })
    }

    fn named(field: &'static str, pattern: &str) -> Result<Self, Malformed> {
        Self::all()
            .find(|default| default.pattern == pattern)
            .ok_or(Malformed::NotADefault { field })
    }
}

/// The Watched Paths of one Repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchedPaths {
    /// Its own, oldest first.
    pub own: Vec<WatchedPath>,
    /// The patterns of the defaults that are switched off for it.
    pub switched_off: Vec<String>,
}

/// A Watched Path and the files it matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedPathMatch<'a, P> {
    /// The pattern.
    pub pattern: &'a str,
    /// Its label.
    pub label: &'a str,
    /// The files, in the order they were given. There is at least one.
    pub files: Vec<&'a P>,
}

impl WatchedPaths {
    /// Whether a default is on.
    #[must_use]
    pub fn is_on(&self, default: DefaultWatchedPath) -> bool {
        !self.switched_off.iter().any(|off| off == default.pattern)
    }

    /// The patterns that match any of the files, the defaults first. A file is named by its path
    /// from the Repository's root.
    pub fn matching<'a, P: AsRef<Path>>(
        &'a self,
        files: &'a [P],
    ) -> Result<Vec<WatchedPathMatch<'a, P>>, NotAPattern> {
        let defaults = DefaultWatchedPath::all()
            .filter(|&default| self.is_on(default))
            .map(|default| (default.pattern, default.label));
        let own = self
            .own
            .iter()
            .map(|path| (path.pattern.as_str(), path.label.as_str()));
        let mut matches: Vec<_> = defaults
            .chain(own)
            .map(|(pattern, label)| WatchedPathMatch {
                pattern,
                label,
                files: Vec::new(),
            })
            .collect();
        let patterns = compiled(matches.iter().map(|found| found.pattern))?;
        for file in files {
            for index in patterns.matches(file) {
                if let Some(found) = matches.get_mut(index) {
                    found.files.push(file);
                }
            }
        }
        matches.retain(|found| !found.files.is_empty());
        Ok(matches)
    }
}

fn compiled<'a>(patterns: impl IntoIterator<Item = &'a str>) -> Result<GlobSet, NotAPattern> {
    let not_a_glob = |error: globset::Error| NotAPattern::Glob(error.kind().to_string());
    let mut set = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern).literal_separator(true).build();
        set.add(glob.map_err(not_a_glob)?);
    }
    set.build().map_err(not_a_glob)
}

fn check_pattern(pattern: &str) -> Result<(), NotAPattern> {
    if !(1..=LONGEST_PATTERN).contains(&pattern.len()) {
        return Err(NotAPattern::Length);
    }
    if pattern.contains(|each: char| each.is_control() || matches!(each, '{' | '}' | '\\')) {
        return Err(NotAPattern::Character);
    }
    if pattern.starts_with('!') {
        return Err(NotAPattern::Negation);
    }
    pattern.split('/').try_for_each(check_part)?;
    compiled([pattern]).map(drop)
}

fn check_part(part: &str) -> Result<(), NotAPattern> {
    if matches!(part, "" | "." | "..") {
        return Err(NotAPattern::Part);
    }
    let mut rest = part;
    while let Some((_, class)) = rest.split_once('[') {
        if class.starts_with(['!', '^']) {
            return Err(NotAPattern::Negation);
        }
        let end = class
            .char_indices()
            .skip(1)
            .find(|&(_, each)| each == ']')
            .map(|(index, _)| index)
            .ok_or(NotAPattern::OpenClass)?;
        let (listed, after) = class.split_at(end);
        if listed.contains("[:") {
            return Err(NotAPattern::NamedClass);
        }
        rest = after;
    }
    Ok(())
}

/// What becomes of one Watched Path of a Repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchedPathEdit {
    /// The Repository gets this one of its own.
    Add(WatchedPath),
    /// The Repository loses the one of its own that has this pattern.
    Remove(String),
    /// This default no longer matches anything there.
    SwitchOff(DefaultWatchedPath),
    /// This default matches there again.
    SwitchOn(DefaultWatchedPath),
}

/// An edit of a Repository. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RepositoryEdit {
    /// The Repository.
    pub name: RepositoryName,
    /// What becomes of one of its Watched Paths, when one changes.
    pub watched_path: Option<WatchedPathEdit>,
}

impl TryFrom<EditRepositoryRequest> for RepositoryEdit {
    type Error = Malformed;

    fn try_from(request: EditRepositoryRequest) -> Result<Self, Malformed> {
        Ok(Self {
            name: RepositoryName::from_field("name", &request.name)?,
            watched_path: request
                .watched_path_edit
                .map(TryInto::try_into)
                .transpose()?,
        })
    }
}

impl TryFrom<SentEdit> for WatchedPathEdit {
    type Error = Malformed;

    fn try_from(sent: SentEdit) -> Result<Self, Malformed> {
        Ok(match sent {
            SentEdit::Add(path) => {
                check_pattern(&path.pattern).map_err(Malformed::Pattern)?;
                if DefaultWatchedPath::all().any(|default| default.pattern == path.pattern) {
                    return Err(Malformed::IsADefault);
                }
                let is_label = path.label.len() <= LONGEST_LABEL
                    && !path.label.trim().is_empty()
                    && !path.label.contains(char::is_control);
                if !is_label {
                    return Err(Malformed::WatchedPathLabel);
                }
                Self::Add(WatchedPath {
                    pattern: path.pattern,
                    label: path.label,
                })
            }
            SentEdit::Remove(pattern) => Self::Remove(pattern),
            SentEdit::SwitchOff(pattern) => {
                Self::SwitchOff(DefaultWatchedPath::named("switch_off", &pattern)?)
            }
            SentEdit::SwitchOn(pattern) => {
                Self::SwitchOn(DefaultWatchedPath::named("switch_on", &pattern)?)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use brig_proto::host;
    use proptest::prelude::*;
    use proptest::{collection, sample};

    use super::*;

    fn converted(edit: SentEdit) -> Result<WatchedPathEdit, Malformed> {
        let request = EditRepositoryRequest {
            name: "brig".into(),
            watched_path_edit: Some(edit),
        };
        RepositoryEdit::try_from(request).map(|edit| edit.watched_path.unwrap())
    }

    fn add(pattern: &str, label: &str) -> Result<WatchedPathEdit, Malformed> {
        converted(SentEdit::Add(host::WatchedPath {
            pattern: pattern.into(),
            label: label.into(),
        }))
    }

    fn only(patterns: &[&str]) -> WatchedPaths {
        let own = patterns.iter().map(|&pattern| {
            check_pattern(pattern).unwrap();
            WatchedPath {
                pattern: pattern.into(),
                label: "Mine".into(),
            }
        });
        WatchedPaths {
            own: own.collect(),
            switched_off: DefaultWatchedPath::all()
                .map(|default| default.pattern.into())
                .collect(),
        }
    }

    fn matches(pattern: &str, path: &str) -> bool {
        !only(&[pattern]).matching(&[path]).unwrap().is_empty()
    }

    #[test]
    fn a_pattern_is_an_anchored_glob() {
        for (pattern, matched, missed) in [
            (
                "Jenkinsfile",
                &["Jenkinsfile"][..],
                &["ci/Jenkinsfile", "Jenkinsfile/a", "Jenkinsfile2"][..],
            ),
            ("*.md", &["a.md", ".md"], &["a/b.md", "a.MD", "a.mdx"]),
            ("a?c", &["abc", "a.c"], &["a/c", "ac", "abbc"]),
            ("a/*/c", &["a/b/c", "a/.b/c"], &["a/c", "a/b/b/c"]),
            ("a/**", &["a/b", "a/b/c", "a/.b"], &["ab", "b/a/c"]),
            ("**/a", &["a", "b/a", "c/b/a"], &["xa", "a/b"]),
            ("a/**/c", &["a/c", "a/b/c", "a/b/b/c"], &["ac", "a/bc"]),
            ("a**c", &["ac", "abc"], &["a/c", "a/b/c"]),
            ("**", &["a", "a/b"], &[]),
            (
                "LICEN[CS]E*",
                &["LICENSE", "LICENCE.md"],
                &["LICENZE", "license", "LICENSE/a"],
            ),
            ("a[.-0]c", &["a.c", "a0c"], &["a/c"]),
            ("a,b", &["a,b"], &["a", "b"]),
            ("é*", &["é", "été.md"], &["e"]),
        ] {
            for path in matched {
                assert!(matches(pattern, path), "{pattern} matches {path}");
            }
            for path in missed {
                assert!(!matches(pattern, path), "{pattern} misses {path}");
            }
        }
    }

    #[test]
    fn a_known_miss_is_the_bare_path_of_a_directory() {
        assert!(matches("dir/**", "dir/file"));
        assert!(!matches("dir/**", "dir"));
    }

    #[test]
    fn a_known_miss_is_a_character_outside_ascii() {
        for pattern in ["a?c", "a[é]c", "a[à-ü]c"] {
            assert!(!matches(pattern, "aéc"), "{pattern}");
        }
        assert!(matches("a*c", "aéc"));
        assert!(matches("aéc", "aéc"));
    }

    #[test]
    fn a_path_need_not_be_utf_8() {
        let path = OsStr::from_bytes(b"dir/\xff\n");
        for (pattern, is_match) in [("dir/**", true), ("dir/??", true), ("dir/?", false)] {
            let paths = only(&[pattern]);
            assert_eq!(!paths.matching(&[path]).unwrap().is_empty(), is_match);
        }
    }

    #[test]
    fn what_is_not_a_pattern_is_refused_with_the_reason() {
        let too_long = "a".repeat(LONGEST_PATTERN + 1);
        for (reason, texts) in [
            (NotAPattern::Length, &["", &too_long][..]),
            (
                NotAPattern::Character,
                &["{a,b}", "a}", "a{", "a\\*", "\\", "a\nb", "a\0"],
            ),
            (
                NotAPattern::Negation,
                &["!a", "!docs/**", "a[!b]c", "a[^b]", "a[b][!c]"],
            ),
            (
                NotAPattern::Part,
                &["/a", "a/", "a//b", "/", "./a", "a/../b", "a/."],
            ),
            (NotAPattern::OpenClass, &["[a", "[]", "a[b/c]", "[a]["]),
            (
                NotAPattern::NamedClass,
                &[
                    "[[:alpha:]]",
                    "[[:alpha:]/]",
                    "x[[:alpha:]/b]",
                    "[][:digit:]]",
                ],
            ),
        ] {
            for text in texts {
                let refused = Err(Malformed::Pattern(reason.clone()));
                assert_eq!(add(text, "Mine"), refused, "{text:?}");
            }
        }
        assert!(matches!(
            add("[z-a]", "Mine"),
            Err(Malformed::Pattern(NotAPattern::Glob(_)))
        ));
        for text in [
            "a!",
            "[]]",
            "[[]",
            "[:a:]",
            "[a]:]",
            "[a!]",
            "a]",
            "...",
            &too_long[1..],
        ] {
            assert!(add(text, "Mine").is_ok(), "{text:?}");
        }
    }

    #[test]
    fn a_label_is_one_line() {
        let longest = "a".repeat(LONGEST_LABEL);
        assert!(add("docs/**", &longest).is_ok());
        for label in ["", " ", "a\nb", "a\tb", &format!("{longest}a")] {
            let refused = Err(Malformed::WatchedPathLabel);
            assert_eq!(add("docs/**", label), refused, "{label:?}");
        }
    }

    #[test]
    fn only_a_default_is_switched_and_no_default_is_added() {
        let jenkins = DefaultWatchedPath {
            pattern: "Jenkinsfile",
            label: "CI and release pipeline",
        };
        assert_eq!(add("Jenkinsfile", "Mine"), Err(Malformed::IsADefault));
        assert_eq!(
            converted(SentEdit::SwitchOff("Jenkinsfile".into())),
            Ok(WatchedPathEdit::SwitchOff(jenkins))
        );
        assert_eq!(
            converted(SentEdit::SwitchOn("Jenkinsfile".into())),
            Ok(WatchedPathEdit::SwitchOn(jenkins))
        );
        for (field, edit) in [
            ("switch_off", SentEdit::SwitchOff("jenkinsfile".into())),
            ("switch_on", SentEdit::SwitchOn(String::new())),
        ] {
            assert_eq!(converted(edit), Err(Malformed::NotADefault { field }));
        }
    }

    #[test]
    fn every_default_is_a_pattern_of_its_own() {
        let mut patterns: Vec<_> = DefaultWatchedPath::all()
            .map(|default| default.pattern)
            .collect();
        for pattern in &patterns {
            assert_eq!(check_pattern(pattern), Ok(()), "{pattern}");
        }
        let count = patterns.len();
        patterns.sort_unstable();
        patterns.dedup();
        assert_eq!((patterns.len(), count), (47, 47));
    }

    #[test]
    fn the_defaults_match_the_files_they_are_there_for() {
        for (path, label) in [
            (".github/workflows/ci.yml", "CI and release pipeline"),
            ("web/Dockerfile", "Deployment, hosting and infrastructure"),
            ("compose.yaml", "Deployment, hosting and infrastructure"),
            ("infra/.tf", "Deployment, hosting and infrastructure"),
            ("crates/brig/build.rs", "Scripts that run unasked"),
            ("LICENCE", "New dependencies and third-party code"),
            (
                "app/migrations/1.sql",
                "Database schema and bulk data changes",
            ),
            ("docs/AGENTS.md", "Agent, review and repository rules"),
            (
                "web/.env.local",
                "Secrets, cryptography and security controls",
            ),
        ] {
            let paths = WatchedPaths::default();
            let files = [path];
            let labels: Vec<_> = paths
                .matching(&files)
                .unwrap()
                .into_iter()
                .map(|found| found.label)
                .collect();
            assert_eq!(labels, [label], "{path}");
        }
        for path in ["Cargo.toml", "Makefile", "src/environment.rs", "a.sql"] {
            let paths = WatchedPaths::default();
            assert_eq!(paths.matching(&[path]).unwrap(), [], "{path}");
        }
    }

    #[test]
    fn each_pattern_that_matched_comes_with_its_label_and_files() {
        let paths = WatchedPaths {
            own: vec![
                WatchedPath {
                    pattern: "docs/agents/**".into(),
                    label: "What CLAUDE.md points to".into(),
                },
                WatchedPath {
                    pattern: "never".into(),
                    label: "Nothing".into(),
                },
            ],
            switched_off: vec!["**/build.rs".into()],
        };
        let files = [
            "docs/agents/b.md",
            "build.rs",
            "Jenkinsfile",
            "docs/agents/a.md",
            "src/lib.rs",
        ];
        let [b, _, jenkins, a, _] = &files;
        assert_eq!(
            paths.matching(&files).unwrap(),
            [
                WatchedPathMatch {
                    pattern: "Jenkinsfile",
                    label: "CI and release pipeline",
                    files: vec![jenkins],
                },
                WatchedPathMatch {
                    pattern: "docs/agents/**",
                    label: "What CLAUDE.md points to",
                    files: vec![b, a],
                },
            ]
        );
    }

    #[test]
    fn as_many_patterns_as_a_repository_may_have_compile_together() {
        for part in ["**/a/", "*?", "[a-z]", "é"] {
            let pattern = part.repeat(LONGEST_PATTERN / part.len() - 1) + "a";
            let own = vec![
                WatchedPath {
                    pattern,
                    label: "Mine".into(),
                };
                MOST_WATCHED_PATHS
            ];
            let paths = WatchedPaths {
                own,
                switched_off: vec![],
            };
            assert_eq!(paths.matching(&["b"]), Ok(vec![]), "{part}");
        }
    }

    fn path_matches(pattern: &[&str], path: &[&str]) -> bool {
        match (pattern, path) {
            ([], []) => true,
            (["**"], path) => !path.is_empty(),
            (["**", rest @ ..], path) => {
                (0..=path.len()).any(|skipped| path_matches(rest, &path[skipped..]))
            }
            ([part, pattern @ ..], [name, path @ ..]) => {
                part_matches(part.as_bytes(), name.as_bytes()) && path_matches(pattern, path)
            }
            _ => false,
        }
    }

    fn part_matches(part: &[u8], name: &[u8]) -> bool {
        match (part, name) {
            ([], []) => true,
            ([b'*', rest @ ..], name) => {
                (0..=name.len()).any(|skipped| part_matches(rest, &name[skipped..]))
            }
            ([b'?', part @ ..], [_, name @ ..]) => part_matches(part, name),
            ([b'[', from, b'-', to, b']', part @ ..], [byte, name @ ..]) => {
                (from..=to).contains(&byte) && part_matches(part, name)
            }
            ([expected, part @ ..], [byte, name @ ..]) => {
                expected == byte && part_matches(part, name)
            }
            _ => false,
        }
    }

    fn pattern() -> impl Strategy<Value = String> {
        let piece = sample::select(vec!["a", "b", "A", ".", "a.b", "*", "?", "[a-b]", "[--a]"]);
        let part = prop_oneof![
            2 => Just("**".to_owned()),
            5 => collection::vec(piece, 1..4).prop_map(|pieces| pieces.concat()),
        ];
        joined(part)
    }

    fn path() -> impl Strategy<Value = String> {
        joined("[abA.]{1,3}")
    }

    fn joined(part: impl Strategy<Value = String>) -> impl Strategy<Value = String> {
        let part = part.prop_filter("a step", |part| part != "." && part != "..");
        collection::vec(part, 1..5).prop_map(|parts| parts.join("/"))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        #[test]
        fn patterns_match_as_their_syntax_says(
            patterns in collection::vec(pattern(), 1..4),
            files in collection::vec(path(), 1..8),
        ) {
            let split = |text: &'_ str| text.split('/').map(str::to_owned).collect::<Vec<_>>();
            let does_match = |pattern: &str, file: &str| {
                let (pattern, file) = (split(pattern), split(file));
                let pattern: Vec<_> = pattern.iter().map(String::as_str).collect();
                let file: Vec<_> = file.iter().map(String::as_str).collect();
                path_matches(&pattern, &file)
            };
            let patterns: Vec<_> = patterns.iter().map(String::as_str).collect();
            let expected: Vec<(&str, Vec<&String>)> = patterns
                .iter()
                .map(|&pattern| {
                    let files = files.iter().filter(|file| does_match(pattern, file));
                    (pattern, files.collect())
                })
                .filter(|(_, files): &(_, Vec<_>)| !files.is_empty())
                .collect();
            let paths = only(&patterns);
            let found = paths.matching(&files).unwrap();
            let found: Vec<_> = found
                .into_iter()
                .map(|found| (found.pattern, found.files))
                .collect();
            prop_assert_eq!(found, expected);
        }

        #[test]
        fn a_refusal_is_all_that_comes_of_a_text_that_is_no_pattern(
            text in "([ab*?!^/.\\-\\[\\]{}\\\\é]|\\[:alpha:\\]){0,12}",
            file in path(),
        ) {
            if check_pattern(&text).is_ok() {
                let has_an_escape_or_a_brace = text.contains(['{', '}', '\\']);
                prop_assert!(!has_an_escape_or_a_brace);
                let is_match = matches(&text, &file);
                let crosses_directories = text.split('/').any(|part| part == "**");
                let parts = |path: &str| path.split('/').count();
                prop_assert!(!is_match || crosses_directories || parts(&text) == parts(&file));
            }
        }
    }
}
