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
}

impl Chapter {
    /// Byte offset of a top-level block, if the parser recorded them.
    pub fn byte_of(&self, block: usize) -> Option<usize> {
        self.byte_offsets.get(block).copied()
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
    fn text_len_counts_nested() {
        let b = Block::Quote(vec![
            Block::Paragraph(vec![Run::plain("héllo"), Run::styled(" w", Style::BOLD)]),
            Block::Rule,
        ]);
        assert_eq!(b.text_len(), 8);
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
