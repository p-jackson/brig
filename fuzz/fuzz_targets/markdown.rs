#![no_main]

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use ammonia::{Builder, UrlRelative};
use brig_domain::{RenderedMarkdown, summary_line};
use libfuzzer_sys::fuzz_target;

const IMAGE: &str = "<img src=\"";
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
            "strong",
            "table",
            "tbody",
            "td",
            "th",
            "thead",
            "tr",
            "ul",
        ]))
        .tag_attributes(HashMap::from([("ol", HashSet::from(["start"]))]))
        .tag_attribute_values(HashMap::from([
            (
                "img",
                HashMap::from([("referrerpolicy", HashSet::from(["no-referrer"]))]),
            ),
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
        replaced.extend([IMAGE, "https://a.example/\"", rest]);
    }
    replaced
}

fn with_quotes_unescaped(html: &str) -> String {
    html.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
}

fuzz_target!(|text: &str| {
    let rendered = RenderedMarkdown::of(text);
    let rendered = with_the_same_address_on_every_image(rendered.as_str());
    let cleaned = ALLOWED.clean(&rendered).to_string();
    assert_eq!(
        with_quotes_unescaped(&cleaned),
        with_quotes_unescaped(&rendered)
    );
    let line = summary_line(text);
    assert!(line.chars().count() <= LONGEST_LINE);
    assert!(!line.contains(char::is_control));
});
