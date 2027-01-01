use std::borrow::Cow;
use std::ops::Range;

use pulldown_cmark::{
    Alignment, CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, OffsetIter, Options, Parser,
    Tag, TagEnd,
};

use crate::AttachmentId;

const SHOWS_IMAGES: bool = true;
const MOST_NESTED: usize = 32;
const MOST_ELEMENTS: usize = 20_000;
const LAST_NARROW_NUMBER: u64 = 99;
const MOST_LINES: usize = 50_000;
const LINES_IN_A_PIECE: usize = 500;
const LONGEST_SUMMARY_LINE: usize = 160;

/// The HTML of a markdown document. Only the renderer makes one, so it is safe to put in a page,
/// whatever the document held.
///
/// The only elements in it are `p`, `h3` to `h6`, `blockquote`, `ul`, `ol`, `li`, `pre`, `code`,
/// `small`, `em`, `strong`, `del`, `br`, `hr`, `img` and those of a table. The only attributes are
/// `id` on every element, `start` and `data-wide` on a list, `align` on a cell, and `src`, `alt` and
/// `referrerpolicy` on an image. None of their values comes from the document but the address of an
/// image and the number a list starts at.
///
/// The ids are `d1`, `d2` and so on, in the order the elements open. Those of an Attachment that
/// shares its page with others have its number too, as in `d7-1`. A browser that merges a page
/// into the one it shows compares each element without an id to every sibling after it, and a
/// document of ten thousand short paragraphs then stops it for a quarter of a minute.
///
/// The words of the document are in it as escaped text. What markdown would leave out is there too:
/// the address and title of a link or an image, the language of a code block, a table cell that has
/// no column, and the definitions of links. Left out are the marks of markdown itself, among them
/// the level of a heading beyond the fourth, the label by which a link names its definition, and
/// the number of each list item but the first. A control character, or one that turns the direction
/// of the text around, is shown as U+FFFD, and each kind of line end is a line feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedMarkdown {
    html: String,
    elements: usize,
    is_as_written: bool,
}

impl RenderedMarkdown {
    /// Renders a document. Raw HTML becomes text, a link becomes its text followed by its address,
    /// and so does an image, which is itself shown before them when its address is `https`. A
    /// document of more elements or lines than a browser lays out at once, or of deeper nesting than anyone
    /// reads, is given as it was written.
    #[must_use]
    pub fn of(text: &str) -> Self {
        Self::with_ids(text, "")
    }

    /// Renders an Attachment as [`of`](Self::of) does, for a page that shows others beside it. No id
    /// in it is in another.
    #[must_use]
    pub fn of_one_among_others(text: &str, id: AttachmentId) -> Self {
        Self::with_ids(text, &format!("{id}-"))
    }

    fn with_ids(text: &str, prefix: &str) -> Self {
        let text = &*with_one_kind_of_line_end(text);
        let laid_out = laid_out(text, prefix);
        let is_as_written = laid_out.is_none();
        let Writer { html, elements, .. } = laid_out.unwrap_or_else(|| as_written(text, prefix));
        Self {
            html,
            elements,
            is_as_written,
        }
    }

    /// How many elements are in it.
    #[must_use]
    pub fn elements(&self) -> usize {
        self.elements
    }

    /// The HTML.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.html
    }

    /// Whether the document was too large or too deep to lay out, so that this is its text with
    /// every mark of markdown in it.
    #[must_use]
    pub fn is_as_written(&self) -> bool {
        self.is_as_written
    }
}

fn with_one_kind_of_line_end(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

fn as_written<'a>(text: &'a str, prefix: &'a str) -> Writer<'a> {
    let mut writer = Writer::of(text, prefix);
    writer.element("pre", "");
    let mut lines = text.split_inclusive('\n').peekable();
    while lines.peek().is_some() {
        writer.element("code", "");
        for line in lines.by_ref().take(LINES_IN_A_PIECE) {
            writer.text(line);
        }
        writer.tag("</code>");
    }
    writer.tag("</pre>");
    writer
}

fn laid_out<'a>(text: &'a str, prefix: &'a str) -> Option<Writer<'a>> {
    if text.matches('\n').count() > MOST_LINES || table_cells_at_most(text) > MOST_ELEMENTS {
        return None;
    }
    let mut writer = Writer::of(text, prefix);
    for (event, place) in events(text) {
        writer.write(event, place);
        if writer.nested > MOST_NESTED || writer.elements > MOST_ELEMENTS {
            return None;
        }
    }
    writer.definitions_before(text.len());
    Some(writer)
}

/// The first line of the summary that a document opens with, as plain text that is not escaped. A
/// long one is cut, and a heading is passed over unless there is nothing else. The start of the
/// document is enough to find it.
#[must_use]
pub fn summary_line(opening: &str) -> String {
    let opening = &*with_one_kind_of_line_end(opening);
    let mut heading = String::new();
    let mut found = String::new();
    let mut addresses: Vec<String> = Vec::new();
    for (event, _) in events(opening) {
        match event {
            Event::Start(tag) if is_inline(tag.to_end()) => addresses.extend(address_in(tag)),
            Event::End(TagEnd::Link | TagEnd::Image) => {
                found.push_str(&addresses.pop().unwrap_or_default());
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

/// A text that is no markdown, as it can be shown among other text: each character that would change
/// the order of the text around, and each control character but newline and tab, is U+FFFD.
#[must_use]
pub fn unformatted(text: &str) -> String {
    text.chars().map(shown).collect()
}

fn events(text: &str) -> OffsetIter<'_> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    Parser::new_ext(text, options).into_offset_iter()
}

fn table_cells_at_most(text: &str) -> usize {
    let is_between_columns = |line: &str| {
        let mut characters = line.chars();
        line.contains('|')
            && characters.all(|each| matches!(each, '|' | '-' | ':' | '>' | ' ' | '\t'))
    };
    let (mut columns, mut cells) = (0, 0);
    for line in text.split('\n') {
        if line.trim_matches([' ', '\t']).is_empty() {
            columns = 0;
        } else if is_between_columns(line) {
            columns = columns.max(line.matches('|').count() + 1);
        }
        cells += columns;
    }
    cells
}

fn is_inline(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
}

fn address_in(tag: Tag<'_>) -> Option<String> {
    match tag {
        Tag::Link {
            link_type: LinkType::Autolink | LinkType::Email,
            ..
        } => Some(String::new()),
        Tag::Link {
            dest_url, title, ..
        }
        | Tag::Image {
            dest_url, title, ..
        } => Some(match (&*dest_url, &*title) {
            ("", "") => String::new(),
            ("", title) => format!(" (\"{title}\")"),
            (address, "") => format!(" ({address})"),
            (address, title) => format!(" ({address} \"{title}\")"),
        }),
        _ => None,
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

fn is_shown_as_an_image(address: &str) -> bool {
    SHOWS_IMAGES && is_https(address)
}

fn is_https(address: &str) -> bool {
    let scheme = address.get(.."https://".len());
    scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && !address.contains(|each: char| each.is_whitespace() || is_misleading(each))
}

struct Writer<'a> {
    source: &'a str,
    prefix: &'a str,
    seen: usize,
    html: String,
    nested: usize,
    elements: usize,
    addresses: Vec<String>,
    alignments: Vec<Alignment>,
    column: usize,
    is_in_table: bool,
    is_in_table_head: bool,
}

impl<'a> Writer<'a> {
    fn of(source: &'a str, prefix: &'a str) -> Self {
        Self {
            source,
            prefix,
            seen: 0,
            html: String::new(),
            nested: 0,
            elements: 0,
            addresses: Vec::new(),
            alignments: Vec::new(),
            column: 0,
            is_in_table: false,
            is_in_table_head: false,
        }
    }

    fn write(&mut self, event: Event<'a>, place: Range<usize>) {
        match event {
            Event::Start(tag) => {
                self.definitions_before(place.start);
                if let Tag::CodeBlock(_) = tag {
                    self.seen = place.end;
                }
                self.start(tag);
            }
            Event::End(tag) => {
                match tag {
                    TagEnd::TableHead | TagEnd::TableRow => self.cells_with_no_column(place.end),
                    tag if is_inline(tag) => {}
                    _ => self.definitions_before(place.end),
                }
                self.seen = self.seen.max(place.end);
                self.end(tag);
            }
            event => {
                self.definitions_before(place.start);
                self.seen = self.seen.max(place.end);
                match event {
                    Event::Rule => self.element("hr", ""),
                    Event::HardBreak => self.element("br", ""),
                    Event::Code(text) => {
                        self.element("code", "");
                        self.text(&text);
                        self.tag("</code>");
                    }
                    event => self.text(&text_in(event)),
                }
            }
        }
    }

    fn definitions_before(&mut self, place: usize) {
        let passed_over = self.source.get(self.seen..place).unwrap_or_default();
        self.seen = self.seen.max(place);
        if !self.is_in_table && passed_over.contains("]:") {
            self.source(passed_over.trim());
        }
    }

    fn cells_with_no_column(&mut self, end_of_row: usize) {
        let passed_over = self.source.get(self.seen..end_of_row).unwrap_or_default();
        let cells = passed_over.trim_matches(|each: char| each == '|' || each.is_whitespace());
        if !cells.is_empty() {
            let name = if self.is_in_table_head { "th" } else { "td" };
            self.element(name, "");
            self.text(cells);
            self.tag(&format!("</{name}>"));
        }
    }

    fn source(&mut self, text: &str) {
        self.element("pre", "");
        self.element("code", "");
        self.text(text);
        self.tag("</code></pre>");
    }

    fn start(&mut self, tag: Tag<'a>) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.element("p", ""),
            Tag::Heading { level, .. } => self.element(
                match level {
                    HeadingLevel::H1 => "h3",
                    HeadingLevel::H2 => "h4",
                    HeadingLevel::H3 => "h5",
                    HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => "h6",
                },
                "",
            ),
            Tag::BlockQuote(_) => self.open("blockquote", ""),
            Tag::CodeBlock(kind) => {
                if let CodeBlockKind::Fenced(language) = kind
                    && !language.trim().is_empty()
                {
                    self.element("small", "");
                    self.text(&language);
                    self.tag("</small>");
                }
                self.element("pre", "");
                self.element("code", "");
            }
            Tag::List(None) => self.open("ul", ""),
            Tag::List(Some(first)) => {
                let wide = if first > LAST_NARROW_NUMBER {
                    " data-wide=\"\""
                } else {
                    ""
                };
                self.open("ol", &format!(" start=\"{first}\"{wide}"));
            }
            Tag::Item => self.open("li", ""),
            Tag::Emphasis => self.open("em", ""),
            Tag::Strong => self.open("strong", ""),
            Tag::Strikethrough => self.open("del", ""),
            Tag::Table(alignments) => {
                self.alignments = alignments;
                self.is_in_table = true;
                self.element("table", "");
            }
            Tag::TableHead => {
                self.is_in_table_head = true;
                self.column = 0;
                self.element("thead", "");
                self.element("tr", "");
            }
            Tag::TableRow => {
                self.column = 0;
                self.element("tr", "");
            }
            Tag::TableCell => self.start_of_cell(),
            Tag::Image { ref dest_url, .. } => {
                if is_shown_as_an_image(dest_url) {
                    self.begin("img");
                    self.html.push_str(" src=\"");
                    self.text(dest_url);
                    self.html
                        .push_str("\" alt=\"\" referrerpolicy=\"no-referrer\">");
                }
                self.addresses.extend(address_in(tag));
            }
            Tag::Link { .. } => self.addresses.extend(address_in(tag)),
            Tag::FootnoteDefinition(_)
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
            TagEnd::Table => {
                self.is_in_table = false;
                self.tag("</tbody></table>");
            }
            TagEnd::TableHead => {
                self.is_in_table_head = false;
                self.tag("</tr></thead>");
                self.element("tbody", "");
            }
            TagEnd::TableRow => self.tag("</tr>"),
            TagEnd::TableCell if self.is_in_table_head => self.tag("</th>"),
            TagEnd::TableCell => self.tag("</td>"),
            TagEnd::Image | TagEnd::Link => {
                let address = self.addresses.pop().unwrap_or_default();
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
        let name = if self.is_in_table_head { "th" } else { "td" };
        let align = match self.alignments.get(self.column) {
            Some(Alignment::Left) => " align=\"left\"",
            Some(Alignment::Center) => " align=\"center\"",
            Some(Alignment::Right) => " align=\"right\"",
            Some(Alignment::None) | None => "",
        };
        self.element(name, align);
        self.column += 1;
    }

    fn open(&mut self, name: &str, attributes: &str) {
        self.nested += 1;
        self.element(name, attributes);
    }

    fn close(&mut self, tag: &str) {
        self.nested -= 1;
        self.tag(tag);
    }

    fn element(&mut self, name: &str, attributes: &str) {
        self.begin(name);
        self.html.extend([attributes, ">"]);
    }

    fn begin(&mut self, name: &str) {
        self.elements += 1;
        let id = self.elements.to_string();
        self.html
            .extend(["<", name, " id=\"d", self.prefix, &id, "\""]);
    }

    fn tag(&mut self, tag: &str) {
        self.html.push_str(tag);
    }

    fn text(&mut self, text: &str) {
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
            assert_eq!(without_ids(text), *expected, "{text:?}");
        }
    }

    fn without_ids(text: &str) -> String {
        let rendered = RenderedMarkdown::of(text);
        let mut parts = rendered.as_str().split(" id=\"d");
        let mut html = parts.next().unwrap().to_owned();
        for (at, part) in parts.enumerate() {
            let (number, rest) = part.split_once('"').unwrap();
            assert_eq!(number, (at + 1).to_string());
            html.push_str(rest);
        }
        html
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
                "99. a\n\n---\n\n100. b",
                "<ol start=\"99\"><li>a</li></ol><hr><ol start=\"100\" data-wide=\"\"><li>b</li></ol>",
            ),
            (
                "> a\\\n> b\n> c\n\n---",
                "<blockquote><p>a<br>b\nc</p></blockquote><hr>",
            ),
            (
                "`a < b`\n\n```rust onclick=x\n<b>\n```",
                "<p><code>a &lt; b</code></p><small>rust onclick=x</small><pre><code>&lt;b&gt;\n</code></pre>",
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
        let definition = "<pre><code>[r]: https://a.example/?b&amp;c &quot;d&quot;</code></pre>";
        let r = "(https://a.example/?b&amp;c &quot;d&quot;)";
        assert_rendered(&[
            (
                "[*a*](javascript:alert(1) \"<b>\")",
                "<p><em>a</em> (javascript:alert(1) &quot;&lt;b&gt;&quot;)</p>",
            ),
            (
                "[a][r] [r][] [r]\n\n[r]: https://a.example/?b&c \"d\"",
                &format!("<p>a {r} r {r} r {r}</p>{definition}"),
            ),
            (
                "<https://a.example> <ada@a.example> https://b.example",
                "<p>https://a.example ada@a.example https://b.example</p>",
            ),
            ("[a]() [](b)", "<p>a  (b)</p>"),
            (
                "[[a]] [^1]\n\n[^1]: b",
                "<p>[[a]] ^1 (b)</p><pre><code>[^1]: b</code></pre>",
            ),
        ]);
    }

    #[test]
    fn what_markdown_leaves_out_is_shown() {
        assert_rendered(&[
            (
                "[//]: # (one)\n[a]: b\n[a]: c\n\nd",
                "<pre><code>[//]: # (one)\n[a]: b\n[a]: c</code></pre><p>d</p>",
            ),
            (
                "- a\n\n  [b]: c\n- [d]: e\n  f",
                "<ul><li><p>a</p><pre><code>[b]: c</code></pre></li>\
                 <li><pre><code>- [d]: e</code></pre><p>f</p></li></ul>",
            ),
            (
                "|a|b|\n|-|-|\n|c|d|e \\| f | g|\n|h|i| |",
                "<table><thead><tr><th>a</th><th>b</th></tr></thead><tbody>\
                 <tr><td>c</td><td>d</td><td>e \\| f | g</td></tr>\
                 <tr><td>h</td><td>i</td></tr></tbody></table>",
            ),
            (
                "\u{b}|b#d|\n|:-",
                "<table><thead><tr><th align=\"left\"></th><th>b#d</th></tr></thead>\
                 <tbody></tbody></table>",
            ),
            (
                "~~~ rust <b>\na\n~~~",
                "<small>rust &lt;b&gt;</small><pre><code>a\n</code></pre>",
            ),
        ]);
    }

    #[test]
    fn an_image_is_shown_only_when_its_address_is_https() {
        let image =
            |address| format!("<img src=\"{address}\" alt=\"\" referrerpolicy=\"no-referrer\">");
        assert_rendered(&[
            (
                "![a *b* <i>](https://a.example/b.png?c=\"&d \"title\")",
                &format!(
                    "<p>{}a <em>b</em> &lt;i&gt; \
                     (https://a.example/b.png?c=&quot;&amp;d &quot;title&quot;)</p>",
                    image("https://a.example/b.png?c=&quot;&amp;d")
                ),
            ),
            (
                "![a](HTTPS://a.example)",
                &format!("<p>{}a (HTTPS://a.example)</p>", image("HTTPS://a.example")),
            ),
            (
                "[![a ![b](http://b.example)](https://a.example)](c)",
                &format!(
                    "<p>{}a b (http://b.example) (https://a.example) (c)</p>",
                    image("https://a.example")
                ),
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
                let html = without_ids(&image);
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
            ("x <b\r\n a>\r\ny", "<p>x &lt;b\n a&gt;\ny</p>"),
            ("\ta\n\rb\rc", "<pre><code>a\n</code></pre><p>b\nc</p>"),
            ("&#13;", "<p>\u{fffd}</p>"),
            ("שלום\u{200f}", "<p>שלום\u{200f}</p>"),
        ]);
        assert_eq!(summary_line("- a\u{202e}b&#8;"), "a\u{fffd}b\u{fffd}");
        assert_eq!(
            unformatted("*a*\u{202e}b\u{2066}\u{8}\n\t<"),
            "*a*\u{fffd}b\u{fffd}\u{fffd}\n\t<"
        );
    }

    #[test]
    fn a_document_too_deep_or_too_large_to_lay_out_is_given_as_it_was_written() {
        let table = |columns: usize, rows: usize| {
            let line = |cell: &str| cell.repeat(columns) + "\n";
            line("a|") + &line("-|") + &"b\n".repeat(rows) + "\n"
        };
        let many_tables = table(400, 400).repeat(400);
        for laid_out in [
            ">".repeat(32) + " deep",
            "- ".repeat(16) + "deep",
            "a\n\n".repeat(20_000),
            table(8, 1_000),
            format!("~~~\n{}", "a\n".repeat(49_999)),
        ] {
            assert!(!RenderedMarkdown::of(&laid_out).is_as_written());
        }
        for as_written in [
            ">".repeat(33) + " deep",
            "- ".repeat(17) + "deep",
            "*a ".repeat(33) + &" a*".repeat(33),
            ">".repeat(100_000),
            "a\n\n".repeat(20_001),
            "*a* ".repeat(20_001),
            "a  \n".repeat(20_001),
            format!("- a\n\n{}", many_tables.replace('\n', "\n\t")),
            table(400, 400).replacen("b\n", "-|\n", 1),
            many_tables,
            format!("~~~\n{}", "a\n".repeat(50_000)),
        ] {
            let rendered = RenderedMarkdown::of(&as_written);
            assert!(rendered.is_as_written());
            let escaped = as_written.replace('>', "&gt;");
            let html = without_ids(&as_written);
            assert_eq!(
                html.replace("</code><code>", ""),
                format!("<pre><code>{escaped}</code></pre>")
            );
        }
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
            ("- ![a](https://b \"c\")", "a (https://b \"c\")"),
            ("a|b\n-|-\nc|d", "a"),
            ("---\n\n[r]: x", ""),
            (&long, &cut),
        ] {
            assert_eq!(summary_line(text), expected, "{text:?}");
        }
    }

    #[test]
    fn documents_that_share_a_page_share_no_id() {
        for text in ["- *One* <b>\n\n`id=\"d1\"`\n", &"- a\n".repeat(10_001)] {
            let alone = RenderedMarkdown::of(text);
            let first = RenderedMarkdown::of_one_among_others(text, AttachmentId(7));
            let expected = alone.as_str().replace(" id=\"d", " id=\"d7-");
            assert_eq!(first.as_str(), expected);
            assert_eq!(first.elements(), expected.matches(" id=\"d7-").count());
            assert_eq!(first.is_as_written(), alone.is_as_written());
        }
    }
}
