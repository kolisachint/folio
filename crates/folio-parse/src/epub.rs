//! EPUB reader (DESIGN §7.2): zip, `container.xml`, OPF spine, XHTML.
//!
//! Chapters are parsed one at a time with quick-xml. Parsing is lenient:
//! malformed XHTML gives the blocks read so far, unknown entities stay
//! literal. DRM'd or encrypted content is rejected; font obfuscation in
//! `META-INF/encryption.xml` is ignored (DESIGN §7.7).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read, Seek};

use folio_doc::{Block, Chapter, Meta, Run, Style};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

/// Largest XHTML chapter read into memory (DESIGN §7.9 memory budget).
pub const MAX_CHAPTER_BYTES: u64 = 10 << 20;
/// Largest resource (image) read into memory.
pub const MAX_RESOURCE_BYTES: u64 = 16 << 20;
/// Most TOC entries read from one nav or NCX document. EPUBs are
/// untrusted and the device has ~100 MB usable RAM, so a nav naming
/// 100k chapters must not turn into 100k stored labels.
pub const MAX_TOC_ENTRIES: usize = 4096;
/// Longest TOC label stored, in chars. A footer shows one line; a
/// longer label is truncated (which `layout::fit` would cut anyway).
pub const MAX_TOC_LABEL_CHARS: usize = 200;
/// Raw label text kept while streaming a TOC entry. Entities decode to
/// fewer bytes than their spelling, so this allows generous headroom
/// over `MAX_TOC_LABEL_CHARS` while bounding one runaway label.
const MAX_LABEL_RAW_BYTES: usize = 8192;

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
    zip: RefCell<zip::ZipArchive<R>>,
    meta: Meta,
    /// Full zip paths of the spine documents, in reading order.
    spine: Vec<String>,
    /// Zip path of the EPUB 3 nav and EPUB 2 NCX, if the OPF named them.
    nav: Option<String>,
    ncx: Option<String>,
    /// TOC label per spine document (EPUB 3 nav or EPUB 2 NCX), if any.
    /// Built on the first [`chapter_title`](Epub::chapter_title) call:
    /// opening a book for its library metadata must not parse the TOC.
    titles: RefCell<Option<Vec<Option<String>>>>,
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
        let Package {
            meta,
            spine,
            nav,
            ncx,
        } = parse_opf(&opf, parent_dir(&opf_path));
        if spine.is_empty() {
            return Err(Error::Damaged("empty spine".into()));
        }
        Ok(Epub {
            zip: RefCell::new(zip),
            meta,
            spine,
            nav,
            ncx,
            titles: RefCell::new(None),
        })
    }

    pub fn meta(&self) -> Meta {
        self.meta.clone()
    }

    pub fn spine_len(&self) -> usize {
        self.spine.len()
    }

    /// The TOC label for spine document `idx` (EPUB 3 `nav` or EPUB 2 NCX).
    pub fn chapter_title(&self, idx: usize) -> Option<String> {
        self.load_titles();
        let titles = self.titles.borrow();
        titles
            .as_ref()
            .and_then(|t| t.get(idx).and_then(|label| label.clone()))
    }

    /// Parse the nav or NCX once and cache its labels.
    fn load_titles(&self) {
        let loaded = self.titles.borrow().is_some();
        if loaded {
            return;
        }
        let built = {
            let mut zip = self.zip.borrow_mut();
            toc_titles(
                &mut zip,
                self.nav.as_deref(),
                self.ncx.as_deref(),
                &self.spine,
            )
        };
        *self.titles.borrow_mut() = Some(built);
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
        let xhtml = match read_text(&mut *self.zip.borrow_mut(), &path, MAX_CHAPTER_BYTES) {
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
        read_bytes(&mut *self.zip.borrow_mut(), path, MAX_RESOURCE_BYTES)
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

/// What the package file (OPF) says: metadata, the spine order, and the
/// paths of the TOC documents (EPUB 3 nav, EPUB 2 NCX) when there are any.
struct Package {
    meta: Meta,
    spine: Vec<String>,
    nav: Option<String>,
    ncx: Option<String>,
}

fn parse_opf(opf: &str, dir: &str) -> Package {
    let mut r = reader(opf);
    let mut meta = Meta::default();
    let mut manifest: HashMap<String, String> = HashMap::new();
    let mut idrefs = Vec::new();
    let mut nav_href = None;
    let mut ncx_id = None;
    let mut ncx_href = None;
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
                b"item" => add_item(&e, &mut manifest, &mut nav_href, &mut ncx_href),
                b"spine" => ncx_id = attr(&e, b"toc"),
                b"itemref" => idrefs.extend(attr(&e, b"idref")),
                _ => {}
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"item" => add_item(&e, &mut manifest, &mut nav_href, &mut ncx_href),
                b"spine" => ncx_id = attr(&e, b"toc"),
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
    let spine: Vec<String> = idrefs
        .iter()
        .filter_map(|id| manifest.get(id))
        .filter_map(|href| join_path(dir, &percent_decode(href)))
        .collect();
    // The NCX is either the spine's `toc` item or the item with its media type.
    let ncx = ncx_id
        .and_then(|id| manifest.get(&id).cloned())
        .or(ncx_href)
        .and_then(|href| join_path(dir, &percent_decode(&href)));
    let nav = nav_href.and_then(|href| join_path(dir, &percent_decode(&href)));
    Package {
        meta,
        spine,
        nav,
        ncx,
    }
}

fn add_item(
    e: &BytesStart,
    manifest: &mut HashMap<String, String>,
    nav: &mut Option<String>,
    ncx: &mut Option<String>,
) {
    let (Some(id), Some(href)) = (attr(e, b"id"), attr(e, b"href")) else {
        return;
    };
    if attr(e, b"properties").is_some_and(|p| p.split_whitespace().any(|w| w == "nav")) {
        *nav = Some(href.clone());
    }
    if attr(e, b"media-type").as_deref() == Some("application/x-dtbncx+xml") {
        *ncx = Some(href.clone());
    }
    manifest.insert(id, href);
}

/// Collapse whitespace, trim, and cap a TOC label at
/// `MAX_TOC_LABEL_CHARS` chars (on a char boundary).
fn tidy_label(raw: &str) -> String {
    let collapsed = collapse(&decode_entities(raw));
    let cut: String = collapsed.trim().chars().take(MAX_TOC_LABEL_CHARS).collect();
    cut.trim_end().to_string()
}

/// Append streamed label text, keeping at most `MAX_LABEL_RAW_BYTES`.
fn push_label_text(dst: &mut String, chunk: &str) {
    for c in chunk.chars() {
        if dst.len() + c.len_utf8() > MAX_LABEL_RAW_BYTES {
            return;
        }
        dst.push(c);
    }
}

/// Store one TOC label if its href resolves to a spine document that
/// has no label yet. Non-spine hrefs are dropped here, while streaming,
/// so no unbounded entry list is ever built.
fn insert_label(
    labels: &mut HashMap<String, String>,
    spine: &HashSet<&str>,
    dir: &str,
    href: &str,
    raw_label: &str,
) -> bool {
    let Some(path) = join_path(dir, &percent_decode(href)) else {
        return false;
    };
    if !spine.contains(path.as_str()) || labels.contains_key(&path) {
        return false;
    }
    let label = tidy_label(raw_label);
    if label.is_empty() {
        return false;
    }
    labels.insert(path, label);
    true
}

#[cfg(test)]
thread_local! {
    static TOC_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// TOC labels for each spine document: the EPUB 3 nav first, else the NCX.
/// A label is matched to a spine document by its resolved zip path, so
/// `href` fragments and `../` in the TOC do not matter.
fn toc_titles<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    nav: Option<&str>,
    ncx: Option<&str>,
    spine: &[String],
) -> Vec<Option<String>> {
    #[cfg(test)]
    TOC_PARSES.with(|c| c.set(c.get() + 1));
    let spine_set: HashSet<&str> = spine.iter().map(String::as_str).collect();
    let mut labels: HashMap<String, String> = HashMap::new();
    let mut read = |path: &str, is_ncx: bool| -> bool {
        let Ok(text) = read_text(zip, path, MAX_CHAPTER_BYTES) else {
            return false;
        };
        if is_ncx {
            collect_ncx_labels(&text, parent_dir(path), &spine_set, &mut labels);
        } else {
            collect_nav_labels(&text, parent_dir(path), &spine_set, &mut labels);
        }
        !labels.is_empty()
    };
    // The nav is preferred; a missing or empty one falls back to the NCX.
    if !nav.is_some_and(|p| read(p, false)) {
        if let Some(p) = ncx {
            read(p, true);
        }
    }
    spine.iter().map(|p| labels.get(p).cloned()).collect()
}

/// True if any `<nav>` carries an `epub:type` attribute.
fn nav_has_typed_nav(xhtml: &str) -> bool {
    let mut r = reader(xhtml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if local(e.name().as_ref()) == b"nav" && attr(&e, b"type").is_some() {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// Stream an EPUB 3 nav document into `labels`, in document order (the
/// first label for a spine document wins). At most `MAX_TOC_ENTRIES`
/// entries are read. When any nav is typed (`epub:type` present), only
/// the `toc` nav's links count — page-list and landmarks navs name
/// pages and landmarks, not chapters; an untyped nav (legacy books)
/// still counts on its own.
fn collect_nav_labels(
    xhtml: &str,
    dir: &str,
    spine: &HashSet<&str>,
    labels: &mut HashMap<String, String>,
) {
    let typed = nav_has_typed_nav(xhtml);
    let mut r = reader(xhtml);
    let mut nav_stack: Vec<bool> = Vec::new(); // is-toc, per open nav
    let mut href: Option<String> = None;
    let mut label = String::new();
    let mut entries = 0usize;
    'outer: loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"nav" => {
                    let toc =
                        attr(&e, b"type").is_some_and(|t| t.split_whitespace().any(|w| w == "toc"));
                    nav_stack.push(toc);
                }
                b"a" if !nav_stack.is_empty() => {
                    href = attr(&e, b"href");
                    label.clear();
                }
                _ => {}
            },
            Ok(Event::Text(t)) if href.is_some() => {
                push_label_text(&mut label, &String::from_utf8_lossy(&t));
            }
            Ok(Event::CData(t)) if href.is_some() => {
                push_label_text(&mut label, &String::from_utf8_lossy(&t));
            }
            Ok(Event::GeneralRef(rr)) if href.is_some() => {
                push_label_text(&mut label, &format!("&{};", String::from_utf8_lossy(&rr)));
            }
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"a" => {
                    if let Some(h) = href.take() {
                        let in_toc = nav_stack.iter().any(|&t| t);
                        if (!typed || in_toc) && insert_label(labels, spine, dir, &h, &label) {
                            entries += 1;
                            if entries >= MAX_TOC_ENTRIES {
                                break 'outer;
                            }
                        }
                    }
                }
                b"nav" => {
                    nav_stack.pop();
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Stream an EPUB 2 NCX into `labels`, in document order (the first
/// label for a spine document wins). Nested navPoints are flattened;
/// each `content` takes the last `navLabel` text. Only entries inside
/// `<navMap>` count: `<pageList>` and `<navList>` entries name pages
/// and landmarks, not chapters. At most `MAX_TOC_ENTRIES` entries are
/// read, and only spine paths are stored.
fn collect_ncx_labels(
    xml: &str,
    dir: &str,
    spine: &HashSet<&str>,
    labels: &mut HashMap<String, String>,
) {
    let mut r = reader(xml);
    let mut in_nav_map = 0usize;
    // Counters only move on Start: a self-closing `<text/>` or
    // `<navLabel/>` has no text and no matching End to balance it.
    let mut in_label = 0usize;
    let mut in_text = 0usize;
    let mut label = String::new();
    let mut last_label = String::new();
    let mut entries = 0usize;
    'outer: loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"navMap" => in_nav_map += 1,
                b"navPoint" => last_label.clear(),
                b"navLabel" if in_nav_map > 0 => {
                    in_label += 1;
                    label.clear();
                }
                b"text" if in_label > 0 => in_text += 1,
                b"content" if in_nav_map > 0 => {
                    if let Some(src) = attr(&e, b"src") {
                        entries += 1;
                        insert_label(labels, spine, dir, &src, &last_label);
                        if entries >= MAX_TOC_ENTRIES {
                            break 'outer;
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => {
                if in_nav_map > 0 && local(e.name().as_ref()) == b"content" {
                    if let Some(src) = attr(&e, b"src") {
                        entries += 1;
                        insert_label(labels, spine, dir, &src, &last_label);
                        if entries >= MAX_TOC_ENTRIES {
                            break 'outer;
                        }
                    }
                }
            }
            Ok(Event::Text(t)) if in_text > 0 => {
                push_label_text(&mut label, &String::from_utf8_lossy(&t));
            }
            Ok(Event::CData(t)) if in_text > 0 => {
                push_label_text(&mut label, &String::from_utf8_lossy(&t));
            }
            Ok(Event::GeneralRef(rr)) if in_text > 0 => {
                push_label_text(&mut label, &format!("&{};", String::from_utf8_lossy(&rr)));
            }
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"navMap" => in_nav_map = in_nav_map.saturating_sub(1),
                b"text" => in_text = in_text.saturating_sub(1),
                b"navLabel" if in_label > 0 => {
                    in_label -= 1;
                    last_label = std::mem::take(&mut label);
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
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

    const TOC_OPF: &str = r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>TOC Book</dc:title></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/c%202.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c2"/><itemref idref="c1"/></spine>
</package>"#;

    fn toc_book(nav: Option<&str>, ncx: Option<&str>) -> Epub<Cursor<Vec<u8>>> {
        let c1 = page("<p>One</p>");
        let c2 = page("<p>Two</p>");
        let mut files = vec![
            ("mimetype", "application/epub+zip".to_string()),
            ("META-INF/container.xml", CONTAINER.to_string()),
            ("OEBPS/content.opf", TOC_OPF.to_string()),
            ("OEBPS/text/c1.xhtml", c1),
            ("OEBPS/text/c 2.xhtml", c2),
        ];
        if let Some(n) = nav {
            files.push(("OEBPS/nav.xhtml", n.to_string()));
        }
        if let Some(n) = ncx {
            files.push(("OEBPS/toc.ncx", n.to_string()));
        }
        let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (*a, b.as_str())).collect();
        Epub::open(Cursor::new(build(&refs))).unwrap()
    }

    #[test]
    fn epub3_nav_gives_a_title_per_spine_item() {
        let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
            <nav epub:type="toc"><h1>Contents</h1><ol>
              <li><a href="text/c1.xhtml#start">First &amp; One</a></li>
              <li><a href="text/c%202.xhtml">Second</a></li>
            </ol></nav>
            <nav epub:type="landmarks"><ol><li><a href="text/c1.xhtml">Start</a></li></ol></nav>
        </body></html>"#;
        let e = toc_book(Some(nav), None);
        // Spine order is c2 then c1; labels follow the documents, not the order.
        assert_eq!(e.chapter_title(0).as_deref(), Some("Second"));
        assert_eq!(e.chapter_title(1).as_deref(), Some("First & One"));
        assert_eq!(e.chapter_title(2), None);
    }

    #[test]
    fn epub2_ncx_gives_a_title_per_spine_item() {
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
            <navPoint id="a" playOrder="1"><navLabel><text>Alpha</text></navLabel><content src="text/c1.xhtml"/>
              <navPoint id="a1" playOrder="2"><navLabel><text>Alpha Sub</text></navLabel><content src="text/c1.xhtml#sub"/></navPoint>
            </navPoint>
            <navPoint id="b" playOrder="3"><navLabel><text>Beta</text></navLabel><content src="text/c%202.xhtml"/></navPoint>
        </navMap></ncx>"#;
        let e = toc_book(None, Some(ncx));
        assert_eq!(e.chapter_title(0).as_deref(), Some("Beta"));
        // The first entry for a document wins over its nested sub-entries.
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
    }

    #[test]
    fn ncx_page_list_and_nav_list_give_no_titles() {
        // pageList/navList entries before the navMap must not win the
        // title for c1; the navMap entry does.
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/">
            <pageList><navPoint><navLabel><text>Cover Page</text></navLabel><content src="text/c1.xhtml"/></navPoint></pageList>
            <navList><navPoint><navLabel><text>Cover Nav</text></navLabel><content src="text/c1.xhtml"/></navPoint></navList>
            <navMap>
              <navPoint><navLabel><text>Alpha</text></navLabel><content src="text/c1.xhtml"/></navPoint>
              <navPoint><navLabel><text>Beta</text></navLabel><content src="text/c%202.xhtml"/></navPoint>
            </navMap></ncx>"#;
        let e = toc_book(None, Some(ncx));
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
        assert_eq!(e.chapter_title(0).as_deref(), Some("Beta"));
        // With no navMap at all, pageList/navList alone give no titles.
        let only_lists = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/">
            <pageList><navPoint><navLabel><text>Cover Page</text></navLabel><content src="text/c1.xhtml"/></navPoint></pageList>
            <navList><navPoint><navLabel><text>Cover Nav</text></navLabel><content src="text/c%202.xhtml"/></navPoint></navList>
        </ncx>"#;
        let e = toc_book(None, Some(only_lists));
        assert_eq!(e.chapter_title(0), None);
        assert_eq!(e.chapter_title(1), None);
    }

    #[test]
    fn ncx_self_closing_text_does_not_open_a_label() {
        // `<text/>` is Empty, not Start: it must not leave `in_text` stuck
        // open capturing the bare text that follows it.
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
            <navPoint><navLabel><text/>Ghost</navLabel><content src="text/c1.xhtml"/></navPoint>
            <navPoint><navLabel><text>Real</text><text/></navLabel><content src="text/c%202.xhtml"/></navPoint>
        </navMap></ncx>"#;
        let e = toc_book(None, Some(ncx));
        assert_eq!(
            e.chapter_title(1),
            None,
            "bare text after <text/> is no label"
        );
        assert_eq!(e.chapter_title(0).as_deref(), Some("Real"));
    }

    #[test]
    fn nav_with_10000_entries_is_capped() {
        // Directly: 10k distinct spine hrefs store at most the cap.
        let mut doc = String::from(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>"#,
        );
        for i in 0..10_000 {
            doc.push_str(&format!("<li><a href=\"text/g{i}.xhtml\">G{i}</a></li>"));
        }
        doc.push_str("</ol></nav></body></html>");
        let paths: Vec<String> = (0..10_000)
            .map(|i| format!("OEBPS/text/g{i}.xhtml"))
            .collect();
        let spine: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let mut labels = HashMap::new();
        collect_nav_labels(&doc, "OEBPS", &spine, &mut labels);
        assert_eq!(labels.len(), MAX_TOC_ENTRIES);
        assert!(labels.contains_key("OEBPS/text/g0.xhtml"));
        assert!(!labels.contains_key("OEBPS/text/g9999.xhtml"));
        // Through the public API a 10k-entry nav neither panics nor
        // loses the first labels.
        let mut nav = String::from(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>"#,
        );
        for i in 0..10_000 {
            let href = if i % 2 == 0 {
                "text/c1.xhtml"
            } else {
                "text/c%202.xhtml"
            };
            nav.push_str(&format!("<li><a href=\"{href}\">L{i}</a></li>"));
        }
        nav.push_str("</ol></nav></body></html>");
        let e = toc_book(Some(&nav), None);
        assert_eq!(e.chapter_title(1).as_deref(), Some("L0"));
        assert_eq!(e.chapter_title(0).as_deref(), Some("L1"));
    }

    #[test]
    fn nav_counts_only_inserted_labels_toward_the_cap() {
        let spine: HashSet<&str> = ["OEBPS/text/c1.xhtml", "OEBPS/text/c 2.xhtml"]
            .into_iter()
            .collect();
        // A typed page-list before the toc: its links are not chapters.
        let mut doc = String::from(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="page-list"><ol>"#,
        );
        for i in 0..MAX_TOC_ENTRIES + 100 {
            doc.push_str(&format!(
                "<li><a href=\"text/p{i}.xhtml\">Page {i}</a></li>"
            ));
        }
        doc.push_str(
            r#"</ol></nav><nav epub:type="toc"><ol><li><a href="text/c1.xhtml">First</a></li><li><a href="text/c%202.xhtml">Second</a></li></ol></nav></body></html>"#,
        );
        let mut labels = HashMap::new();
        collect_nav_labels(&doc, "OEBPS", &spine, &mut labels);
        assert_eq!(
            labels.get("OEBPS/text/c1.xhtml").map(String::as_str),
            Some("First")
        );
        assert_eq!(
            labels.get("OEBPS/text/c 2.xhtml").map(String::as_str),
            Some("Second")
        );

        // Non-spine links in an untyped nav are dropped and do not fill the cap.
        let mut doc = String::from("<html><body><nav><ol>");
        for i in 0..MAX_TOC_ENTRIES + 100 {
            doc.push_str(&format!("<li><a href=\"text/n{i}.xhtml\">N{i}</a></li>"));
        }
        doc.push_str("<li><a href=\"text/c1.xhtml\">Plain</a></li></ol></nav></body></html>");
        let mut labels = HashMap::new();
        collect_nav_labels(&doc, "OEBPS", &spine, &mut labels);
        assert_eq!(
            labels.get("OEBPS/text/c1.xhtml").map(String::as_str),
            Some("Plain")
        );
    }

    #[test]
    fn ncx_navpoint_without_a_label_does_not_inherit_the_previous_one() {
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
            <navPoint><navLabel><text>Alpha</text></navLabel><content src="text/c1.xhtml"/></navPoint>
            <navPoint><content src="text/c%202.xhtml"/></navPoint>
        </navMap></ncx>"#;
        let e = toc_book(None, Some(ncx));
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
        assert_eq!(
            e.chapter_title(0),
            None,
            "the unlabeled navPoint does not inherit Alpha"
        );
    }

    #[test]
    fn ncx_with_10000_entries_is_capped() {
        let mut doc = String::from(r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>"#);
        for i in 0..10_000 {
            doc.push_str(&format!(
                "<navPoint><navLabel><text>G{i}</text></navLabel><content src=\"text/g{i}.xhtml\"/></navPoint>"
            ));
        }
        doc.push_str("</navMap></ncx>");
        let paths: Vec<String> = (0..10_000)
            .map(|i| format!("OEBPS/text/g{i}.xhtml"))
            .collect();
        let spine: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let mut labels = HashMap::new();
        collect_ncx_labels(&doc, "OEBPS", &spine, &mut labels);
        assert_eq!(labels.len(), MAX_TOC_ENTRIES);
    }

    #[test]
    fn typed_nav_without_toc_gives_no_titles_and_falls_back_to_ncx() {
        // epub:type is present (page-list only): its links are not
        // chapter titles, so the NCX is used instead.
        let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
            <nav epub:type="page-list"><ol><li><a href="text/c1.xhtml">Page 1</a></li></ol></nav>
        </body></html>"#;
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
            <navPoint><navLabel><text>Alpha</text></navLabel><content src="text/c1.xhtml"/></navPoint>
        </navMap></ncx>"#;
        let e = toc_book(Some(nav), Some(ncx));
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
        // An untyped nav (legacy) still counts.
        let untyped = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><nav><ol>
            <li><a href="text/c1.xhtml">Plain</a></li></ol></nav></body></html>"#;
        let e = toc_book(Some(untyped), None);
        assert_eq!(e.chapter_title(1).as_deref(), Some("Plain"));
    }

    #[test]
    fn toc_labels_are_tidied_and_capped_at_200_chars() {
        assert_eq!(tidy_label("  a \n\t  b   &amp;  c "), "a b & c");
        let long = "\u{e9}".repeat(300); // 2-byte chars: cut on a boundary
        let tidied = tidy_label(&long);
        assert_eq!(tidied.chars().count(), MAX_TOC_LABEL_CHARS);
        assert_eq!(tidied, "\u{e9}".repeat(MAX_TOC_LABEL_CHARS));
        // A 10 KB label in a real nav is stored at most 200 chars.
        let big = "x".repeat(10_000);
        let nav = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="text/c1.xhtml">{big}</a></li></ol></nav></body></html>"#
        );
        let e = toc_book(Some(&nav), None);
        let title = e.chapter_title(1).expect("label stored");
        assert_eq!(title.chars().count(), MAX_TOC_LABEL_CHARS);
        assert_eq!(title, "x".repeat(MAX_TOC_LABEL_CHARS));
    }

    #[test]
    fn empty_or_unreadable_nav_falls_back_to_ncx_and_dotdot_resolves() {
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
            <navPoint><navLabel><text>Alpha</text></navLabel><content src="text/../text/c1.xhtml"/></navPoint>
            <navPoint><navLabel><text>Beta</text></navLabel><content src="./text/c%202.xhtml"/></navPoint>
        </navMap></ncx>"#;
        // Empty nav document.
        let e = toc_book(Some(""), Some(ncx));
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
        assert_eq!(e.chapter_title(0).as_deref(), Some("Beta"));
        // Nav named by the OPF but absent from the zip (unreadable).
        let e = toc_book(None, Some(ncx));
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
        assert_eq!(e.chapter_title(0).as_deref(), Some("Beta"));
    }

    #[test]
    fn no_toc_means_no_titles() {
        let e = book("<p>x</p>", &[]).unwrap();
        assert_eq!(e.chapter_title(0), None);
    }

    #[test]
    fn toc_is_parsed_lazily_on_the_first_title_lookup() {
        let parses = || super::TOC_PARSES.with(|c| c.get());
        let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
            <nav epub:type="toc"><ol>
              <li><a href="text/c1.xhtml">First</a></li>
              <li><a href="text/c%202.xhtml">Second</a></li>
            </ol></nav>
        </body></html>"#;
        let before = parses();
        let e = toc_book(Some(nav), None);
        assert_eq!(parses(), before, "open does not parse the nav");
        assert_eq!(e.chapter_title(1).as_deref(), Some("First"));
        assert_eq!(parses(), before + 1, "the first title lookup parses once");
        assert_eq!(e.chapter_title(0).as_deref(), Some("Second"));
        assert_eq!(parses(), before + 1, "later lookups use the cache");

        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
            <navPoint><navLabel><text>Alpha</text></navLabel><content src="text/c1.xhtml"/></navPoint>
        </navMap></ncx>"#;
        let before = parses();
        let e = toc_book(None, Some(ncx));
        assert_eq!(parses(), before, "open does not parse the NCX");
        assert_eq!(e.chapter_title(1).as_deref(), Some("Alpha"));
        assert_eq!(parses(), before + 1);
    }

    #[test]
    fn resource_cap() {
        let mut e = book("<p>x</p>", &[("OEBPS/images/a.png", "PNGDATA")]).unwrap();
        assert_eq!(e.read_resource("OEBPS/images/a.png").unwrap(), b"PNGDATA");
        assert!(e.read_resource("nope").is_err());
    }
}
