//! Document model shared by every parser and by layout (DESIGN §7.2).
//!
//! This crate depends on nothing in the workspace. Parsers produce these
//! values; `folio-layout` consumes them.
//!
//! A book is a list of chapters. EPUB has one chapter per spine item and is
//! parsed lazily, one chapter at a time. Markdown and `.txt` are one chapter.

pub mod txt;

/// Book-level facts shown in the Library (DESIGN §7.8, "Title and author").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub title: Option<String>,
    pub author: Option<String>,
}

/// One chapter: a flat list of top-level blocks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chapter {
    pub blocks: Vec<Block>,
    /// Byte offset in the source file where each top-level block starts.
    /// Same length as `blocks` for `.md` and `.txt` (used for the "42%"
    /// footer); empty for EPUB.
    pub byte_offsets: Vec<usize>,
    /// Element ids in the source (`id` on any element, and `<a name>`), each
    /// with the index of the top-level block it is in or just before, so a
    /// TOC fragment can be turned into a block. Empty for other formats.
    pub anchors: Vec<(String, usize)>,
}

impl Chapter {
    /// Byte offset of a top-level block, if the parser recorded them.
    pub fn byte_of(&self, block: usize) -> Option<usize> {
        self.byte_offsets.get(block).copied()
    }

    /// Text of the first top-level heading in the chapter, if any.
    pub fn first_heading(&self) -> Option<String> {
        self.blocks.iter().find_map(heading_text)
    }

    /// Text of the last top-level heading at or before block `block`: the
    /// section a page starting there belongs to. Nested headings are not
    /// searched, since a page starts at a top-level block.
    pub fn heading_at_or_before(&self, block: usize) -> Option<String> {
        self.blocks
            .iter()
            .take(block.saturating_add(1))
            .rev()
            .find_map(heading_text)
    }
}

/// Text of a heading block, trimmed. `None` for other blocks and empty headings.
fn heading_text(b: &Block) -> Option<String> {
    match b {
        Block::Heading { text, .. } => {
            let t = runs_text(text).trim().to_string();
            (!t.is_empty()).then_some(t)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Level 1..=6.
    Heading {
        level: u8,
        text: Vec<Run>,
    },
    Paragraph(Vec<Run>),
    /// Each item is a list of blocks (usually one paragraph).
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    /// Preformatted text. Newlines are kept.
    Code(String),
    /// Simple table, shown as plain rows in v1. `rows[r][c]` is a cell.
    Table {
        rows: Vec<Vec<Vec<Run>>>,
    },
    /// `src` is resolved by the parser to a path the app can load
    /// (inside the EPUB zip or the book folder). `alt` is drawn if missing.
    Image {
        src: String,
        alt: String,
    },
    Rule,
}

/// A run of invalid UTF-8 in the source, shown as one U+FFFD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replaced {
    /// Where the U+FFFD starts in the decoded text.
    pub at: usize,
    /// How many source bytes the run took.
    pub len: usize,
}

/// Decodes UTF-8 and replaces each invalid run with U+FFFD. Returns the text
/// and where the replacements are, so that offsets into the text can be turned
/// back into byte offsets in the file with `source_offset`.
pub fn decode_utf8(bytes: &[u8]) -> (String, Vec<Replaced>) {
    let mut text = String::with_capacity(bytes.len());
    let mut replaced = Vec::new();
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        let bad = chunk.invalid();
        if !bad.is_empty() {
            replaced.push(Replaced {
                at: text.len(),
                len: bad.len(),
            });
            text.push('\u{fffd}');
        }
    }
    (text, replaced)
}

/// Byte offset in the source file of byte `text_off` of text made by `decode_utf8`.
/// Each replacement is 3 bytes in the text but `len` bytes in the file.
pub fn source_offset(replaced: &[Replaced], text_off: usize) -> usize {
    let mut off = text_off as i64;
    for r in replaced {
        if text_off < r.at + '\u{fffd}'.len_utf8() {
            break;
        }
        off += r.len as i64 - '\u{fffd}'.len_utf8() as i64;
    }
    off as usize
}

/// Styled text run. Adjacent runs with the same style may be merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub style: Style,
    /// Link target, kept for later; v1 does not follow links.
    pub link: Option<String>,
}

impl Run {
    pub fn plain(text: impl Into<String>) -> Self {
        Run {
            text: text.into(),
            style: Style::default(),
            link: None,
        }
    }

    pub fn styled(text: impl Into<String>, style: Style) -> Self {
        Run {
            text: text.into(),
            style,
            link: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    /// Inline code. v1 has no monospace font (DESIGN §7.6); layout may
    /// ignore it.
    pub code: bool,
}

impl Style {
    pub const PLAIN: Style = Style {
        bold: false,
        italic: false,
        code: false,
    };
    pub const BOLD: Style = Style {
        bold: true,
        italic: false,
        code: false,
    };
    pub const ITALIC: Style = Style {
        bold: false,
        italic: true,
        code: false,
    };
}

/// Reading position (DESIGN §7.8, `library.json`).
///
/// `block` is the index of a top-level block in the chapter. `char` is a
/// count of Unicode scalar values into that block's text, in reading order
/// (see [`Block::text_len`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Anchor {
    pub spine: u32,
    pub block: u32,
    pub char: u32,
}

impl Anchor {
    pub const START: Anchor = Anchor {
        spine: 0,
        block: 0,
        char: 0,
    };
}

/// Concatenate the text of runs.
pub fn runs_text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

impl Block {
    /// Number of chars this block contributes to an [`Anchor::char`] count.
    /// Nested blocks count in reading order; images and rules count 1.
    pub fn text_len(&self) -> usize {
        fn runs_len(r: &[Run]) -> usize {
            r.iter().map(|r| r.text.chars().count()).sum()
        }
        match self {
            Block::Heading { text, .. } => runs_len(text),
            Block::Paragraph(r) => runs_len(r),
            Block::List { items, .. } => items.iter().flatten().map(Block::text_len).sum(),
            Block::Quote(b) => b.iter().map(Block::text_len).sum(),
            Block::Code(s) => s.chars().count(),
            Block::Table { rows } => rows.iter().flatten().map(|c| runs_len(c)).sum(),
            Block::Image { .. } | Block::Rule => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_utf8_maps_offsets_back_to_the_file() {
        // "a", a bad byte, "b", a bad byte (0xC3 is not followed by a
        // continuation byte, so "(" is not part of it), "(", "c".
        let src = b"a\xffb\xc3(c";
        let (text, replaced) = decode_utf8(src);
        assert_eq!(text, "a\u{fffd}b\u{fffd}(c");
        // Each U+FFFD is 3 bytes in the text and 1 in the file.
        assert_eq!(source_offset(&replaced, 4), 2); // "b"
        assert_eq!(src[source_offset(&replaced, 4)], b'b');
        assert_eq!(src[source_offset(&replaced, 8)], b'(');
        assert_eq!(src[source_offset(&replaced, 9)], b'c');
        // Valid text has no map and offsets are unchanged.
        let (plain, none) = decode_utf8("héllo".as_bytes());
        assert_eq!(plain, "héllo");
        assert!(none.is_empty());
        assert_eq!(source_offset(&none, 3), 3);
    }

    #[test]
    fn text_len_counts_nested() {
        let b = Block::Quote(vec![
            Block::Paragraph(vec![Run::plain("héllo"), Run::styled(" w", Style::BOLD)]),
            Block::Rule,
        ]);
        assert_eq!(b.text_len(), 8);
    }

    #[test]
    fn chapter_heading_lookups() {
        let ch = Chapter {
            blocks: vec![
                Block::Paragraph(vec![Run::plain("intro")]),
                Block::Heading {
                    level: 1,
                    text: vec![Run::plain(" One ")],
                },
                Block::Paragraph(vec![Run::plain("body")]),
                Block::Heading {
                    level: 2,
                    text: vec![Run::plain("Two")],
                },
                Block::Paragraph(vec![Run::plain("more")]),
            ],
            byte_offsets: Vec::new(),
            anchors: Vec::new(),
        };
        assert_eq!(ch.first_heading().as_deref(), Some("One"));
        assert_eq!(ch.heading_at_or_before(0), None);
        assert_eq!(ch.heading_at_or_before(2).as_deref(), Some("One"));
        assert_eq!(ch.heading_at_or_before(3).as_deref(), Some("Two"));
        assert_eq!(ch.heading_at_or_before(99).as_deref(), Some("Two"));
        assert_eq!(Chapter::default().first_heading(), None);
    }

    #[test]
    fn anchor_orders_by_spine_then_block_then_char() {
        let a = Anchor {
            spine: 1,
            block: 0,
            char: 0,
        };
        let b = Anchor {
            spine: 0,
            block: 9,
            char: 9,
        };
        assert!(b < a);
    }
}
