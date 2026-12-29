use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};

use crate::exports::allowed_documentation;

const LIBRARIES: [&str; 4] = [
    "brig-board",
    "brig-coordinator",
    "brig-domain",
    "brig-proto",
];

pub type Position = (PathBuf, usize);
pub type Sources = BTreeMap<PathBuf, Source>;

pub struct Source {
    pub text: String,
    tokens: TokenStream,
}

impl Source {
    fn read(root: &Path, file: &Path) -> Result<Self> {
        let text = fs::read_to_string(root.join(file))
            .with_context(|| format!("could not read {}", file.display()))?;
        let tokens = text
            .parse()
            .map_err(|error: proc_macro2::LexError| unreadable(file, error.span(), &error))?;
        Ok(Self { text, tokens })
    }

    pub fn parse(&self, file: &Path) -> Result<syn::File> {
        syn::parse2(self.tokens.clone()).map_err(|error| unreadable(file, error.span(), &error))
    }

    fn line_at(&self, position: usize) -> usize {
        let before = self.text.bytes().take(position);
        before.filter(|byte| *byte == b'\n').count() + 1
    }
}

pub fn check(root: &Path) -> Result<()> {
    let mut sources = Sources::new();
    read_sources(root, Path::new(""), &mut sources)?;
    let mut allowed = BTreeSet::new();
    for library in LIBRARIES {
        let root_file = Path::new("crates").join(library).join("src/lib.rs");
        allowed.extend(allowed_documentation(&root_file, &sources)?);
    }
    let refused: Vec<String> = sources
        .iter()
        .flat_map(|(file, source)| refusals(file, source, &allowed))
        .collect();
    ensure!(
        refused.is_empty(),
        "hand-written Rust carries no comments, except `///` documentation on an item a library \
         crate exports and one `//!` paragraph at a library crate's root:\n{}",
        refused.join("\n")
    );
    Ok(())
}

fn read_sources(root: &Path, directory: &Path, sources: &mut Sources) -> Result<()> {
    let absolute = root.join(directory);
    if absolute.join("CACHEDIR.TAG").exists() {
        return Ok(());
    }
    let entries = fs::read_dir(&absolute)
        .with_context(|| format!("could not list {}", absolute.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = directory.join(entry.file_name());
        let kind = entry.file_type()?;
        let name = entry.file_name();
        let is_ours = name != "node_modules" && !name.to_string_lossy().starts_with('.');
        if kind.is_dir() && is_ours {
            read_sources(root, &path, sources)?;
        } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "rs") {
            let source = Source::read(root, &path)?;
            sources.insert(path, source);
        }
    }
    Ok(())
}

fn refusals(file: &Path, source: &Source, allowed: &BTreeSet<Position>) -> Vec<String> {
    let mut found: Vec<(usize, &str)> = comments(source)
        .into_iter()
        .map(|position| (source.line_at(position), "comment"))
        .collect();
    let mut documentation = Vec::new();
    collect_documentation(source.tokens.clone(), &mut documentation);
    found.extend(
        documentation
            .into_iter()
            .filter(|position| !allowed.contains(&(file.to_owned(), *position)))
            .map(|position| (source.line_at(position), "documentation")),
    );
    found.sort_unstable();
    found
        .chunk_by(|(line, kind), (next_line, next_kind)| next_line - line <= 1 && kind == next_kind)
        .filter_map(|run| run.first())
        .map(|(line, kind)| format!("{}:{line}: {kind}", file.display()))
        .collect()
}

fn comments(source: &Source) -> Vec<usize> {
    let mut tokens = Vec::new();
    collect_ranges(source.tokens.clone(), &mut tokens);
    tokens.push(source.text.len()..source.text.len());
    let mut found = Vec::new();
    let mut end = 0;
    for token in tokens {
        let mut position = end;
        let between = source.text.get(end..token.start).unwrap_or_default();
        for line in between.split_inclusive('\n') {
            if !line.trim().is_empty() {
                found.push(position);
            }
            position += line.len();
        }
        end = end.max(token.end);
    }
    found
}

fn collect_ranges(tokens: TokenStream, ranges: &mut Vec<Range<usize>>) {
    for token in tokens {
        if let TokenTree::Group(group) = token {
            ranges.push(group.span_open().byte_range());
            collect_ranges(group.stream(), ranges);
            ranges.push(group.span_close().byte_range());
        } else {
            ranges.push(token.span().byte_range());
        }
    }
}

fn collect_documentation(tokens: TokenStream, positions: &mut Vec<usize>) {
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        if let TokenTree::Group(group) = token {
            collect_documentation(group.stream(), positions);
        } else if is_punctuation(&token, '#') {
            tokens.next_if(|next| is_punctuation(next, '!'));
            if let Some(TokenTree::Group(group)) = tokens.peek()
                && sets_documentation(group)
            {
                positions.push(token.span().byte_range().start);
            }
        }
    }
}

fn sets_documentation(attribute: &Group) -> bool {
    let mut tokens = attribute.stream().into_iter();
    attribute.delimiter() == Delimiter::Bracket
        && matches!(tokens.next(), Some(TokenTree::Ident(name)) if name == "doc")
        && tokens
            .next()
            .is_some_and(|token| is_punctuation(&token, '='))
}

fn is_punctuation(token: &TokenTree, wanted: char) -> bool {
    matches!(token, TokenTree::Punct(found) if found.as_char() == wanted)
}

fn unreadable(
    file: &Path,
    span: proc_macro2::Span,
    error: &dyn std::error::Error,
) -> anyhow::Error {
    let line = span.start().line;
    anyhow!("{}:{line}: could not read as Rust: {error}", file.display())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const LIBRARY_ROOT: &str = "crates/brig-domain/src/lib.rs";

    fn refused(files: &[(&str, &str)]) -> Vec<String> {
        let directory = TempDir::new().unwrap();
        for (path, text) in files {
            let path = directory.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        match check(directory.path()) {
            Ok(()) => vec![],
            Err(error) => error
                .to_string()
                .lines()
                .skip(1)
                .map(str::to_owned)
                .collect(),
        }
    }

    fn assert_refused(files: &[(&str, &str)], expected: &[&str]) {
        assert_eq!(refused(files), expected);
    }

    fn assert_library_refused(text: &str, expected_lines: &[usize]) {
        let expected: Vec<String> = expected_lines
            .iter()
            .map(|line| format!("{LIBRARY_ROOT}:{line}: documentation"))
            .collect();
        assert_eq!(refused(&[(LIBRARY_ROOT, text)]), expected);
    }

    #[test]
    fn refuses_line_and_block_comments() {
        assert_refused(
            &[(
                "crates/brig/src/main.rs",
                "// first\nfn main() {\n    let x = 1; // second\n    /* third */\n}\n\n/* fourth\n   /* nested */\n*/\n//// fifth\n",
            )],
            &[
                "crates/brig/src/main.rs:1: comment",
                "crates/brig/src/main.rs:3: comment",
                "crates/brig/src/main.rs:7: comment",
            ],
        );
    }

    #[test]
    fn refuses_a_comment_at_every_depth_and_at_the_end_of_a_file() {
        assert_refused(
            &[(
                "crates/brig/src/main.rs",
                "macro_rules! m {\n    () => {\n        // inside\n    };\n}\nfn main() {\n    println!(\n        \"é\" /* between */\n    );\n}\n// last",
            )],
            &[
                "crates/brig/src/main.rs:3: comment",
                "crates/brig/src/main.rs:8: comment",
                "crates/brig/src/main.rs:11: comment",
            ],
        );
    }

    #[test]
    fn refuses_comments_in_tests_build_scripts_and_crates_beside_the_workspace() {
        assert_refused(
            &[
                ("crates/brig-proto/build.rs", "// a\nfn main() {}\n"),
                ("crates/brig-proto/tests/wire.rs", "\n// b\n"),
                (LIBRARY_ROOT, "#[cfg(test)]\nmod tests {\n    // c\n}\n"),
                ("fuzz/fuzz_targets/decode.rs", "/* d */\n"),
            ],
            &[
                "crates/brig-domain/src/lib.rs:3: comment",
                "crates/brig-proto/build.rs:1: comment",
                "crates/brig-proto/tests/wire.rs:2: comment",
                "fuzz/fuzz_targets/decode.rs:1: comment",
            ],
        );
    }

    #[test]
    fn accepts_text_that_only_looks_like_a_comment() {
        assert_refused(
            &[(
                "crates/brig/src/main.rs",
                "fn main() {\n    let _ = \"https://example.com /* no */ \\\" // no\";\n    let _ = r#\"\"// no\"#;\n    let _ = b\"// no\";\n    let _ = c\"/// no\";\n    let _ = ('/', '/', '\"', 4 / 2);\n    let _ = \"\n// no\n/// no\n\";\n}\n",
            )],
            &[],
        );
    }

    #[test]
    fn accepts_documentation_on_what_a_library_exports() {
        assert_library_refused(
            "/// A function.\n///\n/// Its second paragraph.\npub fn f() {}\n\
             /// A struct.\npub struct S {\n    /// A field.\n    pub a: u8,\n}\n\
             impl S {\n    /// A method.\n    pub fn m(&self) {}\n    /// A constant.\n    pub const C: u8 = 1;\n}\n\
             /// An enum.\npub enum E {\n    /// A variant.\n    V {\n        /// Its field.\n        a: u8,\n    },\n}\n\
             /// A trait.\npub trait T {\n    /// A required method.\n    fn t();\n}\n\
             /// A module.\npub mod inner {\n    /// A type.\n    pub type A = u8;\n}\n\
             /// A macro.\n#[macro_export]\nmacro_rules! m {\n    () => {};\n}\n",
            &[],
        );
    }

    #[test]
    fn never_requires_documentation() {
        assert_library_refused("pub fn f() {}\npub struct S;\n", &[]);
    }

    #[test]
    fn refuses_documentation_on_what_a_library_does_not_export() {
        assert_library_refused(
            "/// Private.\nfn f() {}\n\
             /// Of the crate.\npub(crate) struct S {\n    /// Out of reach.\n    pub a: u8,\n}\n\
             pub struct P {\n    /// A private field.\n    a: u8,\n}\n\
             impl P {\n    /// A private method.\n    fn m(&self) {}\n}\n\
             impl S {\n    /// A method of a private type.\n    pub fn m(&self) {}\n}\n\
             mod hidden {\n    /// Public, in a private module.\n    pub fn f() {}\n}\n\
             pub fn g() {\n    /// Inside a function.\n    pub fn h() {}\n}\n\
             /// A private macro.\nmacro_rules! m {\n    () => {};\n}\n\
             #[cfg(test)]\npub mod tests {\n    /// Only in tests.\n    pub fn f() {}\n}\n",
            &[1, 3, 5, 9, 13, 17, 21, 25, 28, 34],
        );
    }

    #[test]
    fn refuses_documentation_on_an_implementation_and_on_the_members_of_a_trait_implementation() {
        assert_library_refused(
            "pub struct S;\n/// An implementation.\nimpl S {}\n\
             impl Drop for S {\n    /// Already documented by the trait.\n    fn drop(&mut self) {}\n}\n",
            &[2, 5],
        );
    }

    #[test]
    fn refuses_documentation_in_any_form_but_three_slashes() {
        assert_library_refused(
            "/** A block. */\npub fn f() {}\n#[doc = \"An attribute.\"]\npub fn g() {}\n#[doc(hidden)]\npub fn h() {}\n",
            &[1, 3],
        );
    }

    #[test]
    fn follows_modules_into_their_files() {
        assert_refused(
            &[
                (
                    LIBRARY_ROOT,
                    "pub mod a;\nmod b;\n#[path = \"elsewhere.rs\"]\npub mod c;\n",
                ),
                (
                    "crates/brig-domain/src/a.rs",
                    "pub mod nested;\n/// Exported.\npub fn f() {}\n/// Private.\nfn g() {}\n",
                ),
                (
                    "crates/brig-domain/src/a/nested/mod.rs",
                    "/// Exported.\npub fn f() {}\n",
                ),
                (
                    "crates/brig-domain/src/b.rs",
                    "/// Out of reach.\npub fn f() {}\n",
                ),
                (
                    "crates/brig-domain/src/elsewhere.rs",
                    "/// Exported.\npub fn f() {}\n",
                ),
                (
                    "crates/brig-domain/src/orphan.rs",
                    "/// In no module.\npub fn f() {}\n",
                ),
            ],
            &[
                "crates/brig-domain/src/a.rs:4: documentation",
                "crates/brig-domain/src/b.rs:1: documentation",
                "crates/brig-domain/src/orphan.rs:1: documentation",
            ],
        );
    }

    #[test]
    fn follows_re_exports_out_of_private_modules() {
        assert_library_refused(
            "mod a {\n    /// Re-exported.\n    pub struct S;\n    impl S {\n        /// A method.\n        pub fn m() {}\n    }\n    /// Left behind.\n    pub struct L;\n}\n\
             mod b {\n    /// Re-exported by a glob.\n    pub fn f() {}\n    pub use super::c::Deep;\n}\n\
             mod c {\n    /// Re-exported twice.\n    pub struct Deep;\n    pub mod whole {\n        /// In a re-exported module.\n        pub fn f() {}\n    }\n}\n\
             use a::S;\nimpl S {\n    /// Another method.\n    pub fn n() {}\n}\n\
             /// A re-export.\npub use a::S as Renamed;\npub use self::{b::*, c::whole};\npub use std::fmt;\n",
            &[8],
        );
    }

    #[test]
    fn survives_modules_that_import_each_other() {
        assert_library_refused(
            "mod a {\n    pub use super::b::*;\n}\nmod b {\n    pub use super::a::*;\n    /// Exported.\n    pub fn f() {}\n}\npub use a::{f, missing};\n",
            &[],
        );
    }

    #[test]
    fn accepts_documentation_on_a_method_added_to_an_exported_generated_type() {
        assert_library_refused(
            "pub mod wire {\n    include!(concat!(env!(\"OUT_DIR\"), \"/wire.rs\"));\n}\nmod hidden {\n    include!(concat!(env!(\"OUT_DIR\"), \"/hidden.rs\"));\n}\n\
             impl wire::Request {\n    /// Exported.\n    pub fn f(&self) {}\n}\nimpl hidden::Request {\n    /// Out of reach.\n    pub fn f(&self) {}\n}\n",
            &[12],
        );
    }

    #[test]
    fn accepts_one_paragraph_at_the_root_of_a_library() {
        assert_library_refused(
            "//! One paragraph\n//! on two lines.\n\npub fn f() {}\n",
            &[],
        );
    }

    #[test]
    fn refuses_a_second_paragraph_at_the_root_of_a_library() {
        assert_library_refused("//! One.\n//!\n//! Two.\n", &[2]);
        assert_library_refused("//! One.\n\n//! Two.\n", &[3]);
    }

    #[test]
    fn refuses_a_paragraph_at_the_top_of_any_other_module() {
        assert_refused(
            &[
                (
                    LIBRARY_ROOT,
                    "pub mod a;\npub mod b {\n    //! Inline.\n}\n",
                ),
                ("crates/brig-domain/src/a.rs", "//! In a file.\n"),
            ],
            &[
                "crates/brig-domain/src/a.rs:1: documentation",
                "crates/brig-domain/src/lib.rs:3: documentation",
            ],
        );
    }

    #[test]
    fn refuses_all_documentation_in_programs_and_test_crates() {
        let text = "//! A paragraph.\n\n/// A function.\npub fn f() {}\n";
        for file in [
            "crates/brig/src/main.rs",
            "crates/brig-worker/src/main.rs",
            "crates/xtask/src/main.rs",
            "crates/brig-testkit/src/lib.rs",
            "crates/brig-domain/tests/rules.rs",
            "crates/brig-domain/build.rs",
        ] {
            assert_refused(
                &[(file, text)],
                &[
                    &format!("{file}:1: documentation"),
                    &format!("{file}:3: documentation"),
                ],
            );
        }
    }

    #[test]
    fn leaves_generated_code_schemas_packages_and_hidden_directories_alone() {
        assert_refused(
            &[
                (
                    "target/CACHEDIR.TAG",
                    "Signature: 8a477f597d28d172789f06886806bc55",
                ),
                (
                    "target/debug/build/brig-proto/out/wire.rs",
                    "// generated\n",
                ),
                (
                    "crates/brig-proto/proto/worker.proto",
                    "// A message.\nmessage M {}\n",
                ),
                (".scratch/prototype/src/main.rs", "// prototype\n"),
                ("board-tests/node_modules/a/src/lib.rs", "// a package\n"),
            ],
            &[],
        );
    }

    #[test]
    fn checks_a_module_that_is_named_target() {
        assert_refused(
            &[("crates/brig/src/target/mod.rs", "// hand-written\n")],
            &["crates/brig/src/target/mod.rs:1: comment"],
        );
    }

    #[test]
    fn names_the_file_and_line_of_text_that_is_not_rust() {
        let directory = TempDir::new().unwrap();
        fs::write(directory.path().join("broken.rs"), "fn f() {}\n}\n").unwrap();
        let message = check(directory.path()).unwrap_err().to_string();
        assert!(message.starts_with("broken.rs:2:"), "{message}");
    }
}
