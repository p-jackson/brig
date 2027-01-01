use std::fmt::Write;

/// A text that is no markdown, with each character that a browser draws as nothing, or that would
/// change the order of the text around it, written out as its code point, such as `[U+200B]`.
/// Newline and tab stay as they are.
#[must_use]
pub fn with_hidden_shown(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for character in text.chars() {
        if is_hidden(character) {
            let _ = write!(shown, "[U+{:04X}]", u32::from(character));
        } else {
            shown.push(character);
        }
    }
    shown
}

fn is_hidden(character: char) -> bool {
    match character {
        '\n' | '\t' => false,
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'..='\u{1160}'
        | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}' => true,
        other => other.is_control(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_drawn_as_nothing_is_written_out_and_the_rest_stays() {
        let text = "Which key?\n\t\u{2018}a\u{2019} \u{e9} \u{1f600} <b>[U+200B]";
        assert_eq!(with_hidden_shown(text), text);
        assert_eq!(
            with_hidden_shown("a\u{200b}b\u{202e}c\u{feff}\u{1b}\u{e0041}\u{2800}"),
            "a[U+200B]b[U+202E]c[U+FEFF][U+001B][U+E0041][U+2800]"
        );
    }
}
