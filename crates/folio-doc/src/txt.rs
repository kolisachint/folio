//! `.txt` parser (DESIGN §7.2): UTF-8, a blank line separates paragraphs.
//!
//! Single newlines inside a paragraph become spaces. Invalid UTF-8 is
//! replaced, not rejected, so a damaged file still opens.

use crate::{decode_utf8, source_offset, Block, Chapter, Run};

pub fn parse(bytes: &[u8]) -> Chapter {
    let (text, replaced) = decode_utf8(bytes);
    // Strip a UTF-8 BOM. Offsets are taken in decoded-text terms, then mapped
    // back to the file, so a bad byte (3 bytes once replaced) cannot shift them.
    let (text, base) = match text.strip_prefix('\u{feff}') {
        Some(t) => (t, 3),
        None => (text.as_str(), 0),
    };

    let mut ch = Chapter::default();
    let mut para = String::new();
    let mut para_start = 0usize;
    let mut pos = 0usize;

    let flush = |para: &mut String, start: usize, ch: &mut Chapter| {
        if !para.is_empty() {
            ch.blocks
                .push(Block::Paragraph(vec![Run::plain(std::mem::take(para))]));
            ch.byte_offsets.push(source_offset(&replaced, base + start));
        }
    };

    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim();
        if trimmed.is_empty() {
            flush(&mut para, para_start, &mut ch);
        } else {
            if para.is_empty() {
                para_start = pos;
            } else {
                para.push(' ');
            }
            para.push_str(trimmed);
        }
        pos += line.len();
    }
    flush(&mut para, para_start, &mut ch);
    ch
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs_text;

    fn texts(ch: &Chapter) -> Vec<String> {
        ch.blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph(r) => runs_text(r),
                _ => panic!("txt makes only paragraphs"),
            })
            .collect()
    }

    #[test]
    fn blank_line_splits_paragraphs() {
        let ch = parse(b"one\ntwo\n\n\nthree\r\n  \r\nfour");
        assert_eq!(texts(&ch), ["one two", "three", "four"]);
        assert_eq!(ch.byte_offsets, [0, 10, 21]);
    }

    #[test]
    fn bom_and_bad_utf8() {
        let ch = parse(b"\xef\xbb\xbfhi\n\nx\xffy");
        assert_eq!(texts(&ch), ["hi", "x\u{fffd}y"]);
        assert_eq!(ch.byte_offsets[0], 3);
    }

    #[test]
    fn offsets_count_source_bytes_after_bad_utf8() {
        // Windows-1252 "café" then a blank line: the é is one byte in the file,
        // one U+FFFD in the text. The second paragraph starts at byte 6 of the file.
        let ch = parse(b"caf\xe9\n\nnext \x93quoted\x94 end\n\nlast");
        assert_eq!(
            texts(&ch),
            ["caf\u{fffd}", "next \u{fffd}quoted\u{fffd} end", "last"]
        );
        assert_eq!(ch.byte_offsets, [0, 6, 6 + 19]);
        let file = b"caf\xe9\n\nnext \x93quoted\x94 end\n\nlast";
        assert_eq!(&file[ch.byte_offsets[2]..ch.byte_offsets[2] + 4], b"last");
    }

    #[test]
    fn empty_file() {
        assert!(parse(b"").blocks.is_empty());
        assert!(parse(b"\n\n  \n").blocks.is_empty());
    }
}
