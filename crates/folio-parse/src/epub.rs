//! EPUB reader (DESIGN §7.2): zip, `container.xml`, OPF spine, XHTML.
//!
//! Chapters are parsed one at a time with quick-xml. Parsing is lenient:
//! malformed XHTML gives the blocks read so far, unknown entities stay
//! literal. DRM'd or encrypted content is rejected; font obfuscation in
//! `META-INF/encryption.xml` is ignored (DESIGN §7.7).

use std::collections::HashMap;
use std::fmt;
use std::io::{Read, Seek};

use folio_doc::{Block, Chapter, Meta, Run, Style};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

/// Largest XHTML chapter read into memory (DESIGN §7.9 memory budget).
pub const MAX_CHAPTER_BYTES: u64 = 10 << 20;
/// Largest resource (image) read into memory.
pub const MAX_RESOURCE_BYTES: u64 = 16 << 20;

const FONT_OBFUSCATION: [&str; 2] = [
    "http://www.idpf.org/2008/embedding",
    "http://ns.adobe.com/pdf/enc#RC",
];

#[derive(Debug)]
pub enum Error {
    Drm,
    Damaged(String),
    Io(std::io::Error),
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Drm => f.write_str("Can't open: this book has DRM."),
            Error::Damaged(d) => write!(f, "file is damaged: {d}"),
            Error::Io(e) => write!(f, "read error: {e}"),
            Error::TooLarge => f.write_str("File too large"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(e: zip::result::ZipError) -> Self {
        match e {
            zip::result::ZipError::Io(e) => Error::Io(e),
            other => Error::Damaged(other.to_string()),
        }
    }
}

pub struct Epub<R: Read + Seek> {
    zip: zip::ZipArchive<R>,
    meta: Meta,
    /// Full zip paths of the spine documents, in reading order.
    spine: Vec<String>,
}

impl<R: Read + Seek> Epub<R> {
    pub fn open(r: R) -> Result<Self, Error> {
        let mut zip = zip::ZipArchive::new(r)?;
        let container = read_text(&mut zip, "META-INF/container.xml", MAX_CHAPTER_BYTES)
            .map_err(|_| Error::Damaged("no container".into()))?;
        let opf_path = first_attr(&container, b"rootfile", b"full-path")
            .ok_or_else(|| Error::Damaged("no rootfile".into()))?;

        if zip.index_for_name("META-INF/encryption.xml").is_some() {
            let enc = read_text(&mut zip, "META-INF/encryption.xml", MAX_CHAPTER_BYTES)?;
            if encryption_is_drm(&enc) {
                return Err(Error::Drm);
            }
        }

        let opf = read_text(&mut zip, &opf_path, MAX_CHAPTER_BYTES)
            .map_err(|_| Error::Damaged("no package file".into()))?;
        let (meta, spine) = parse_opf(&opf, parent_dir(&opf_path));
        if spine.is_empty() {
            return Err(Error::Damaged("empty spine".into()));
        }
        Ok(Epub { zip, meta, spine })
    }

    pub fn meta(&self) -> Meta {
        self.meta.clone()
    }

    pub fn spine_len(&self) -> usize {
        self.spine.len()
    }

    /// Parse one spine document. A document the spine names but the zip does
    /// not hold gets a one-line note in place of its text, so the reader
    /// shows why the page is short instead of a silent blank page.
    pub fn chapter(&mut self, idx: usize) -> Result<Chapter, Error> {
        let path = self
            .spine
            .get(idx)
            .ok_or_else(|| Error::Damaged("no such chapter".into()))?
            .clone();
        let xhtml = match read_text(&mut self.zip, &path, MAX_CHAPTER_BYTES) {
            Ok(t) => t,
            Err(Error::Damaged(_)) => return Ok(missing_chapter()),
            Err(e) => return Err(e),
        };
        Ok(Chapter {
            blocks: xhtml_to_blocks(&xhtml, &path),
            byte_offsets: Vec::new(),
        })
    }

    /// Read a resource (for images), by full zip path.
    pub fn read_resource(&mut self, path: &str) -> Result<Vec<u8>, Error> {
        read_bytes(&mut self.zip, path, MAX_RESOURCE_BYTES)
    }
}

/// The stand-in for a spine document that is not in the zip.
fn missing_chapter() -> Chapter {
    Chapter {
        blocks: vec![Block::Paragraph(vec![Run::plain(
            "This part of the book is missing from the file.",
        )])],
        byte_offsets: Vec::new(),
    }
}

fn read_bytes<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    path: &str,
    cap: u64,
) -> Result<Vec<u8>, Error> {
    let f = zip.by_name(path)?;
    let mut buf = Vec::new();
    f.take(cap + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > cap {
        return Err(Error::TooLarge);
    }
    Ok(buf)
}

fn read_text<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    path: &str,
    cap: u64,
) -> Result<String, Error> {
    let b = read_bytes(zip, path, cap)?;
    let s = String::from_utf8_lossy(&b).into_owned();
    Ok(s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s))
}

fn reader(s: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_reader(s.as_bytes());
    let c = r.config_mut();
    c.trim_text(false);
    c.check_end_names = false;
    c.allow_unmatched_ends = true;
    r
}

fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// Attribute value by local name, entity-decoded.
fn attr(e: &BytesStart, name: &[u8]) -> Option<String> {
    e.attributes()
        .with_checks(false)
        .flatten()
        .find(|a| local(a.key.as_ref()) == name)
        .map(|a| decode_entities(&String::from_utf8_lossy(&a.value)))
}

fn first_attr(xml: &str, elem: &[u8], name: &[u8]) -> Option<String> {
    let mut r = reader(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if local(e.name().as_ref()) == elem => {
                return attr(&e, name);
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// True if any encrypted resource uses something other than font obfuscation.
fn encryption_is_drm(xml: &str) -> bool {
    let mut r = reader(xml);
    let mut in_data = false;
    let mut algos: Vec<String> = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"EncryptedData" => {
                    in_data = true;
                    algos.clear();
                }
                b"EncryptionMethod" if in_data => {
                    algos.push(attr(&e, b"Algorithm").unwrap_or_default());
                }
                _ => {}
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"EncryptedData" => {
                in_data = false;
                if algos.is_empty()
                    || algos
                        .iter()
                        .any(|a| !FONT_OBFUSCATION.contains(&a.as_str()))
                {
                    return true;
                }
            }
            Ok(Event::Eof) => return false,
            // Unreadable encryption.xml: be safe and treat as DRM.
            Err(_) => return true,
            _ => {}
        }
    }
}

fn parse_opf(opf: &str, dir: &str) -> (Meta, Vec<String>) {
    let mut r = reader(opf);
    let mut meta = Meta::default();
    let mut manifest: HashMap<String, String> = HashMap::new();
    let mut idrefs = Vec::new();
    let mut text_target: Option<u8> = None; // b't' title, b'c' creator
    let mut buf = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"title" if meta.title.is_none() => {
                    text_target = Some(b't');
                    buf.clear();
                }
                b"creator" if meta.author.is_none() => {
                    text_target = Some(b'c');
                    buf.clear();
                }
                b"item" => add_item(&e, &mut manifest),
                b"itemref" => idrefs.extend(attr(&e, b"idref")),
                _ => {}
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"item" => add_item(&e, &mut manifest),
                b"itemref" => idrefs.extend(attr(&e, b"idref")),
                _ => {}
            },
            Ok(Event::Text(t)) if text_target.is_some() => {
                buf.push_str(&String::from_utf8_lossy(&t))
            }
            Ok(Event::CData(t)) if text_target.is_some() => {
                buf.push_str(&String::from_utf8_lossy(&t))
            }
            Ok(Event::GeneralRef(r)) if text_target.is_some() => {
                let name = String::from_utf8_lossy(&r);
                match entity(&name) {
                    Some(c) => buf.push(c),
                    None => buf.push_str(&format!("&{name};")),
                }
            }
            Ok(Event::End(_)) => {
                if let Some(which) = text_target.take() {
                    let v = collapse(&decode_entities(&buf));
                    let v = v.trim();
                    if !v.is_empty() {
                        let slot = if which == b't' {
                            &mut meta.title
                        } else {
                            &mut meta.author
                        };
                        *slot = Some(v.to_string());
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let spine = idrefs
        .iter()
        .filter_map(|id| manifest.get(id))
        .filter_map(|href| join_path(dir, &percent_decode(href)))
        .collect();
    (meta, spine)
}

fn add_item(e: &BytesStart, manifest: &mut HashMap<String, String>) {
    if let (Some(id), Some(href)) = (attr(e, b"id"), attr(e, b"href")) {
        manifest.insert(id, href);
    }
}

fn parent_dir(path: &str) -> &str {
    path.rfind('/').map(|i| &path[..i]).unwrap_or("")
}

/// Join a relative `href` to `dir` inside the zip. Strips `#frag` and
/// `?query`. None for absolute paths, URLs, or paths escaping the root.
pub fn join_path(dir: &str, href: &str) -> Option<String> {
    let href = href.split(['#', '?']).next().unwrap_or("");
    if href.is_empty() || href.starts_with('/') || href.contains("://") || href.starts_with("data:")
    {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decode XML and common HTML entities. Unknown entities stay literal.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..]
            .find(|c: char| c == ';' || c == '&' || c.is_whitespace())
            .map(|j| j + 1);
        let decoded = match end {
            Some(j) if rest.as_bytes()[j] == b';' => entity(&rest[1..j]).map(|c| (c, j + 1)),
            _ => None,
        };
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let v = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(v);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "hellip" => '…',
        "shy" => '\u{ad}',
        "copy" => '©',
        "eacute" => 'é',
        "times" => '×',
        "bull" => '•',
        "middot" => '·',
        "laquo" => '«',
        "raquo" => '»',
        _ => return None,
    })
}

/// Collapse runs of HTML whitespace to one space.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
            space = true;
        } else {
            if space {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

// ---------------------------------------------------------------------------
// XHTML to blocks
// ---------------------------------------------------------------------------

enum Frame {
    /// Body, div, section, td-less containers: blocks flow into the parent.
    Flow {
        tag: Vec<u8>,
    },
    Quote(Vec<Block>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
    Table(Vec<Vec<Vec<Run>>>),
    Row(Vec<Vec<Run>>),
}

#[derive(Default)]
struct Builder {
    frames: Vec<Frame>,
    out: Vec<Block>,
    /// Inline runs of the paragraph or heading being built.
    runs: Vec<Run>,
    heading: Option<u8>,
    in_cell: bool,
    pre: Option<String>,
    styles: Vec<(Vec<u8>, Style, Option<String>)>,
}

impl Builder {
    fn style(&self) -> (Style, Option<String>) {
        let mut s = Style::PLAIN;
        let mut link = None;
        for (_, st, l) in &self.styles {
            s.bold |= st.bold;
            s.italic |= st.italic;
            s.code |= st.code;
            if l.is_some() {
                link = l.clone();
            }
        }
        (s, link)
    }

    fn push_text(&mut self, text: &str) {
        if let Some(pre) = &mut self.pre {
            pre.push_str(text);
            return;
        }
        let t = collapse(text);
        if t.is_empty() {
            return;
        }
        // No leading space at the start of a paragraph.
        let at_start = self
            .runs
            .iter()
            .all(|r| r.text.is_empty() || r.text.ends_with('\n'));
        let t = if at_start {
            t.trim_start().to_string()
        } else {
            t
        };
        if t.is_empty() {
            return;
        }
        // Avoid double spaces across runs.
        let t = if t.starts_with(' ') && self.runs.last().is_some_and(|r| r.text.ends_with(' ')) {
            t[1..].to_string()
        } else {
            t
        };
        let (style, link) = self.style();
        match self.runs.last_mut() {
            Some(r) if r.style == style && r.link == link => r.text.push_str(&t),
            _ => self.runs.push(Run {
                text: t,
                style,
                link,
            }),
        }
    }

    fn push_break(&mut self) {
        if let Some(pre) = &mut self.pre {
            pre.push('\n');
            return;
        }
        if let Some(r) = self.runs.last_mut() {
            while r.text.ends_with(' ') {
                r.text.pop();
            }
        }
        let (style, link) = self.style();
        self.runs.push(Run {
            text: "\n".into(),
            style,
            link,
        });
    }

    fn take_runs(&mut self) -> Vec<Run> {
        let mut runs = std::mem::take(&mut self.runs);
        // Trim the end.
        while let Some(r) = runs.last_mut() {
            let t = r.text.trim_end_matches([' ', '\n']).len();
            r.text.truncate(t);
            if r.text.is_empty() {
                runs.pop();
            } else {
                break;
            }
        }
        runs.retain(|r| !r.text.is_empty());
        runs
    }

    /// Finish the open paragraph or heading, if it has text.
    fn flush(&mut self) {
        if self.in_cell {
            return;
        }
        let runs = self.take_runs();
        let level = self.heading.take();
        if runs.is_empty() {
            return;
        }
        let block = match level {
            Some(level) => Block::Heading { level, text: runs },
            None => Block::Paragraph(runs),
        };
        self.emit(block);
    }

    /// Add a finished block to the innermost block container.
    fn emit(&mut self, block: Block) {
        for f in self.frames.iter_mut().rev() {
            match f {
                Frame::Quote(v) | Frame::Item(v) => {
                    v.push(block);
                    return;
                }
                // Text directly inside a <ul> (no <li>) becomes its own item.
                Frame::List { items, .. } => {
                    items.push(vec![block]);
                    return;
                }
                Frame::Table(_) | Frame::Row(_) => return,
                Frame::Flow { .. } => {}
            }
        }
        self.out.push(block);
    }

    fn start(&mut self, e: &BytesStart, base: &str) {
        let name = e.name();
        let tag = local(name.as_ref()).to_ascii_lowercase();
        match tag.as_slice() {
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                self.flush();
                self.heading = Some(tag[1] - b'0');
            }
            b"p" | b"div" | b"section" | b"article" | b"body" | b"header" | b"footer"
            | b"aside" | b"figure" | b"figcaption" | b"nav" | b"main" | b"dl" | b"dt" | b"dd"
            | b"center" => {
                self.flush();
                self.frames.push(Frame::Flow { tag });
            }
            b"blockquote" => {
                self.flush();
                self.frames.push(Frame::Quote(Vec::new()));
            }
            b"ul" | b"ol" => {
                self.flush();
                let start = attr(e, b"start")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(1);
                self.frames.push(Frame::List {
                    ordered: tag == b"ol",
                    start,
                    items: Vec::new(),
                });
            }
            b"li" => {
                self.flush();
                self.frames.push(Frame::Item(Vec::new()));
            }
            b"pre" => {
                self.flush();
                self.pre = Some(String::new());
            }
            b"table" => {
                self.flush();
                self.frames.push(Frame::Table(Vec::new()));
            }
            b"tr" => self.frames.push(Frame::Row(Vec::new())),
            b"td" | b"th" => {
                self.in_cell = true;
                self.runs.clear();
            }
            b"br" => self.push_break(),
            b"hr" => {
                self.flush();
                self.emit(Block::Rule);
            }
            b"img" | b"image" => {
                let src = attr(e, b"src").or_else(|| attr(e, b"href"));
                if let Some(src) =
                    src.and_then(|s| join_path(parent_dir(base), &percent_decode(&s)))
                {
                    self.flush();
                    let alt = attr(e, b"alt").unwrap_or_default();
                    self.emit(Block::Image { src, alt });
                }
            }
            b"b" | b"strong" => self.styles.push((tag, Style::BOLD, None)),
            b"i" | b"em" | b"cite" | b"var" | b"dfn" => {
                self.styles.push((tag, Style::ITALIC, None))
            }
            b"code" | b"tt" | b"kbd" | b"samp" => self.styles.push((
                tag,
                Style {
                    code: true,
                    ..Style::PLAIN
                },
                None,
            )),
            b"a" => {
                let href = attr(e, b"href");
                self.styles.push((tag, Style::PLAIN, href));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: &[u8]) {
        let tag = tag.to_ascii_lowercase();
        match tag.as_slice() {
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => self.flush(),
            b"blockquote" => {
                self.flush();
                if let Some(pos) = self
                    .frames
                    .iter()
                    .rposition(|f| matches!(f, Frame::Quote(_)))
                {
                    self.close_to(pos);
                    if let Some(Frame::Quote(v)) = self.frames.pop() {
                        if !v.is_empty() {
                            self.emit(Block::Quote(v));
                        }
                    }
                }
            }
            b"li" => {
                self.flush();
                if let Some(pos) = self
                    .frames
                    .iter()
                    .rposition(|f| matches!(f, Frame::Item(_)))
                {
                    self.close_to(pos);
                    if let Some(Frame::Item(v)) = self.frames.pop() {
                        if let Some(Frame::List { items, .. }) = self.frames.last_mut() {
                            items.push(v);
                        } else {
                            for b in v {
                                self.emit(b);
                            }
                        }
                    }
                }
            }
            b"ul" | b"ol" => {
                self.flush();
                if let Some(pos) = self
                    .frames
                    .iter()
                    .rposition(|f| matches!(f, Frame::List { .. }))
                {
                    self.close_to(pos);
                    if let Some(Frame::List {
                        ordered,
                        start,
                        items,
                    }) = self.frames.pop()
                    {
                        if !items.is_empty() {
                            self.emit(Block::List {
                                ordered,
                                start,
                                items,
                            });
                        }
                    }
                }
            }
            b"pre" => {
                if let Some(code) = self.pre.take() {
                    let code = code.trim_matches('\n').to_string();
                    if !code.is_empty() {
                        self.emit(Block::Code(code));
                    }
                }
            }
            b"td" | b"th" => {
                if self.in_cell {
                    self.in_cell = false;
                    let runs = self.take_runs();
                    if let Some(Frame::Row(cells)) = self.frames.last_mut() {
                        cells.push(runs);
                    }
                }
            }
            b"tr" => {
                if let Some(pos) = self.frames.iter().rposition(|f| matches!(f, Frame::Row(_))) {
                    self.close_to(pos);
                    if let Some(Frame::Row(cells)) = self.frames.pop() {
                        if let Some(Frame::Table(rows)) = self.frames.last_mut() {
                            rows.push(cells);
                        }
                    }
                }
            }
            b"table" => {
                self.in_cell = false;
                if let Some(pos) = self
                    .frames
                    .iter()
                    .rposition(|f| matches!(f, Frame::Table(_)))
                {
                    self.close_to(pos);
                    if let Some(Frame::Table(rows)) = self.frames.pop() {
                        if !rows.is_empty() {
                            self.emit(Block::Table { rows });
                        }
                    }
                }
            }
            b"b" | b"strong" | b"i" | b"em" | b"cite" | b"var" | b"dfn" | b"code" | b"tt"
            | b"kbd" | b"samp" | b"a" => {
                if let Some(pos) = self.styles.iter().rposition(|(t, _, _)| *t == tag) {
                    self.styles.truncate(pos);
                }
            }
            _ => {
                if let Some(pos) = self
                    .frames
                    .iter()
                    .rposition(|f| matches!(f, Frame::Flow { tag: t } if *t == tag))
                {
                    self.flush();
                    self.close_to(pos);
                    self.frames.pop();
                }
            }
        }
    }

    /// Close (unclosed) frames above index `pos`, keeping their content.
    fn close_to(&mut self, pos: usize) {
        while self.frames.len() > pos + 1 {
            let tag: Vec<u8> = match self.frames.last() {
                Some(Frame::Quote(_)) => b"blockquote".to_vec(),
                Some(Frame::List { .. }) => b"ul".to_vec(),
                Some(Frame::Item(_)) => b"li".to_vec(),
                Some(Frame::Table(_)) => b"table".to_vec(),
                Some(Frame::Row(_)) => b"tr".to_vec(),
                Some(Frame::Flow { tag }) => tag.clone(),
                None => return,
            };
            let before = self.frames.len();
            self.end(&tag);
            if self.frames.len() == before {
                self.frames.pop();
            }
        }
    }

    fn finish(mut self) -> Vec<Block> {
        if let Some(code) = self.pre.take() {
            if !code.trim().is_empty() {
                self.emit(Block::Code(code));
            }
        }
        self.flush();
        if !self.frames.is_empty() {
            self.close_to(0);
            let tag: Vec<u8> = match self.frames.last() {
                Some(Frame::Quote(_)) => b"blockquote".to_vec(),
                Some(Frame::List { .. }) => b"ul".to_vec(),
                Some(Frame::Item(_)) => b"li".to_vec(),
                Some(Frame::Table(_)) => b"table".to_vec(),
                Some(Frame::Row(_)) => b"tr".to_vec(),
                Some(Frame::Flow { tag }) => tag.clone(),
                None => Vec::new(),
            };
            self.end(&tag);
        }
        self.out
    }
}

fn hidden(e: &BytesStart) -> bool {
    e.attributes()
        .with_checks(false)
        .flatten()
        .any(|a| match local(a.key.as_ref()) {
            b"hidden" => true,
            b"style" => {
                let v: String = String::from_utf8_lossy(&a.value)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                v.to_ascii_lowercase().contains("display:none")
            }
            _ => false,
        })
}

const SKIP: [&[u8]; 5] = [b"head", b"script", b"style", b"title", b"noscript"];

/// Convert one XHTML document to blocks. `base_path` is its full zip path,
/// used to resolve image sources.
pub fn xhtml_to_blocks(xhtml: &str, base_path: &str) -> Vec<Block> {
    let mut r = reader(xhtml);
    let mut b = Builder::default();
    // Depth inside a skipped subtree (0 = not skipping).
    let mut skip = 0usize;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                if skip > 0 {
                    skip += 1;
                } else if hidden(&e)
                    || SKIP.contains(&local(e.name().as_ref()).to_ascii_lowercase().as_slice())
                {
                    skip = 1;
                } else {
                    b.start(&e, base_path);
                }
            }
            Ok(Event::Empty(e)) => {
                if skip == 0 && !hidden(&e) {
                    let name = local(e.name().as_ref()).to_ascii_lowercase();
                    b.start(&e, base_path);
                    // Self-closing containers (<p/>, <td/>) end right away.
                    if !matches!(name.as_slice(), b"br" | b"hr" | b"img" | b"image") {
                        b.end(&name);
                    }
                }
            }
            Ok(Event::End(e)) => {
                if skip > 0 {
                    skip -= 1;
                } else {
                    b.end(local(e.name().as_ref()));
                }
            }
            Ok(Event::Text(t)) if skip == 0 => {
                b.push_text(&decode_entities(&String::from_utf8_lossy(&t)))
            }
            Ok(Event::CData(t)) if skip == 0 => b.push_text(&String::from_utf8_lossy(&t)),
            Ok(Event::GeneralRef(r)) if skip == 0 => {
                let name = String::from_utf8_lossy(&r);
                match entity(&name) {
                    Some(c) => b.push_text(&c.to_string()),
                    None => b.push_text(&format!("&{name};")),
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_doc::runs_text;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    fn opf(title: &str) -> String {
        format!(
            r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>{title}</dc:title><dc:creator>Jane Q. Writer</dc:creator>
  </metadata>
  <manifest>
    <item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/c%202.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c2"/><itemref idref="missing"/><itemref idref="c1"/></spine>
</package>"#
        )
    }

    fn page(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title><style>p {{}}</style></head>
<body>{body}</body></html>"#
        )
    }

    fn build(files: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let o = SimpleFileOptions::default();
        for (name, data) in files {
            w.start_file(*name, o).unwrap();
            w.write_all(data.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn book(c1: &str, extra: &[(&str, &str)]) -> Result<Epub<Cursor<Vec<u8>>>, Error> {
        let opf = opf("My &amp; Book");
        let c1 = page(c1);
        let c2 = page("<p>Second file, read first.</p>");
        let mut files = vec![
            ("mimetype", "application/epub+zip"),
            ("META-INF/container.xml", CONTAINER),
            ("OEBPS/content.opf", opf.as_str()),
            ("OEBPS/text/c1.xhtml", c1.as_str()),
            ("OEBPS/text/c 2.xhtml", c2.as_str()),
        ];
        files.extend_from_slice(extra);
        Epub::open(Cursor::new(build(&files)))
    }

    fn para_text(b: &Block) -> String {
        match b {
            Block::Paragraph(r) | Block::Heading { text: r, .. } => runs_text(r),
            other => panic!("not text: {other:?}"),
        }
    }

    #[test]
    fn spine_order_and_meta() {
        let mut e = book("<p>One</p>", &[]).unwrap();
        assert_eq!(e.spine_len(), 2);
        assert_eq!(e.meta().title.as_deref(), Some("My & Book"));
        assert_eq!(e.meta().author.as_deref(), Some("Jane Q. Writer"));
        let first = e.chapter(0).unwrap();
        assert_eq!(para_text(&first.blocks[0]), "Second file, read first.");
        assert_eq!(para_text(&e.chapter(1).unwrap().blocks[0]), "One");
        assert!(e.chapter(1).unwrap().byte_offsets.is_empty());
    }

    #[test]
    fn display_none_and_hidden_skipped() {
        let blocks = xhtml_to_blocks(
            &page(
                r#"<p>a</p><div style="color:red; display : none"><p>gone<br/></p><img src="x.png"/></div><p hidden="">also gone</p><p>b</p>"#,
            ),
            "c.xhtml",
        );
        let t: Vec<String> = blocks.iter().map(para_text).collect();
        assert_eq!(t, ["a", "b"]);
    }

    #[test]
    fn styles_whitespace_and_entities() {
        let blocks = xhtml_to_blocks(
            &page("<h2>Head&nbsp;ing</h2><p>\n  Hello   <b>bold</b> <i>it&mdash;al</i>&amp; &unknown; x<br/>line&#x41;</p>"),
            "c.xhtml",
        );
        assert_eq!(
            blocks[0],
            Block::Heading {
                level: 2,
                text: vec![Run::plain("Head\u{a0}ing")]
            }
        );
        let Block::Paragraph(runs) = &blocks[1] else {
            panic!()
        };
        assert_eq!(runs_text(runs), "Hello bold it—al& &unknown; x\nlineA");
        assert!(runs.iter().any(|r| r.style.bold && r.text == "bold"));
        assert!(runs.iter().any(|r| r.style.italic && r.text == "it—al"));
    }

    #[test]
    fn nested_lists() {
        let blocks = xhtml_to_blocks(
            &page(r#"<ol start="3"><li>one</li><li>two<ul><li>inner</li></ul></li></ol>"#),
            "c.xhtml",
        );
        let Block::List {
            ordered: true,
            start: 3,
            items,
        } = &blocks[0]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(items.len(), 2);
        assert_eq!(para_text(&items[0][0]), "one");
        assert_eq!(para_text(&items[1][0]), "two");
        let Block::List {
            ordered: false,
            items: inner,
            ..
        } = &items[1][1]
        else {
            panic!()
        };
        assert_eq!(para_text(&inner[0][0]), "inner");
    }

    #[test]
    fn quote_pre_table_rule() {
        let blocks = xhtml_to_blocks(
            &page("<blockquote><p>q</p></blockquote><pre>a  b\n  c</pre><hr/><table><tr><th>H</th><td>v <b>w</b></td></tr></table>"),
            "c.xhtml",
        );
        assert!(matches!(&blocks[0], Block::Quote(v) if para_text(&v[0]) == "q"));
        assert_eq!(blocks[1], Block::Code("a  b\n  c".into()));
        assert_eq!(blocks[2], Block::Rule);
        let Block::Table { rows } = &blocks[3] else {
            panic!()
        };
        assert_eq!(runs_text(&rows[0][0]), "H");
        assert_eq!(runs_text(&rows[0][1]), "v w");
    }

    #[test]
    fn image_paths_resolve() {
        let blocks = xhtml_to_blocks(
            &page(
                r#"<p>before <img src="../images/a%20b.png" alt="A"/> after</p><svg><image xlink:href="../images/c.jpg"/></svg>"#,
            ),
            "OEBPS/text/c1.xhtml",
        );
        assert_eq!(para_text(&blocks[0]), "before");
        assert_eq!(
            blocks[1],
            Block::Image {
                src: "OEBPS/images/a b.png".into(),
                alt: "A".into()
            }
        );
        assert_eq!(para_text(&blocks[2]), "after");
        assert_eq!(
            blocks[3],
            Block::Image {
                src: "OEBPS/images/c.jpg".into(),
                alt: String::new()
            }
        );
        assert_eq!(join_path("a", "../../x"), None);
        assert_eq!(join_path("a/b", "../c.png#f"), Some("a/c.png".into()));
    }

    const ENC: &str = r#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
<enc:EncryptedData><enc:EncryptionMethod Algorithm="ALGO"/>
<enc:CipherData><enc:CipherReference URI="OEBPS/FILE"/></enc:CipherData></enc:EncryptedData></encryption>"#;

    #[test]
    fn drm_rejected() {
        let enc = ENC
            .replace("ALGO", "http://www.w3.org/2001/04/xmlenc#aes256-cbc")
            .replace("FILE", "text/c1.xhtml");
        let r = book("<p>x</p>", &[("META-INF/encryption.xml", &enc)]);
        assert!(matches!(r, Err(Error::Drm)));
        assert_eq!(Error::Drm.to_string(), "Can't open: this book has DRM.");
    }

    #[test]
    fn font_obfuscation_allowed() {
        let enc = ENC
            .replace("ALGO", "http://www.idpf.org/2008/embedding")
            .replace("FILE", "fonts/a.otf");
        assert!(book("<p>x</p>", &[("META-INF/encryption.xml", &enc)]).is_ok());
    }

    #[test]
    fn missing_container_is_damaged() {
        let r = Epub::open(Cursor::new(build(&[("mimetype", "application/epub+zip")])));
        assert!(matches!(r, Err(Error::Damaged(_))));
        let r = Epub::open(Cursor::new(b"not a zip".to_vec()));
        assert!(matches!(r, Err(Error::Damaged(_))));
    }

    #[test]
    fn malformed_xhtml_is_partial_not_panic() {
        let blocks = xhtml_to_blocks(
            "<html><body><p>ok</p><p>unclosed <b>bold<div>x</p></i><p",
            "c.xhtml",
        );
        assert_eq!(para_text(&blocks[0]), "ok");
        assert!(blocks.len() >= 2);
        // Truncated input.
        let _ = xhtml_to_blocks("<html><body><ul><li>a<li>b", "c.xhtml");
    }

    #[test]
    fn resource_cap() {
        let mut e = book("<p>x</p>", &[("OEBPS/images/a.png", "PNGDATA")]).unwrap();
        assert_eq!(e.read_resource("OEBPS/images/a.png").unwrap(), b"PNGDATA");
        assert!(e.read_resource("nope").is_err());
    }
}
