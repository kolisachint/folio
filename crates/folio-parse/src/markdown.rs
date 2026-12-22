//! Markdown source → `folio-doc` model.
//!
//! Parsing is event-driven over pulldown-cmark. A stack of `Frame`s holds
//! open containers (quotes, lists, items, tables). Inline text accumulates in
//! `runs` and is flushed into a `Paragraph` when a block boundary is reached.

use folio_doc::{runs_text, Block, Chapter, Meta, Run, Style};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Open container being built.
enum Frame {
    Quote(Vec<Block>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
    Table(Vec<Vec<Vec<Run>>>),
}

/// An image whose alt text is still being collected.
struct ImageState {
    src: String,
    alt: String,
    start: usize,
    end: usize,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    offsets: Vec<usize>,
    /// Start offset of the top-level block currently being built.
    top_start: usize,
    stack: Vec<Frame>,
    /// Pending inline runs for the current paragraph / heading / cell.
    runs: Vec<Run>,
    /// Cells of the table row currently being built.
    row: Vec<Vec<Run>>,
    bold: u32,
    italic: u32,
    link: Option<String>,
    heading: u8,
    code: Option<String>,
    image: Option<ImageState>,
}

#[derive(Default)]
struct FrontMatter {
    title: Option<String>,
    author: Option<String>,
}

/// Parse a markdown chapter with optional `---` front matter.
pub fn parse(src: &str) -> (Meta, Chapter) {
    // Strip a UTF-8 BOM; the offsets stay in source-byte terms.
    let (text, base) = match src.strip_prefix('\u{feff}') {
        Some(t) => (t, 3),
        None => (src, 0),
    };
    let (fm, body_off) = front_matter(text);
    let skip = base + body_off;
    let mut b = Builder::default();
    for (ev, range) in Parser::new_ext(&text[body_off..], Options::ENABLE_TABLES).into_offset_iter()
    {
        b.feed(ev, range.start + skip..range.end + skip);
    }
    b.flush();

    let title = fm.title.or_else(|| first_h1(&b.blocks));
    let meta = Meta {
        title,
        author: fm.author,
    };
    let chapter = Chapter {
        blocks: b.blocks,
        byte_offsets: b.offsets,
        anchors: Vec::new(),
    };
    (meta, chapter)
}

/// Resolve an image `src` relative to `dir`. Returns `None` for absolute
/// paths, URLs, or paths that climb above `dir`.
pub fn resolve_image(dir: &str, src: &str) -> Option<String> {
    if src.starts_with('/') || src.contains("://") {
        return None;
    }
    let src = src.split(['#', '?']).next().unwrap_or("");

    let mut parts: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(src.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Returns the front matter and the byte length to skip (0 when absent).
fn front_matter(src: &str) -> (FrontMatter, usize) {
    let mut fm = FrontMatter::default();
    let Some(rest) = src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"))
    else {
        return (fm, 0);
    };
    let mut pos = src.len() - rest.len();
    for line in rest.split_inclusive('\n') {
        let end = pos + line.len();
        let text = line.trim_end_matches(['\n', '\r']);
        if text == "---" {
            return (fm, end);
        }
        if let Some(v) = text.strip_prefix("title:") {
            fm.title = clean_value(v);
        } else if let Some(v) = text.strip_prefix("author:") {
            fm.author = clean_value(v);
        }
        pos = end;
    }
    // No closing fence: treat the whole file as body.
    (FrontMatter::default(), 0)
}

fn clean_value(v: &str) -> Option<String> {
    let v = v.trim_matches(|c: char| c == ' ' || c == '"' || c == '\'');
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

fn first_h1(blocks: &[Block]) -> Option<String> {
    blocks.iter().find_map(|b| match b {
        Block::Heading { level: 1, text } => Some(runs_text(text).trim().to_string()),
        _ => None,
    })
}

fn level_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

impl Builder {
    fn feed(&mut self, ev: Event<'_>, range: Range<usize>) {
        match ev {
            Event::Start(tag) => self.start(tag, range),
            Event::End(end) => self.end(end),
            Event::Text(t) => self.push_text(&t, false),
            Event::Code(t) => self.push_text(&t, true),
            Event::SoftBreak => self.push_text(" ", false),
            Event::HardBreak => self.push_text("\n", false),
            Event::Rule => {
                self.flush();
                self.enter(range.start);
                self.push_block(Block::Rule);
            }
            // HTML is dropped.
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>) {
        match tag {
            Tag::Paragraph => {
                self.flush();
                self.enter(range.start);
            }
            Tag::Heading { level, .. } => {
                self.flush();
                self.enter(range.start);
                self.heading = level_u8(level);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.enter(range.start);
                self.stack.push(Frame::Quote(Vec::new()));
            }
            Tag::CodeBlock(_) => {
                self.flush();
                self.enter(range.start);
                self.code = Some(String::new());
            }
            Tag::List(start) => {
                self.flush();
                self.enter(range.start);
                self.stack.push(Frame::List {
                    ordered: start.is_some(),
                    start: start.unwrap_or(1),
                    items: Vec::new(),
                });
            }
            Tag::Item => {
                self.flush();
                self.stack.push(Frame::Item(Vec::new()));
            }
            Tag::Table(_) => {
                self.flush();
                self.enter(range.start);
                self.stack.push(Frame::Table(Vec::new()));
            }
            Tag::TableHead | Tag::TableRow => self.row.clear(),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Link { dest_url, .. } => self.link = Some(dest_url.to_string()),
            Tag::Image { dest_url, .. } => {
                // Text before the image ends the current paragraph. A heading keeps its runs.
                if self.heading == 0 {
                    self.flush();
                }
                self.image = Some(ImageState {
                    src: dest_url.to_string(),
                    alt: String::new(),
                    start: range.start,
                    end: range.end,
                });
            }
            _ => {}
        }
    }

    fn end(&mut self, end: TagEnd) {
        match end {
            TagEnd::Paragraph => self.flush(),
            TagEnd::Heading(_) => {
                let mut runs = std::mem::take(&mut self.runs);
                if let Some(first) = runs.first_mut() {
                    first.text = first.text.trim_start().to_string();
                }
                if let Some(last) = runs.last_mut() {
                    last.text = last.text.trim_end().to_string();
                }
                runs.retain(|r| !r.text.is_empty());
                let level = std::mem::take(&mut self.heading);
                self.push_block(Block::Heading { level, text: runs });
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                let v = match self.stack.pop() {
                    Some(Frame::Quote(v)) => v,
                    _ => Vec::new(),
                };
                self.push_block(Block::Quote(v));
            }
            TagEnd::CodeBlock => {
                let mut s = self.code.take().unwrap_or_default();
                if s.ends_with('\n') {
                    s.pop();
                }
                self.push_block(Block::Code(s));
            }
            TagEnd::List(_) => {
                self.flush();
                if let Some(Frame::List {
                    ordered,
                    start,
                    items,
                }) = self.stack.pop()
                {
                    self.push_block(Block::List {
                        ordered,
                        start,
                        items,
                    });
                }
            }
            TagEnd::Item => {
                self.flush();
                if let Some(Frame::Item(v)) = self.stack.pop() {
                    if let Some(Frame::List { items, .. }) = self.stack.last_mut() {
                        items.push(v);
                    }
                }
            }
            TagEnd::Table => {
                self.flush();
                if let Some(Frame::Table(rows)) = self.stack.pop() {
                    self.push_block(Block::Table { rows });
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                let row = std::mem::take(&mut self.row);
                if let Some(Frame::Table(rows)) = self.stack.last_mut() {
                    rows.push(row);
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.runs);
                self.row.push(cell);
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                if let Some(img) = self.image.take() {
                    if self.heading != 0 || matches!(self.stack.last(), Some(Frame::Table(_))) {
                        // Tables and headings cannot hold images; keep the alt text inline.
                        self.push_text(&img.alt, false);
                    } else {
                        let top = self.stack.is_empty();
                        if top {
                            self.top_start = img.start;
                        }
                        self.push_block(Block::Image {
                            src: img.src,
                            alt: img.alt,
                        });
                        if top {
                            // Text after the image starts a new paragraph here.
                            self.top_start = img.end;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Record the start offset when a block begins at top level.
    fn enter(&mut self, start: usize) {
        if self.stack.is_empty() {
            self.top_start = start;
        }
    }

    fn push_text(&mut self, t: &str, code: bool) {
        if let Some(c) = self.code.as_mut() {
            c.push_str(t);
            return;
        }
        if let Some(img) = self.image.as_mut() {
            img.alt.push_str(t);
            return;
        }
        let bold = self.bold > 0;
        let italic = self.italic > 0;
        let link = self.link.clone();
        if let Some(last) = self.runs.last_mut() {
            if last.style.bold == bold
                && last.style.italic == italic
                && last.style.code == code
                && last.link == link
            {
                last.text.push_str(t);
                return;
            }
        }
        self.runs.push(Run {
            text: t.to_string(),
            style: Style { bold, italic, code },
            link,
        });
    }

    /// Turn pending inline runs into a paragraph (skipped when empty).
    fn flush(&mut self) {
        if matches!(self.stack.last(), Some(Frame::Table(_))) {
            return;
        }
        let mut runs = std::mem::take(&mut self.runs);
        if let Some(first) = runs.first_mut() {
            first.text = first.text.trim_start().to_string();
        }
        if let Some(last) = runs.last_mut() {
            last.text = last.text.trim_end().to_string();
        }
        runs.retain(|r| !r.text.is_empty());
        if !runs.is_empty() {
            self.push_block(Block::Paragraph(runs));
        }
    }

    /// Add a block to the innermost container, or to the chapter at top level.
    fn push_block(&mut self, block: Block) {
        match self.stack.last_mut() {
            None => {
                self.blocks.push(block);
                self.offsets.push(self.top_start);
            }
            Some(Frame::Quote(v)) | Some(Frame::Item(v)) => v.push(block),
            Some(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(src: &str) -> Chapter {
        parse(src).1
    }

    #[test]
    fn front_matter_title_and_author() {
        let (m, c) = parse("---\ntitle: \"My Book\"\nauthor: Jane Doe\n---\n\n# Ch\n");
        assert_eq!(m.title.as_deref(), Some("My Book"));
        assert_eq!(m.author.as_deref(), Some("Jane Doe"));
        assert_eq!(c.blocks.len(), 1);
    }

    #[test]
    fn front_matter_offsets_are_relative_to_original_source() {
        let src = "---\ntitle: T\n---\n# A\n";
        let c = chapter(src);
        assert_eq!(c.byte_offsets[0], 17);
        assert!(src[c.byte_offsets[0]..].starts_with("# A"));
    }

    #[test]
    fn h1_is_title_fallback() {
        let (m, _) = parse("# Hello\n\ntext\n");
        assert_eq!(m.title.as_deref(), Some("Hello"));
        assert_eq!(m.author, None);
    }

    #[test]
    fn byte_offsets_top_level_blocks() {
        let c = chapter("# A\n\npara\n\n- x\n");
        assert_eq!(c.blocks.len(), 3);
        assert_eq!(c.byte_offsets, vec![0, 5, 11]);
    }

    #[test]
    fn nested_list_with_start_number() {
        let c = chapter("3. one\n   - inner\n");
        match &c.blocks[0] {
            Block::List {
                ordered,
                start,
                items,
            } => {
                assert!(*ordered);
                assert_eq!(*start, 3);
                assert_eq!(items.len(), 1);
                assert!(items[0]
                    .iter()
                    .any(|b| matches!(b, Block::List { ordered: false, .. })));
            }
            _ => panic!("expected a list"),
        }
    }

    #[test]
    fn table_includes_header_row() {
        let c = chapter("| a | b |\n|---|---|\n| 1 | 2 |\n");
        match &c.blocks[0] {
            Block::Table { rows } => assert_eq!(rows.len(), 2),
            _ => panic!("expected a table"),
        }
    }

    #[test]
    fn emphasis_styles() {
        let c = chapter("*i* **b** `c`\n");
        let runs = match &c.blocks[0] {
            Block::Paragraph(runs) => runs,
            _ => panic!("expected a paragraph"),
        };
        let find = |t: &str| runs.iter().find(|r| r.text == t).expect("run");
        assert!(find("i").style.italic);
        assert!(!find("i").style.bold);
        assert!(find("b").style.bold);
        assert!(find("c").style.code);
    }

    #[test]
    fn image_in_heading_keeps_heading_type() {
        let src = "# Hi ![cat](c.png) there\n\nBody\n";
        let (_, c) = parse(src);
        assert_eq!(c.blocks.len(), 2);
        assert_eq!(c.byte_offsets.len(), c.blocks.len());
        match &c.blocks[0] {
            Block::Heading { level, text } => {
                assert_eq!(*level, 1);
                assert_eq!(runs_text(text).trim(), "Hi cat there");
            }
            _ => panic!("expected a heading"),
        }
        assert!(matches!(c.blocks[1], Block::Paragraph(_)));
        assert!(c.blocks.iter().all(|b| !matches!(b, Block::Image { .. })));
    }

    #[test]
    fn bom_before_front_matter_is_stripped() {
        let src = "\u{feff}---\ntitle: T\n---\n\n# A\n";
        let (m, c) = parse(src);
        assert_eq!(m.title.as_deref(), Some("T"));
        // Offsets are source bytes, so the BOM's 3 bytes are counted.
        assert!(src[c.byte_offsets[0]..].starts_with("# A"));
    }

    #[test]
    fn image_splits_paragraph() {
        let c = chapter("before ![alt](a.png) after\n");
        assert_eq!(c.blocks.len(), 3);
        assert!(matches!(c.blocks[0], Block::Paragraph(_)));
        match &c.blocks[1] {
            Block::Image { src, alt } => {
                assert_eq!(src, "a.png");
                assert_eq!(alt, "alt");
            }
            _ => panic!("expected an image"),
        }
        assert!(matches!(c.blocks[2], Block::Paragraph(_)));
    }

    #[test]
    fn resolve_image_cases() {
        assert_eq!(
            resolve_image("imgs", "a.png").as_deref(),
            Some("imgs/a.png")
        );
        assert_eq!(resolve_image("", "../x"), None);
        assert_eq!(resolve_image("a", "../b.png").as_deref(), Some("b.png"));
        assert_eq!(resolve_image("", "/x"), None);
        assert_eq!(resolve_image("", "http://x"), None);
        assert_eq!(
            resolve_image("imgs", "./a.png#frag").as_deref(),
            Some("imgs/a.png")
        );
    }
}
