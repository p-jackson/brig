const LONGEST_NAME: usize = 48;

/// A text that is not the name of anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a name is 1 to {LONGEST_NAME} bytes of lower-case letters, digits and `-`, starting with a \
     letter"
)]
pub struct NotAName;

pub fn has_the_shape_of_a_name(text: &str, longest: usize) -> bool {
    text.len() <= longest
        && text.starts_with(|first: char| first.is_ascii_lowercase())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

pub fn checked_name(text: &str) -> Result<String, NotAName> {
    if has_the_shape_of_a_name(text, LONGEST_NAME) {
        Ok(text.to_owned())
    } else {
        Err(NotAName)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_letters_digits_and_hyphens_after_a_letter() {
        let longest = "a".repeat(48);
        for name in ["a", "z9", "web-site-2", "a-", &longest] {
            assert_eq!(checked_name(name).unwrap(), name);
        }
    }

    #[test]
    fn anything_else_is_not_a_name() {
        let too_long = "a".repeat(49);
        for text in [
            "", "-a", "9a", "Web", "wEb", "we b", "web_site", "web.site", "web\n", "wéb", "é",
            &too_long,
        ] {
            assert_eq!(checked_name(text), Err(NotAName), "{text:?}");
        }
    }
}
