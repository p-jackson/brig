const LONGEST_KEY: usize = 32;

pub fn is_key(key: &str) -> bool {
    key.len() <= LONGEST_KEY
        && key.starts_with(|first: char| first.is_ascii_lowercase())
        && key
            .chars()
            .all(|each| matches!(each, 'a'..='z' | '0'..='9' | '-'))
}
