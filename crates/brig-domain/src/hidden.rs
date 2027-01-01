use std::fmt::Write;

const DRAWN_AS_EMOJI: char = '\u{fe0f}';

/// A text that is no markdown, with each character that a browser draws as nothing, or that would
/// change the order of the text around it, written out as its code point, such as `[U+200B]`.
/// Newline and tab stay as they are, and so does the character that has a sign drawn as an emoji,
/// straight after a sign that would not be drawn as one without it.
#[must_use]
pub fn with_hidden_shown(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for (character, is_hidden) in characters(text) {
        if is_hidden {
            let _ = write!(shown, "[U+{:04X}]", u32::from(character));
        } else {
            shown.push(character);
        }
    }
    shown
}

pub fn without_hidden(text: &str) -> String {
    let shown =
        characters(text).filter(|&(character, is_hidden)| !is_hidden && !character.is_control());
    shown.map(|(character, _)| character).collect()
}

fn characters(text: &str) -> impl Iterator<Item = (char, bool)> {
    let mut before = None;
    text.chars().map(move |character| {
        let is_drawn = character == DRAWN_AS_EMOJI && before.is_some_and(is_a_sign_until_drawn);
        before = Some(character);
        (character, is_hidden(character) && !is_drawn)
    })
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

const fn is_a_sign_until_drawn(character: char) -> bool {
    matches!(
        character,
        '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}'
            | '\u{2194}'..='\u{2199}' | '\u{21a9}'..='\u{21aa}' | '\u{2328}' | '\u{23cf}'
            | '\u{23ed}'..='\u{23ef}' | '\u{23f1}'..='\u{23f2}' | '\u{23f8}'..='\u{23fa}'
            | '\u{24c2}' | '\u{25aa}'..='\u{25ab}' | '\u{25b6}' | '\u{25c0}'
            | '\u{25fb}'..='\u{25fc}' | '\u{2600}'..='\u{2604}' | '\u{260e}' | '\u{2611}'
            | '\u{2618}' | '\u{261d}' | '\u{2620}' | '\u{2622}'..='\u{2623}' | '\u{2626}'
            | '\u{262a}' | '\u{262e}'..='\u{262f}' | '\u{2638}'..='\u{263a}' | '\u{2640}'
            | '\u{2642}' | '\u{265f}'..='\u{2660}' | '\u{2663}' | '\u{2665}'..='\u{2666}'
            | '\u{2668}' | '\u{267b}' | '\u{267e}' | '\u{2692}' | '\u{2694}'..='\u{2697}'
            | '\u{2699}' | '\u{269b}'..='\u{269c}' | '\u{26a0}' | '\u{26a7}'
            | '\u{26b0}'..='\u{26b1}' | '\u{26c8}' | '\u{26cf}' | '\u{26d1}' | '\u{26d3}'
            | '\u{26e9}' | '\u{26f0}'..='\u{26f1}' | '\u{26f4}' | '\u{26f7}'..='\u{26f9}'
            | '\u{2702}' | '\u{2708}'..='\u{2709}' | '\u{270c}'..='\u{270d}' | '\u{270f}'
            | '\u{2712}' | '\u{2714}' | '\u{2716}' | '\u{271d}' | '\u{2721}'
            | '\u{2733}'..='\u{2734}' | '\u{2744}' | '\u{2747}' | '\u{2763}'..='\u{2764}'
            | '\u{27a1}' | '\u{2934}'..='\u{2935}' | '\u{2b05}'..='\u{2b07}' | '\u{3030}'
            | '\u{303d}' | '\u{3297}' | '\u{3299}' | '\u{1f321}' | '\u{1f336}' | '\u{1f37d}'
            | '\u{1f3f7}' | '\u{1f441}' | '\u{1f4fd}' | '\u{1f56f}'..='\u{1f570}'
            | '\u{1f577}' | '\u{1f587}' | '\u{1f5a5}' | '\u{1f5a8}'
            | '\u{1f5b1}'..='\u{1f5b2}' | '\u{1f5bc}' | '\u{1f5c2}'..='\u{1f5c4}'
            | '\u{1f5d1}'..='\u{1f5d3}' | '\u{1f5dc}'..='\u{1f5de}' | '\u{1f5e8}'
            | '\u{1f5f3}' | '\u{1f5fa}' | '\u{1f6e0}'..='\u{1f6e2}'
    )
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

    #[test]
    fn a_sign_drawn_as_an_emoji_stays_one_and_nothing_else_hides_beside_it() {
        let text = "\u{26a0}\u{fe0f} \u{2714}\u{fe0f} \u{1f5a5}\u{fe0f} \u{1f600}";
        assert_eq!(with_hidden_shown(text), text);
        assert_eq!(
            with_hidden_shown(
                "a\u{fe0f} 1\u{fe0f} \u{1f600}\u{fe0f} \u{26a0}\u{fe0f}\u{fe0f} \u{26a0}\u{fe0e} \
                 \u{1f600}\u{200d}\u{1f600}"
            ),
            "a[U+FE0F] 1[U+FE0F] \u{1f600}[U+FE0F] \u{26a0}\u{fe0f}[U+FE0F] \u{26a0}[U+FE0E] \
             \u{1f600}[U+200D]\u{1f600}"
        );
    }
}
