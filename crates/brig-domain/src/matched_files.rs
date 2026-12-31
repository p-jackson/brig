use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::{NotAPattern, WatchedPaths};

/// The most files named for all the Watched Paths that match one Change.
pub const MOST_FILES_NAMED: usize = 200;
const LONGEST_PATH_AS_TEXT: usize = 1_024;

/// A Watched Path that matched files of a Change's own diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedPath {
    /// Its pattern, as it was then.
    pub pattern: String,
    /// Its label, as it was then.
    pub label: String,
    /// The first of the files it matched, by their paths as text of one line.
    pub files: Vec<String>,
    /// How many files it matched in all.
    pub matches: u64,
}

impl MatchedPath {
    /// Adds what earlier implement Moves on the same Change matched. The earlier files come first,
    /// up to [`MOST_FILES_NAMED`]. The number of matches counts each file once, and is a least
    /// number when either list was cut.
    pub fn add_earlier(&mut self, mut files: Vec<String>, matches: u64) {
        let later = std::mem::take(&mut self.files);
        let new: Vec<_> = later
            .into_iter()
            .filter(|file| !files.contains(file))
            .collect();
        let more = u64::try_from(new.len()).unwrap_or(u64::MAX);
        files.extend(new);
        files.truncate(MOST_FILES_NAMED);
        self.files = files;
        self.matches = self.matches.max(matches.saturating_add(more));
    }
}

impl WatchedPaths {
    /// The patterns that match any file of a listing, in which a zero byte ends each path. They name
    /// at most [`MOST_FILES_NAMED`] files among them.
    pub fn matched_in(&self, listing: &[u8]) -> Result<Vec<MatchedPath>, NotAPattern> {
        let files: Vec<&Path> = listing
            .split(|&byte| byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| Path::new(OsStr::from_bytes(path)))
            .collect();
        let found = self.matching(&files)?;
        let named = numbers_named(found.iter().map(|found| found.files.len()));
        Ok(found
            .iter()
            .zip(named)
            .map(|(found, named)| MatchedPath {
                pattern: found.pattern.into(),
                label: found.label.into(),
                files: found
                    .files
                    .iter()
                    .take(named)
                    .map(|path| as_text(path.as_os_str().as_bytes()))
                    .collect(),
                matches: u64::try_from(found.files.len()).unwrap_or(u64::MAX),
            })
            .collect())
    }
}

/// Cuts what several implement Moves found to [`MOST_FILES_NAMED`] files. Each Watched Path keeps
/// its first one for as long as there is room.
pub fn cut_files(found: &mut [MatchedPath]) {
    let named: Vec<usize> = numbers_named(found.iter().map(|found| found.files.len())).collect();
    for (found, named) in found.iter_mut().zip(named) {
        found.files.truncate(named);
    }
}

fn numbers_named(counts: impl ExactSizeIterator<Item = usize>) -> impl Iterator<Item = usize> {
    let mut firsts = MOST_FILES_NAMED;
    let mut spare = MOST_FILES_NAMED.saturating_sub(counts.len());
    counts.map(move |count| {
        let first = count.min(1).min(firsts);
        firsts -= first;
        let more = count.saturating_sub(1).min(spare);
        spare -= more;
        first + more
    })
}

fn as_text(path: &[u8]) -> String {
    let mut text = String::new();
    let path = path.get(..LONGEST_PATH_AS_TEXT + 4).unwrap_or(path);
    for chunk in path.utf8_chunks() {
        for character in chunk.valid().chars() {
            if matches!(character, '\'' | '"') {
                text.push(character);
            } else {
                text.extend(character.escape_debug());
            }
        }
        for byte in chunk.invalid() {
            text.push_str("\\x");
            text.extend(
                [byte >> 4, byte & 0xf]
                    .into_iter()
                    .filter_map(|digit| char::from_digit(digit.into(), 16)),
            );
        }
    }
    if text.len() > LONGEST_PATH_AS_TEXT {
        text.truncate(text.floor_char_boundary(LONGEST_PATH_AS_TEXT));
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WatchedPath;

    fn watching(patterns: &[&str]) -> WatchedPaths {
        WatchedPaths {
            own: patterns
                .iter()
                .map(|&pattern| WatchedPath {
                    pattern: pattern.into(),
                    label: "Mine".into(),
                })
                .collect(),
            switched_off: Vec::new(),
        }
    }

    fn listing(files: impl IntoIterator<Item = String>) -> Vec<u8> {
        files
            .into_iter()
            .flat_map(|file| (file + "\0").into_bytes())
            .collect()
    }

    #[test]
    fn the_files_named_are_cut_and_every_pattern_keeps_its_total() {
        let files = listing((0..300).map(|number| format!("src/{number:03}")));
        let found = watching(&["src/*", "src/29*", "none"])
            .matched_in(&files)
            .unwrap();
        let counts: Vec<_> = found
            .iter()
            .map(|found| (&*found.pattern, found.files.len(), found.matches))
            .collect();
        assert_eq!(counts, [("src/*", 199, 300), ("src/29*", 1, 10)]);
        assert_eq!(found[0].files[..2], ["src/000", "src/001"]);
        assert_eq!(found[1].files, ["src/290"]);
    }

    #[test]
    fn what_an_earlier_move_found_is_kept_and_counted_once() {
        let found = |files: &[&str]| MatchedPath {
            pattern: "a".into(),
            label: "Mine".into(),
            files: files.iter().map(|&file| file.into()).collect(),
            matches: u64::try_from(files.len()).unwrap(),
        };
        let mut later = found(&["b", "c"]);
        later.add_earlier(vec!["a".into(), "b".into()], 2);
        assert_eq!(later, found(&["a", "b", "c"]));
        let many: Vec<_> = (0..200).map(|number| number.to_string()).collect();
        later.add_earlier(many.clone(), 300);
        assert_eq!((later.files, later.matches), (many, 303));
    }

    #[test]
    fn what_several_moves_found_is_cut_to_the_same_number() {
        let found = |files: usize| MatchedPath {
            pattern: "a".into(),
            label: "Mine".into(),
            files: vec!["a".into(); files],
            matches: 500,
        };
        let mut several = vec![found(150), found(0), found(150), found(1)];
        cut_files(&mut several);
        let counts = several.iter().map(|found| found.files.len());
        assert_eq!(counts.collect::<Vec<_>>(), [150, 0, 48, 1]);
        let mut many = vec![found(2); 250];
        cut_files(&mut many);
        let named = many.iter().map(|found| found.files.len());
        assert_eq!(named.sum::<usize>(), MOST_FILES_NAMED);
    }

    #[test]
    fn a_path_is_one_line_of_text_whatever_it_holds() {
        for (path, expected) in [
            (&b"src/it's \"here\".rs"[..], "src/it's \"here\".rs"),
            ("src/café".as_bytes(), "src/café"),
            (b"a\nb\tc\x1b[2J", r"a\nb\tc\u{1b}[2J"),
            (b"a\\nb", r"a\\nb"),
            ("a\u{202e}b".as_bytes(), r"a\u{202e}b"),
            (b"a\xff\xfeb", r"a\xff\xfeb"),
        ] {
            assert_eq!(as_text(path), expected);
        }
        let long = as_text("é".repeat(4_000).as_bytes());
        assert_eq!(long, "é".repeat(512) + "…");
        let long = as_text(&[0xff; 4_000]);
        assert_eq!(long.len(), 1_024 + "…".len());
    }
}
