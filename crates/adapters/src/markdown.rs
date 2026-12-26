//! Markdown (CommonMark with GitHub's tables, tasks, strikethrough and alerts) into blocks.
use pr00fview_core::domain::markdown::{Block, Emphasis, Item, Prose, Run, is_remote};
use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// How deep quotes and lists nest. What is deeper joins the last level, so a hostile file
/// cannot exhaust the stack of whoever walks the blocks.
const MAX_DEPTH: usize = 12;

mod math;

pub fn parse(text: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    Reader(Parser::new_ext(text, options)).blocks(0).0
}

struct Reader<'a>(Parser<'a>);

impl Reader<'_> {
    /// The blocks up to the end of the container they are in, and the box of a task.
    fn blocks(&mut self, depth: usize) -> (Vec<Block>, Option<bool>) {
        let mut out = Vec::new();
        let mut checked = None;
        // The items of a tight list hold text without a paragraph around it.
        let mut open = Inline::default();
        // Containers too deep to keep, whose end is still to come.
        let mut joined = 0;
        while let Some(event) = self.0.next() {
            match event {
                Event::Start(tag) => match tag {
                    Tag::Paragraph => open.flush(&mut out),
                    Tag::Heading { level, .. } => {
                        open.flush(&mut out);
                        let text = self.prose();
                        out.push(Block::Heading {
                            level: level as u8,
                            text,
                        });
                    }
                    Tag::CodeBlock(kind) => {
                        open.flush(&mut out);
                        let language = match &kind {
                            CodeBlockKind::Fenced(info) => info
                                .split([' ', ',', '{'])
                                .next()
                                .unwrap_or_default()
                                .to_owned(),
                            CodeBlockKind::Indented => String::new(),
                        };
                        let text = self.raw();
                        out.push(Block::Code { language, text });
                    }
                    Tag::MetadataBlock(_) => {
                        open.flush(&mut out);
                        let text = self.raw();
                        out.push(Block::Code {
                            language: "yaml".into(),
                            text,
                        });
                    }
                    Tag::HtmlBlock => {
                        open.flush(&mut out);
                        let html = self.raw();
                        html_blocks(&html, &mut out);
                    }
                    Tag::Table(_) => {
                        open.flush(&mut out);
                        let rows = self.rows();
                        out.push(Block::Table(rows));
                    }
                    Tag::BlockQuote(_) | Tag::List(_) | Tag::Item if depth >= MAX_DEPTH => {
                        open.flush(&mut out);
                        joined += 1;
                    }
                    Tag::BlockQuote(kind) => {
                        open.flush(&mut out);
                        let mut blocks: Vec<_> = kind.map(alert).into_iter().collect();
                        blocks.extend(self.blocks(depth + 1).0);
                        out.push(Block::Quote(blocks));
                    }
                    Tag::List(first) => {
                        open.flush(&mut out);
                        let items = self.items(depth + 1);
                        out.push(Block::List { first, items });
                    }
                    tag => open.start(tag),
                },
                Event::End(TagEnd::Paragraph) => open.flush(&mut out),
                Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) => {
                    open.flush(&mut out);
                    if joined == 0 {
                        return (out, checked);
                    }
                    joined -= 1;
                }
                Event::TaskListMarker(ticked) => checked = Some(ticked),
                Event::Rule => {
                    open.flush(&mut out);
                    out.push(Block::Rule);
                }
                event => open.take(event),
            }
        }
        open.flush(&mut out);
        (out, checked)
    }

    fn items(&mut self, depth: usize) -> Vec<Item> {
        let mut items = Vec::new();
        while let Some(event) = self.0.next() {
            match event {
                Event::Start(Tag::Item) => {
                    let (blocks, checked) = self.blocks(depth);
                    items.push(Item { checked, blocks });
                }
                Event::End(TagEnd::List(_)) => break,
                _ => {}
            }
        }
        items
    }

    fn rows(&mut self) -> Vec<Vec<Prose>> {
        let mut rows = Vec::new();
        while let Some(event) = self.0.next() {
            match event {
                Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => {
                    let cell = self.prose();
                    if let Some(row) = rows.last_mut() {
                        row.push(cell);
                    }
                }
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }
        rows
    }

    /// The text of a heading or a cell, which hold nothing but text.
    fn prose(&mut self) -> Prose {
        let mut open = Inline::default();
        for event in self.0.by_ref() {
            match event {
                Event::Start(tag) => open.start(tag),
                Event::End(TagEnd::Heading(_) | TagEnd::TableCell) => break,
                event => open.take(event),
            }
        }
        open.prose
    }

    /// The text of a block that is not Markdown inside, without its last line break.
    fn raw(&mut self) -> String {
        let mut text = String::new();
        for event in self.0.by_ref() {
            match event {
                Event::Text(piece) | Event::Html(piece) => text.push_str(&piece),
                Event::End(_) => break,
                _ => {}
            }
        }
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }
}

fn alert(kind: BlockQuoteKind) -> Block {
    let title = match kind {
        BlockQuoteKind::Note => "Note",
        BlockQuoteKind::Tip => "Tip",
        BlockQuoteKind::Important => "Important",
        BlockQuoteKind::Warning => "Warning",
        BlockQuoteKind::Caution => "Caution",
    };
    Block::Paragraph(Prose {
        text: title.into(),
        runs: vec![Run {
            range: 0..title.len(),
            emphasis: Emphasis {
                bold: true,
                ..Emphasis::default()
            },
            link: None,
        }],
        links: Vec::new(),
    })
}

/// Text being gathered, with the marks that are open at its end.
#[derive(Default)]
struct Inline {
    prose: Prose,
    bold: usize,
    italic: usize,
    struck: usize,
    link: Option<usize>,
    images: Vec<(Range<usize>, String)>,
}

impl Inline {
    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.struck += 1,
            Tag::Link { dest_url, .. } => {
                self.link = Some(self.prose.links.len());
                self.prose.links.push(dest_url.into_string());
            }
            Tag::Image { dest_url, .. } => {
                let at = self.prose.text.len();
                self.images.push((at..at, dest_url.into_string()));
            }
            _ => {}
        }
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Text(text) => self.push(&text, false),
            Event::Code(text) => self.push(&text, true),
            Event::InlineMath(tex) => match math::is_formula(&tex) {
                true => self.push(&math::unicode(&tex), false),
                false => self.push(&format!("${tex}$"), false),
            },
            // A formula of its own takes its own line.
            Event::DisplayMath(tex) => {
                if !self.prose.text.is_empty() {
                    self.push("\n", false);
                }
                self.push(&math::unicode(tex.trim()), false);
            }
            Event::SoftBreak => self.push(" ", false),
            Event::HardBreak => self.push("\n", false),
            Event::InlineHtml(tag) if tag.to_ascii_lowercase().starts_with("<br") => {
                self.push("\n", false)
            }
            Event::End(TagEnd::Strong) => self.bold = self.bold.saturating_sub(1),
            Event::End(TagEnd::Emphasis) => self.italic = self.italic.saturating_sub(1),
            Event::End(TagEnd::Strikethrough) => self.struck = self.struck.saturating_sub(1),
            Event::End(TagEnd::Link) => self.link = None,
            Event::End(TagEnd::Image) => {
                // An image inside the description of another closes before it.
                let end = self.prose.text.len();
                let open = self.images.iter_mut().rev().find(|(r, _)| r.start == r.end);
                let unnamed = open.and_then(|(range, source)| {
                    range.end = end;
                    (range.start == end).then(|| source.clone())
                });
                if let Some(source) = unnamed {
                    self.push(file_name(&source), false);
                    let end = self.prose.text.len();
                    if let Some((range, _)) =
                        self.images.iter_mut().rev().find(|(r, _)| r.start == r.end)
                    {
                        range.end = end;
                    }
                }
            }
            _ => {}
        }
    }

    fn push(&mut self, text: &str, code: bool) {
        let start = self.prose.text.len();
        self.prose.text.push_str(text);
        let emphasis = Emphasis {
            bold: self.bold > 0,
            italic: self.italic > 0,
            struck: self.struck > 0,
            code,
        };
        if text.is_empty() || (emphasis == Emphasis::default() && self.link.is_none()) {
            return;
        }
        self.prose.runs.push(Run {
            range: start..start + text.len(),
            emphasis,
            link: self.link,
        });
    }

    /// Closes the paragraph. One with nothing but images of the workspace gives the images;
    /// any other image stays as its description.
    fn flush(&mut self, out: &mut Vec<Block>) {
        let done = std::mem::take(self);
        let text = &done.prose.text;
        if text.trim().is_empty() {
            return;
        }
        let mut at = 0;
        let mut alone = !done.images.is_empty();
        for (range, source) in &done.images {
            let between = text.get(at..range.start).unwrap_or_default();
            alone &= between.trim().is_empty() && !is_remote(source);
            at = range.end;
        }
        if alone && text[at..].trim().is_empty() {
            out.extend(done.images.iter().map(|(range, source)| Block::Image {
                alt: text[range.clone()].to_owned(),
                source: source.clone(),
            }));
        } else {
            out.push(Block::Paragraph(done.prose));
        }
    }
}

fn file_name(source: &str) -> &str {
    source
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or("image")
}

/// What a block of HTML says: its text without tags or comments, and its images.
fn html_blocks(html: &str, out: &mut Vec<Block>) {
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut Vec<Block>| {
        let words: Vec<_> = text.split_whitespace().collect();
        if !words.is_empty() {
            out.push(Block::Paragraph(Prose {
                text: words.join(" "),
                ..Prose::default()
            }));
        }
        text.clear();
    };
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let (close, comment) = match rest.starts_with("<!--") {
            true => ("-->", true),
            false => (">", false),
        };
        let Some(end) = rest.find(close) else {
            // A tag or a comment left open says nothing up to the end of its block.
            rest = "";
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end + close.len()..];
        let image = !comment
            && tag
                .get(..5)
                .is_some_and(|t| t.trim_end().eq_ignore_ascii_case("<img"));
        if image && let Some(source) = attribute(tag, "src") {
            let alt = attribute(tag, "alt")
                .filter(|alt| !alt.is_empty())
                .unwrap_or_else(|| file_name(source));
            if is_remote(source) {
                text.push_str(alt);
                text.push(' ');
            } else {
                flush(&mut text, out);
                out.push(Block::Image {
                    alt: alt.to_owned(),
                    source: source.to_owned(),
                });
            }
        }
    }
    text.push_str(rest);
    flush(&mut text, out);
}

/// The quoted value of an attribute of a tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(at) = rest.find('=') {
        let key = rest[..at].split_whitespace().next_back()?;
        let value = rest[at + 1..].trim_start();
        let quote = value.chars().next()?;
        if quote != '"' && quote != '\'' {
            rest = value;
            continue;
        }
        let end = value[1..].find(quote)? + 1;
        if key.eq_ignore_ascii_case(name) {
            return Some(&value[1..end]);
        }
        rest = &value[end + 1..];
    }
    None
}
