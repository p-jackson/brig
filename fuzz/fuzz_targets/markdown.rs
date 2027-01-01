#![no_main]

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use ammonia::{Builder, UrlRelative};
use brig_domain::{AttachmentId, RenderedMarkdown, summary_line, unformatted};
use libfuzzer_sys::fuzz_target;

const IMAGE: &str = " src=\"";
const LONGEST_LINE: usize = 161;

static ALLOWED: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut allowed = Builder::empty();
    allowed
        .tags(HashSet::from([
            "blockquote",
            "br",
            "code",
            "del",
            "em",
            "h3",
            "h4",
            "h5",
            "h6",
            "hr",
            "img",
            "li",
            "ol",
            "p",
            "pre",
            "small",
            "strong",
            "table",
            "tbody",
            "td",
            "th",
            "thead",
            "tr",
            "ul",
        ]))
        .generic_attributes(HashSet::from(["id"]))
        .tag_attributes(HashMap::from([("ol", HashSet::from(["start"]))]))
        .tag_attribute_values(HashMap::from([
            (
                "img",
                HashMap::from([("referrerpolicy", HashSet::from(["no-referrer"]))]),
            ),
            ("ol", HashMap::from([("data-wide", HashSet::from([""]))])),
            (
                "td",
                HashMap::from([("align", HashSet::from(["left", "center", "right"]))]),
            ),
            (
                "th",
                HashMap::from([("align", HashSet::from(["left", "center", "right"]))]),
            ),
        ]))
        .add_tag_attributes("img", ["alt", "src"])
        .url_schemes(HashSet::from(["https"]))
        .url_relative(UrlRelative::Deny)
        .link_rel(None);
    allowed
});

fn with_the_same_address_on_every_image(html: &str) -> String {
    let mut parts = html.split(IMAGE);
    let mut replaced = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (address, rest) = part.split_once('"').unwrap_or_default();
        assert!(address.to_ascii_lowercase().starts_with("https://"));
        assert!(!address.contains(|each: char| each.is_whitespace() || each.is_control()));
        assert!(rest.starts_with(" alt=\"\" referrerpolicy=\"no-referrer\">"));
        replaced.extend([IMAGE, "https://a.example/\"", rest]);
    }
    replaced
}

fn without_ids(html: &str) -> String {
    let mut parts = html.split(" id=\"d");
    let mut left = parts.next().unwrap_or_default().to_owned();
    for (at, part) in parts.enumerate() {
        let (number, rest) = part.split_once('"').unwrap_or_default();
        assert_eq!(number, (at + 1).to_string());
        assert!(left.ends_with(|each: char| each.is_ascii_alphanumeric()));
        left.push_str(rest);
    }
    let elements = left.matches('<').count() - left.matches("</").count();
    assert_eq!(elements, html.matches(" id=\"d").count());
    left
}

fn text_of(html: &str) -> String {
    let mut parts = html.split('<');
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        text.push_str(part.split_once('>').unwrap_or_default().1);
    }
    with_quotes_unescaped(&text)
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn assert_no_letter_is_lost(text: &str, html: &str) {
    let has_letters_that_are_marks = ["&", "][", "[x]", "[X]"];
    if has_letters_that_are_marks
        .iter()
        .any(|each| text.contains(each))
    {
        return;
    }
    let mut shown = HashMap::<char, usize>::new();
    for letter in text_of(html).chars() {
        *shown.entry(letter).or_default() += 1;
    }
    for letter in text.chars().filter(|each| each.is_alphabetic()) {
        let left = shown.entry(letter).or_default();
        assert!(*left > 0, "a letter of the document is not shown");
        *left -= 1;
    }
}

fn with_quotes_unescaped(html: &str) -> String {
    html.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
}

fn changes_direction(character: char) -> bool {
    matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fuzz_target!(|text: &str| {
    let rendered = RenderedMarkdown::of(text);
    assert_no_letter_is_lost(text, rendered.as_str());
    let among_others = RenderedMarkdown::of_one_among_others(text, AttachmentId(7));
    let expected = rendered.as_str().replace(" id=\"d", " id=\"d7-");
    assert_eq!(among_others.as_str(), expected);
    let rendered = with_the_same_address_on_every_image(&without_ids(rendered.as_str()));
    let cleaned = ALLOWED.clean(&rendered).to_string();
    assert_eq!(
        with_quotes_unescaped(&cleaned),
        with_quotes_unescaped(&rendered)
    );
    let line = summary_line(text);
    assert!(line.chars().count() <= LONGEST_LINE);
    assert!(!line.contains(char::is_control));
    let shown = unformatted(text);
    assert_eq!(shown.chars().count(), text.chars().count());
    assert!(!shown.contains(changes_direction));
    assert_eq!(unformatted(&shown), shown);
});
