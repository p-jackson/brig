use pulldown_cmark::{
    Alignment, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd,
};

const MOST_NESTED: usize = 32;
const MOST_TABLE_CELLS: usize = 50_000;
const LONGEST_SUMMARY_LINE: usize = 160;

/// The HTML of a markdown document. Only the renderer makes one, so it is safe to put in a page as
/// it is, whatever the document held.
///
/// The only elements in it are `p`, `h3` to `h6`, `blockquote`, `ul`, `ol`, `li`, `pre`, `code`,
/// `em`, `strong`, `del`, `br`, `hr`, `img` and those of a table. The only attributes are `start`
/// on a list, `align` on a cell, and `src`, `alt` and `referrerpolicy` on an image. Everything else
/// the document held is escaped text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedMarkdown(String);

impl RenderedMarkdown {
    /// Renders a document. Raw HTML becomes text, a link becomes its text followed by its address,
    /// and so does an image whose address is not `https`. Tables stay text in a document that would
    /// have more cells than anyone reads, because a short text can ask for billions.
    #[must_use]
    pub fn of(text: &str) -> Self {
        let mut writer = Writer::default();
        for event in events(text) {
            writer.write(event);
        }
        Self(writer.html)
    }

    /// The HTML.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The first line of the summary that a document opens with, as plain text that is not escaped. A
/// long one is cut, and a heading is passed over unless there is nothing else. The start of the
/// document is enough to find it.
#[must_use]
pub fn summary_line(opening: &str) -> String {
    let mut heading = String::new();
    let mut found = String::new();
    let mut addresses = Vec::new();
    for event in events(opening) {
        match event {
            Event::Start(tag) if is_inline(tag.to_end()) => addresses.extend(address_in(&tag)),
            Event::End(TagEnd::Link | TagEnd::Image) => {
                found.push_str(&after_its_text(addresses.pop()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if heading.is_empty() {
                    heading.clone_from(&found);
                }
                found.clear();
            }
            Event::Start(_) => {
                if !found.trim().is_empty() {
                    break;
                }
            }
            Event::End(tag) => {
                if !is_inline(tag) && !found.trim().is_empty() {
                    break;
                }
            }
            event => found.push_str(&text_in(event)),
        }
    }
    if found.trim().is_empty() {
        found = heading;
    }
    let mut line = found.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(LONGEST_SUMMARY_LINE) {
        line.truncate(end);
        line.truncate(line.trim_end().len());
        line.push('…');
    }
    line.chars().map(shown).collect()
}

fn events(text: &str) -> Parser<'_> {
    let mut options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    options.set(Options::ENABLE_TABLES, has_few_table_cells(text));
    Parser::new_ext(text, options)
}

fn has_few_table_cells(text: &str) -> bool {
    let is_between_columns = |line: &str| {
        let mut characters = line.chars();
        line.contains('|')
            && characters.all(|each| matches!(each, '|' | '-' | ':' | '>' | ' ' | '\t'))
    };
    let (mut columns, mut cells) = (0, 0);
    for line in text.split(['\n', '\r']) {
        if line.trim_matches([' ', '\t']).is_empty() {
            columns = 0;
        } else if is_between_columns(line) {
            columns = columns.max(line.matches('|').count() + 1);
        }
        cells += columns;
    }
    cells <= MOST_TABLE_CELLS
}

fn is_inline(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
}

fn address_in<'a>(tag: &Tag<'a>) -> Option<CowStr<'a>> {
    match tag {
        Tag::Link {
            link_type: LinkType::Autolink | LinkType::Email,
            ..
        } => Some("".into()),
        Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => Some(dest_url.clone()),
        _ => None,
    }
}

fn after_its_text(address: Option<CowStr<'_>>) -> String {
    match address {
        Some(address) if !address.is_empty() => format!(" ({address})"),
        _ => String::new(),
    }
}

fn text_in(event: Event<'_>) -> CowStr<'_> {
    match event {
        Event::Text(text)
        | Event::Code(text)
        | Event::Html(text)
        | Event::InlineHtml(text)
        | Event::InlineMath(text)
        | Event::DisplayMath(text)
        | Event::FootnoteReference(text) => text,
        Event::TaskListMarker(true) => "☑ ".into(),
        Event::TaskListMarker(false) => "☐ ".into(),
        Event::SoftBreak | Event::HardBreak => "\n".into(),
        Event::Rule | Event::Start(_) | Event::End(_) => "".into(),
    }
}

fn is_misleading(character: char) -> bool {
    let changes_direction = matches!(
        character,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    );
    changes_direction || character.is_control() && !matches!(character, '\n' | '\t')
}

fn shown(character: char) -> char {
    if is_misleading(character) {
        char::REPLACEMENT_CHARACTER
    } else {
        character
    }
}

fn is_https(address: &str) -> bool {
    let scheme = address.get(.."https://".len());
    scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && !address.contains(|each: char| each.is_whitespace() || is_misleading(each))
}

#[derive(Default)]
struct Writer<'a> {
    html: String,
    nested: usize,
    addresses: Vec<CowStr<'a>>,
    images: usize,
    alt: String,
    alignments: Vec<Alignment>,
    column: usize,
    is_in_table_head: bool,
}

impl<'a> Writer<'a> {
    fn write(&mut self, event: Event<'a>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Rule => self.tag("<hr>"),
            Event::Code(text) => {
                self.tag("<code>");
                self.text(&text);
                self.tag("</code>");
            }
            Event::HardBreak => self.tag("<br>"),
            event => self.text(&text_in(event)),
        }
    }

    fn start(&mut self, tag: Tag<'a>) {
        self.addresses.extend(address_in(&tag));
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.tag("<p>"),
            Tag::Heading { level, .. } => self.tag(match level {
                HeadingLevel::H1 => "<h3>",
                HeadingLevel::H2 => "<h4>",
                HeadingLevel::H3 => "<h5>",
                HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => "<h6>",
            }),
            Tag::BlockQuote(_) => self.open("<blockquote>"),
            Tag::CodeBlock(_) => self.tag("<pre><code>"),
            Tag::List(None) => self.open("<ul>"),
            Tag::List(Some(first)) => self.open(&format!("<ol start=\"{first}\">")),
            Tag::Item => self.open("<li>"),
            Tag::Emphasis => self.open("<em>"),
            Tag::Strong => self.open("<strong>"),
            Tag::Strikethrough => self.open("<del>"),
            Tag::Table(alignments) => {
                self.alignments = alignments;
                self.tag("<table>");
            }
            Tag::TableHead => {
                self.is_in_table_head = true;
                self.column = 0;
                self.tag("<thead><tr>");
            }
            Tag::TableRow => {
                self.column = 0;
                self.tag("<tr>");
            }
            Tag::TableCell => self.start_of_cell(),
            Tag::Image { .. } => self.images += 1,
            Tag::Link { .. }
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.tag("</p>"),
            TagEnd::Heading(level) => self.tag(match level {
                HeadingLevel::H1 => "</h3>",
                HeadingLevel::H2 => "</h4>",
                HeadingLevel::H3 => "</h5>",
                HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => "</h6>",
            }),
            TagEnd::BlockQuote(_) => self.close("</blockquote>"),
            TagEnd::CodeBlock => self.tag("</code></pre>"),
            TagEnd::List(false) => self.close("</ul>"),
            TagEnd::List(true) => self.close("</ol>"),
            TagEnd::Item => self.close("</li>"),
            TagEnd::Emphasis => self.close("</em>"),
            TagEnd::Strong => self.close("</strong>"),
            TagEnd::Strikethrough => self.close("</del>"),
            TagEnd::Table => self.tag("</tbody></table>"),
            TagEnd::TableHead => {
                self.is_in_table_head = false;
                self.tag("</tr></thead><tbody>");
            }
            TagEnd::TableRow => self.tag("</tr>"),
            TagEnd::TableCell if self.is_in_table_head => self.tag("</th>"),
            TagEnd::TableCell => self.tag("</td>"),
            TagEnd::Image => self.end_of_image(),
            TagEnd::Link => {
                let address = after_its_text(self.addresses.pop());
                self.text(&address);
            }
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::MetadataBlock(_) => {}
        }
    }

    fn start_of_cell(&mut self) {
        self.tag(if self.is_in_table_head { "<th" } else { "<td" });
        self.tag(match self.alignments.get(self.column) {
            Some(Alignment::Left) => " align=\"left\">",
            Some(Alignment::Center) => " align=\"center\">",
            Some(Alignment::Right) => " align=\"right\">",
            Some(Alignment::None) | None => ">",
        });
        self.column += 1;
    }

    fn end_of_image(&mut self) {
        let address = self.addresses.pop().unwrap_or("".into());
        self.images -= 1;
        if self.images > 0 {
            self.text(&after_its_text(Some(address)));
            return;
        }
        let alt = std::mem::take(&mut self.alt);
        if is_https(&address) {
            self.tag("<img src=\"");
            self.text(&address);
            self.tag("\" alt=\"");
            self.text(&alt);
            self.tag("\" referrerpolicy=\"no-referrer\">");
        } else {
            self.text(&alt);
            self.text(&after_its_text(Some(address)));
        }
    }

    fn open(&mut self, tag: &str) {
        self.nested += 1;
        if self.nested <= MOST_NESTED {
            self.tag(tag);
        }
    }

    fn close(&mut self, tag: &str) {
        if self.nested <= MOST_NESTED {
            self.tag(tag);
        }
        self.nested -= 1;
    }

    fn tag(&mut self, tag: &str) {
        if self.images == 0 {
            self.html.push_str(tag);
        }
    }

    fn text(&mut self, text: &str) {
        if self.images > 0 {
            self.alt.push_str(text);
            return;
        }
        for character in text.chars() {
            match character {
                '&' => self.html.push_str("&amp;"),
                '<' => self.html.push_str("&lt;"),
                '>' => self.html.push_str("&gt;"),
                '"' => self.html.push_str("&quot;"),
                '\'' => self.html.push_str("&#39;"),
                character => self.html.push(shown(character)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_rendered(cases: &[(&str, &str)]) {
        for (text, expected) in cases {
            assert_eq!(RenderedMarkdown::of(text).as_str(), *expected, "{text:?}");
        }
    }

    #[test]
    fn a_document_keeps_its_structure() {
        assert_rendered(&[
            (
                "# A\n\n## B\n\n### C\n\n#### D\n\n###### E",
                "<h3>A</h3><h4>B</h4><h5>C</h5><h6>D</h6><h6>E</h6>",
            ),
            (
                "- *a*\n- **b**\n\n4. c\n5. d",
                "<ul><li><em>a</em></li><li><strong>b</strong></li></ul>\
                 <ol start=\"4\"><li>c</li><li>d</li></ol>",
            ),
            (
                "> a\\\n> b\n> c\n\n---",
                "<blockquote><p>a<br>b\nc</p></blockquote><hr>",
            ),
            (
                "`a < b`\n\n```rust onclick=x\n<b>\n```",
                "<p><code>a &lt; b</code></p><pre><code>&lt;b&gt;\n</code></pre>",
            ),
            (
                "~~a~~\n\n- [ ] b\n- [x] c",
                "<p><del>a</del></p><ul><li>☐ b</li><li>☑ c</li></ul>",
            ),
            (
                "a|b|c|d\n-|:-|:-:|-:\n1|2|3",
                "<table><thead><tr><th>a</th><th align=\"left\">b</th>\
                 <th align=\"center\">c</th><th align=\"right\">d</th></tr></thead><tbody>\
                 <tr><td>1</td><td align=\"left\">2</td><td align=\"center\">3</td>\
                 <td align=\"right\"></td></tr></tbody></table>",
            ),
        ]);
    }

    #[test]
    fn raw_html_is_text() {
        assert_rendered(&[
            (
                "<script>alert('&amp;')</script>",
                "<p>&lt;script&gt;alert(&#39;&amp;amp;&#39;)&lt;/script&gt;</p>",
            ),
            (
                "a <b onclick=\"x\">b</b> <!-- c -->",
                "<p>a &lt;b onclick=&quot;x&quot;&gt;b&lt;/b&gt; &lt;!-- c --&gt;</p>",
            ),
            (
                "<!DOCTYPE html>\n<?php ?>\n<![CDATA[x]]>",
                "<p>&lt;!DOCTYPE html&gt;\n</p><p>&lt;?php ?&gt;\n</p>\
                 <p>&lt;![CDATA[x]]&gt;</p>",
            ),
            (
                "&lt;b&gt; &#60;b&#62; &quot;",
                "<p>&lt;b&gt; &lt;b&gt; &quot;</p>",
            ),
        ]);
    }

    #[test]
    fn a_link_is_its_text_and_its_address() {
        assert_rendered(&[
            (
                "[*a*](javascript:alert(1) \"<b>\")",
                "<p><em>a</em> (javascript:alert(1))</p>",
            ),
            (
                "[a][r] [r][] [r]\n\n[r]: https://a.example/?b&c \"d\"",
                "<p>a (https://a.example/?b&amp;c) r (https://a.example/?b&amp;c) \
                 r (https://a.example/?b&amp;c)</p>",
            ),
            (
                "<https://a.example> <ada@a.example> https://b.example",
                "<p>https://a.example ada@a.example https://b.example</p>",
            ),
            ("[a]() [](b)", "<p>a  (b)</p>"),
            ("[[a]] [^1]\n\n[^1]: b", "<p>[[a]] ^1 (b)</p>"),
        ]);
    }

    #[test]
    fn an_image_is_kept_only_when_its_address_is_https() {
        let image = |address: &str, alt: &str| {
            format!("<p><img src=\"{address}\" alt=\"{alt}\" referrerpolicy=\"no-referrer\"></p>")
        };
        assert_rendered(&[
            (
                "![a *b* <i>\"](https://a.example/b.png?c=\"&d \"title\")",
                &image(
                    "https://a.example/b.png?c=&quot;&amp;d",
                    "a b &lt;i&gt;&quot;",
                ),
            ),
            ("![a](HTTPS://a.example)", &image("HTTPS://a.example", "a")),
            (
                "![a ![b](https://b.example) [c](http://c.example)](https://a.example)",
                &image(
                    "https://a.example",
                    "a b (https://b.example) c (http://c.example)",
                ),
            ),
            (
                "[![a](https://a.example)](https://b.example)",
                &image("https://a.example", "a").replace("</p>", " (https://b.example)</p>"),
            ),
        ]);
        for address in [
            "http://a.example",
            "//a.example",
            "/tasks",
            "https:a.example",
            "https:/a.example",
            "javascript:x",
            "data:image/svg+xml,x",
            "&#9;https://a.example",
            "ht&#10;tps://a.example",
            "https://a.example/&#10;x",
            "https://a.example/&#x202e;x",
            "é://a.example",
        ] {
            for image in [
                format!("![a](<{address}>)"),
                format!("![a]\n\n[a]: <{address}>"),
            ] {
                let html = RenderedMarkdown::of(&image).0;
                assert!(!html.contains("<img"), "{html}");
                assert!(html.starts_with("<p>a ("), "{html}");
            }
        }
    }

    #[test]
    fn what_would_change_the_order_of_the_text_is_shown_as_a_mark() {
        assert_rendered(&[
            (
                "a\u{202e}b\u{2069}&#x202b;&#8;&#0;\u{7f}",
                "<p>a\u{fffd}b\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}</p>",
            ),
            ("שלום\u{200f}", "<p>שלום\u{200f}</p>"),
        ]);
        assert_eq!(summary_line("- a\u{202e}b&#8;"), "a\u{fffd}b\u{fffd}");
    }

    #[test]
    fn nesting_stops_and_the_text_goes_on() {
        for (text, tag) in [
            (">".repeat(100_000) + " deep", "<blockquote>"),
            ("- ".repeat(100) + "deep", "<ul>"),
            ("*a ".repeat(1_000) + "deep" + &" a*".repeat(1_000), "<em>"),
        ] {
            let html = RenderedMarkdown::of(&text).0;
            assert!((16..=32).contains(&html.matches(tag).count()), "{html}");
            let closing = tag.replace('<', "</");
            assert_eq!(html.matches(tag).count(), html.matches(&closing).count());
            assert!(html.contains("deep"), "{html}");
        }
    }

    #[test]
    fn tables_that_would_fill_the_memory_stay_text() {
        let table = |columns: usize, rows: usize| {
            let line = |cell: &str| cell.repeat(columns) + "\n";
            line("a|") + &line("-|") + &"b\n".repeat(rows) + "\n"
        };
        let is_a_table = |text: &str| RenderedMarkdown::of(text).0.contains("<table>");
        assert!(is_a_table(&table(8, 1_000)));
        let many = table(400, 400).repeat(400);
        assert!(!is_a_table(&many));
        assert!(!is_a_table(&format!(
            "- a\n\n{}",
            many.replace('\n', "\n\t")
        )));
        let narrower_row = table(400, 400).replacen("b\n", "-|\n", 1);
        assert!(!is_a_table(&narrower_row));
    }

    #[test]
    fn the_summary_line_is_the_first_line_that_is_not_a_heading() {
        let long = "a ".repeat(200);
        let cut = format!("{}…", long.get(..159).unwrap());
        for (text, expected) in [
            ("- One\n- Two", "One"),
            (
                "# Plan\n\n- **One** `x`\n  and more\n- Two",
                "One x and more",
            ),
            ("- One\n  - Two", "One"),
            ("One\n\nTwo", "One"),
            ("# Plan\n\n## More", "Plan"),
            ("- [x] [a](http://b) <b>", "☑ a (http://b) <b>"),
            ("- ![a](https://b)", "a (https://b)"),
            ("a|b\n-|-\nc|d", "a"),
            ("---\n\n[r]: x", ""),
            (&long, &cut),
        ] {
            assert_eq!(summary_line(text), expected, "{text:?}");
        }
    }
}
