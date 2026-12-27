//! Writes one new PDF from pages of an open one, with drawing on top, and
//! from pages of our own (SPEC, version 6, "Worksheets").
//!
//! The source file is only read. Its pages are copied object by object, so
//! text stays text and pictures keep their bytes; nothing is rasterised.
//! Each source page becomes a form object that is drawn first; what was on
//! top of it (form fields, stamps) is drawn into the page too, so writing
//! is never hidden under a field. Then comes the drawing, as vector paths.
//!
//! The file is written front to back into a temporary file beside its goal
//! and renamed when it is whole. Memory holds the object numbers and one
//! object at a time, never the file.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use folio_layout::OutlineStep;
use folio_parse::pdf::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Rect, Stream,
};
use folio_parse::pdf::hayro_syntax::page::{Page, Rotation};
use folio_parse::pdf::hayro_syntax::xref::XRef;

use crate::{damaged, guard, invalid, Error, Pdf, PAGE_UNITS};

/// Most pages in one export.
pub const MAX_EXPORT_PAGES: usize = 20_000;
/// Longest file name stem, in bytes (ext4 allows 255 with everything).
const MAX_STEM: usize = 150;
/// Object nesting past this is hostile; hayro stops at 64 itself.
const MAX_DEPTH: usize = 70;

/// Something drawn on a page, in page units ([`PAGE_UNITS`] wide, y down).
/// Grays are 0 black to 255 white.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A pen line through `points`, smoothed as on the screen
    /// (see [`smooth_quads`]), with round joints.
    Stroke {
        points: Vec<(f32, f32)>,
        width: f32,
        gray: u8,
        /// Round ends; square-cut ends otherwise.
        round: bool,
        /// Only ever darkens what is under it, as a highlighter does.
        multiply: bool,
    },
    /// Straight lines `[x0, y0, x1, y1]` with cut ends.
    Lines {
        lines: Vec<[f32; 4]>,
        width: f32,
        gray: u8,
    },
    /// A filled outline, such as text.
    Fill { outline: Vec<OutlineStep>, gray: u8 },
}

/// One page of the export.
#[derive(Debug, Clone, PartialEq)]
pub enum Sheet {
    /// Page `page` of the source with `shapes` on it.
    Source { page: usize, shapes: Vec<Shape> },
    /// A white page of its own: size in points, drawing in page units.
    Blank {
        width: f32,
        height: f32,
        shapes: Vec<Shape>,
    },
}

/// Where the export goes and how it looks.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Print of the source at half strength, so the writing stands out.
    pub gray_print: bool,
    /// The PDF's title.
    pub title: String,
}

/// What [`Pdf::export`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub path: PathBuf,
    pub pages: usize,
    pub bytes: u64,
}

/// The curve through a pen line: straight to the first middle, then from
/// middle to middle with the points as controls, then straight to the end.
/// Returns `(control, end)` pairs from `points[0]`; a straight piece has its
/// control on its end. The screen and the export share this.
pub fn smooth_quads(points: &[(f32, f32)]) -> Vec<((f32, f32), (f32, f32))> {
    let n = points.len();
    if n < 3 {
        return points.iter().skip(1).map(|&p| (p, p)).collect();
    }
    let mut out = Vec::with_capacity(n);
    for w in points[1..].windows(2) {
        out.push((w[0], ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0)));
    }
    out.push((points[n - 1], points[n - 1]));
    out
}

/// A name that is safe on every file system: no separators or control
/// characters, no leading dot, cut between letters when long.
pub fn safe_stem(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        let c = if c.is_control() || "/\\:*?\"<>|\u{202a}\u{202b}\u{202d}\u{202e}".contains(c) {
            ' '
        } else {
            c
        };
        if c == ' ' && (s.is_empty() || s.ends_with(' ')) {
            continue;
        }
        if s.is_empty() && c == '.' {
            continue;
        }
        if s.len() + c.len_utf8() > MAX_STEM {
            break;
        }
        s.push(c);
    }
    let s = s.trim_end_matches([' ', '.']);
    if s.is_empty() {
        "Worksheet".to_string()
    } else {
        s.to_string()
    }
}

impl Pdf {
    /// Whether the file is encrypted. Such a file may open (it needs no
    /// password to read) but its pages are not copied out.
    pub fn is_protected(&self) -> bool {
        let data = self.doc.syntax().data();
        let data: &[u8] = data.as_ref();
        const KEY: &[u8] = b"/Encrypt";
        let mut at = 0;
        while let Some(i) = data[at..].iter().position(|&b| b == b'/') {
            at += i;
            if data[at..].starts_with(KEY) {
                let rest = &data[at + KEY.len()..];
                let skip = rest.iter().take_while(|b| b.is_ascii_whitespace()).count();
                let rest = &rest[skip..];
                if rest.starts_with(b"<<") {
                    return true;
                }
                // `12 0 R`
                let mut parts = rest[..rest.len().min(40)]
                    .split(|b| b.is_ascii_whitespace())
                    .filter(|p| !p.is_empty());
                let digits = |p: Option<&[u8]>| p.is_some_and(|p| p.iter().all(u8::is_ascii_digit));
                if digits(parts.next())
                    && digits(parts.next())
                    && parts.next().is_some_and(|p| p.starts_with(b"R"))
                {
                    return true;
                }
            }
            at += 1;
        }
        false
    }

    /// Writes `count` pages into a new PDF in `dir`, named after `name`
    /// (made safe, and numbered when that name is taken). `sheet(i)` gives
    /// page `i` when it is needed. `progress(done, count)` is called before
    /// each page and stops the export by returning `false`
    /// ([`Error::Cancelled`]). `replace` is an export this one takes the
    /// place of; it goes only once the new one is whole.
    ///
    /// On any error nothing is left in `dir` and older files are untouched.
    #[allow(clippy::too_many_arguments)]
    pub fn export(
        &self,
        dir: &Path,
        name: &str,
        replace: Option<&Path>,
        options: &Options,
        count: usize,
        sheet: &mut dyn FnMut(usize) -> Sheet,
        progress: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Result<Exported, Error> {
        if count == 0 {
            return Err(invalid("no pages to export"));
        }
        if count > MAX_EXPORT_PAGES {
            return Err(Error::TooLarge(format!("{count} pages")));
        }
        fs::create_dir_all(dir)?;
        let part = Part::new(dir)?;
        let file = part.create()?;
        let mut w = Writer::new(BufWriter::with_capacity(256 * 1024, file));
        guard(|| self.write_pages(&mut w, options, count, sheet, progress))?;
        let bytes = w.at;
        let file = w.out.into_inner().map_err(|e| Error::Io(e.into_error()))?;
        file.sync_all()?;
        drop(file);
        let path = part.finish(dir, &safe_stem(name), replace)?;
        Ok(Exported {
            path,
            pages: count,
            bytes,
        })
    }

    fn write_pages(
        &self,
        w: &mut Writer,
        options: &Options,
        count: usize,
        sheet: &mut dyn FnMut(usize) -> Sheet,
        progress: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Result<(), Error> {
        let pdf = self.doc.syntax();
        let mut copy = Copier {
            xref: pdf.xref(),
            map: HashMap::new(),
            queue: Vec::new(),
        };
        w.out.write_all(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n")?;
        w.at = 15;
        let (catalog, tree, info) = (w.number(), w.number(), w.number());
        // Shared drawing states: highlighter, and white at half strength.
        let (multiply, half) = (w.number(), w.number());
        w.object(multiply, b"<</Type/ExtGState/BM/Multiply/ca 1/CA 1>>")?;
        w.object(half, b"<</Type/ExtGState/BM/Normal/ca .5/CA .5>>")?;
        let mut kids = Vec::with_capacity(count);
        let mut from_source = false;
        let mut protected = None;
        for i in 0..count {
            if !progress(i, count) {
                return Err(Error::Cancelled);
            }
            let number = w.number();
            kids.push(number);
            match sheet(i) {
                Sheet::Source { page, shapes } => {
                    if *protected.get_or_insert_with(|| self.is_protected()) {
                        return Err(Error::Password);
                    }
                    let pages = pdf.pages();
                    let p = pages.get(page).ok_or_else(|| invalid("no such page"))?;
                    let size = self.doc_page_size(page)?;
                    from_source = true;
                    source_page(
                        w,
                        &mut copy,
                        p,
                        page,
                        size,
                        &shapes,
                        options.gray_print,
                        (number, tree, multiply, half),
                    )?;
                    copy.drain(w)?;
                }
                Sheet::Blank {
                    width,
                    height,
                    shapes,
                } => {
                    let ok = |v: f32| v.is_finite() && (3.0..=14_400.0).contains(&v);
                    if !ok(width) || !ok(height) {
                        return Err(invalid("bad page size"));
                    }
                    let k = f64::from(width) / f64::from(PAGE_UNITS);
                    let m = [k, 0.0, 0.0, -k, 0.0, f64::from(height)];
                    let grouped = has_multiply(&shapes);
                    let mut c = Vec::new();
                    let mut form = None;
                    if grouped {
                        let (entries, bytes) = highlights_form(
                            m,
                            [0.0, 0.0, f64::from(width), f64::from(height)],
                            &shapes,
                        );
                        let n = w.number();
                        w.stream(n, &entries, &bytes)?;
                        form = Some(n);
                        c.extend(b"q/FoM gs/FoHi Do Q\n");
                    }
                    draw(&mut c, m, &shapes, grouped);
                    let content = w.number();
                    w.stream(content, b"", &c)?;
                    let mut o =
                        format!("<</Type/Page/Parent {tree} 0 R/MediaBox[0 0 ").into_bytes();
                    real(&mut o, f64::from(width));
                    real(&mut o, f64::from(height));
                    o.extend(format!("]/Resources<</ExtGState<</FoM {multiply} 0 R>>").bytes());
                    if let Some(n) = form {
                        o.extend(format!("/XObject<</FoHi {n} 0 R>>").bytes());
                    }
                    o.extend(format!(">>/Contents {content} 0 R>>").bytes());
                    w.object(number, &o)?;
                }
            }
        }
        // Layers that are switched off in the source stay off.
        let mut o = format!("<</Type/Catalog/Pages {tree} 0 R").into_bytes();
        if from_source && copy.xref.has_optional_content_groups() {
            let root = copy.xref.get::<Dict>(copy.xref.root_id());
            if let Some(v) = root.and_then(|r| r.get_raw::<Object>("OCProperties")) {
                o.extend(b"/OCProperties ");
                copy.value(w, &mut o, &v, 0)?;
            }
        }
        o.extend(b">>");
        w.object(catalog, &o)?;
        copy.drain(w)?;

        let mut o = b"<</Type/Pages/Kids[".to_vec();
        for k in &kids {
            o.extend(format!("{k} 0 R ").bytes());
        }
        o.extend(format!("]/Count {}>>", kids.len()).bytes());
        w.object(tree, &o)?;
        let mut o = b"<</Producer(Folio)/Title".to_vec();
        text_string(&mut o, &options.title);
        o.extend(b">>");
        w.object(info, &o)?;
        w.finish(catalog, info)
    }
}

/// The temporary file; removed again unless the export finishes.
struct Part(PathBuf);

impl Part {
    fn new(dir: &Path) -> io::Result<Part> {
        // Left over from a run that lost power: they are ours, and dead.
        for e in fs::read_dir(dir)?.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d.as_secs() > 3600);
            if name.starts_with(".folio-export-") && name.ends_with(".part") && old {
                let _ = fs::remove_file(e.path());
            }
        }
        for n in 0..1000 {
            let p = dir.join(format!(".folio-export-{}-{n}.part", std::process::id()));
            if !p.exists() {
                return Ok(Part(p));
            }
        }
        Err(io::Error::other("no free temporary name"))
    }

    fn create(&self) -> io::Result<File> {
        File::options().write(true).create_new(true).open(&self.0)
    }

    /// Gives the file its name, never writing over another file.
    fn finish(self, dir: &Path, stem: &str, replace: Option<&Path>) -> Result<PathBuf, Error> {
        let mut goal = None;
        for n in 1..10_000 {
            let name = if n == 1 {
                format!("{stem}.pdf")
            } else {
                format!("{stem} {n}.pdf")
            };
            let p = dir.join(name);
            if replace == Some(p.as_path()) {
                fs::rename(&self.0, &p)?;
                goal = Some(p);
                break;
            }
            match fs::hard_link(&self.0, &p) {
                Ok(()) => {
                    goal = Some(p);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                // A file system without hard links.
                Err(_) if !p.exists() => {
                    fs::rename(&self.0, &p)?;
                    goal = Some(p);
                    break;
                }
                Err(_) => continue,
            }
        }
        let goal = goal.ok_or_else(|| io::Error::other("no free name for the export"))?;
        if let Some(old) = replace.filter(|o| *o != goal && o.parent() == Some(dir)) {
            let _ = fs::remove_file(old);
        }
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(goal)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Numbers objects and remembers where they start.
struct Writer {
    out: BufWriter<File>,
    at: u64,
    /// Offset of object `i + 1`; 0 until it is written.
    offsets: Vec<u64>,
}

impl Writer {
    fn new(out: BufWriter<File>) -> Writer {
        Writer {
            out,
            at: 0,
            offsets: Vec::new(),
        }
    }

    fn number(&mut self) -> u32 {
        self.offsets.push(0);
        self.offsets.len() as u32
    }

    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.at += b.len() as u64;
        self.out.write_all(b)
    }

    fn begin(&mut self, number: u32) -> io::Result<()> {
        self.offsets[number as usize - 1] = self.at;
        self.put(format!("{number} 0 obj\n").as_bytes())
    }

    fn object(&mut self, number: u32, body: &[u8]) -> io::Result<()> {
        self.begin(number)?;
        self.put(body)?;
        self.put(b"\nendobj\n")
    }

    /// A stream whose dictionary entries (without `<<`, `>>` and `Length`)
    /// are `entries`, with its bytes as they are.
    fn raw_stream(&mut self, number: u32, entries: &[u8], data: &[u8]) -> io::Result<()> {
        self.begin(number)?;
        self.put(b"<<")?;
        self.put(entries)?;
        self.put(format!("/Length {}>>stream\n", data.len()).as_bytes())?;
        self.put(data)?;
        self.put(b"\nendstream\nendobj\n")
    }

    /// As [`Writer::raw_stream`], compressed when that helps.
    fn stream(&mut self, number: u32, entries: &[u8], data: &[u8]) -> io::Result<()> {
        let z = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
        if z.len() + 20 >= data.len() {
            return self.raw_stream(number, entries, data);
        }
        let mut e = entries.to_vec();
        e.extend(b"/Filter/FlateDecode");
        self.raw_stream(number, &e, &z)
    }

    fn finish(&mut self, catalog: u32, info: u32) -> Result<(), Error> {
        let start = self.at;
        let size = self.offsets.len() + 1;
        self.put(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes())?;
        for i in 0..self.offsets.len() {
            let at = self.offsets[i];
            if at == 0 {
                return Err(damaged("an object was never written"));
            }
            if at > 9_999_999_999 {
                return Err(Error::TooLarge("export over 10 GB".into()));
            }
            self.put(format!("{at:010} 00000 n \n").as_bytes())?;
        }
        self.put(
            format!(
                "trailer\n<</Size {size}/Root {catalog} 0 R/Info {info} 0 R>>\nstartxref\n{start}\n%%EOF\n"
            )
            .as_bytes(),
        )?;
        Ok(())
    }
}

/// Copies objects of the source, each once, under new numbers.
struct Copier<'a> {
    xref: &'a XRef,
    map: HashMap<ObjectIdentifier, u32>,
    queue: Vec<ObjectIdentifier>,
}

impl<'a> Copier<'a> {
    /// The new number of a source object; it is written by the next `drain`.
    fn reference(&mut self, w: &mut Writer, id: ObjectIdentifier) -> u32 {
        *self.map.entry(id).or_insert_with(|| {
            self.queue.push(id);
            w.number()
        })
    }

    fn drain(&mut self, w: &mut Writer) -> Result<(), Error> {
        let mut o = Vec::new();
        while let Some(id) = self.queue.pop() {
            let number = self.map[&id];
            o.clear();
            match self.xref.get::<Object>(id) {
                Some(Object::Stream(s)) => {
                    self.entries(w, &mut o, s.dict(), STREAM_SKIP, 0)?;
                    w.raw_stream(number, &o, &s.raw_data())?;
                }
                // Pages and what hangs off them come in only through
                // `source_page`; a link to one would drag in the whole file.
                Some(Object::Dict(d)) if !page_like(&d) => {
                    self.dict(w, &mut o, &d, &[], 0)?;
                    w.object(number, &o)?;
                }
                Some(Object::Dict(_)) | None => w.object(number, b"null")?,
                Some(other) => {
                    self.object(w, &mut o, &other, 0)?;
                    w.object(number, &o)?;
                }
            }
        }
        Ok(())
    }

    fn value(
        &mut self,
        w: &mut Writer,
        o: &mut Vec<u8>,
        v: &MaybeRef<Object<'a>>,
        depth: usize,
    ) -> Result<(), Error> {
        match v {
            MaybeRef::Ref(r) => {
                let n = self.reference(w, (*r).into());
                o.extend(format!("{n} 0 R").bytes());
                Ok(())
            }
            MaybeRef::NotRef(v) => self.object(w, o, v, depth),
        }
    }

    fn object(
        &mut self,
        w: &mut Writer,
        o: &mut Vec<u8>,
        v: &Object<'a>,
        depth: usize,
    ) -> Result<(), Error> {
        if depth > MAX_DEPTH {
            return Err(damaged("objects nested too deep"));
        }
        match v {
            Object::Null(_) => o.extend(b"null"),
            Object::Boolean(b) => o.extend(if *b { &b"true"[..] } else { b"false" }),
            Object::Number(n) => {
                real(o, n.as_f64());
                o.pop();
            }
            Object::String(s) => string(o, s.as_bytes()),
            Object::Name(n) => name(o, n.as_ref()),
            Object::Array(a) => {
                o.push(b'[');
                for v in a.raw_iter() {
                    self.value(w, o, &v, depth + 1)?;
                    o.push(b' ');
                }
                o.push(b']');
            }
            Object::Dict(d) => self.dict(w, o, d, &[], depth)?,
            // A stream is always an object of its own.
            Object::Stream(_) => o.extend(b"null"),
        }
        Ok(())
    }

    fn dict(
        &mut self,
        w: &mut Writer,
        o: &mut Vec<u8>,
        d: &Dict<'a>,
        skip: &[&[u8]],
        depth: usize,
    ) -> Result<(), Error> {
        o.extend(b"<<");
        self.entries(w, o, d, skip, depth)?;
        o.extend(b">>");
        Ok(())
    }

    fn entries(
        &mut self,
        w: &mut Writer,
        o: &mut Vec<u8>,
        d: &Dict<'a>,
        skip: &[&[u8]],
        depth: usize,
    ) -> Result<(), Error> {
        for (k, v) in d.entries() {
            if skip.contains(&k.as_ref()) {
                continue;
            }
            name(o, k.as_ref());
            o.push(b' ');
            self.value(w, o, &v, depth + 1)?;
        }
        Ok(())
    }
}

/// Left out of copied streams: the length is written anew, and the rest
/// points outside the page (structure tree, editor data, other files).
const STREAM_SKIP: &[&[u8]] = &[
    b"Length",
    b"F",
    b"FFilter",
    b"FDecodeParms",
    b"DL",
    b"StructParent",
    b"StructParents",
    b"PieceInfo",
];

fn page_like(d: &Dict) -> bool {
    d.get::<Name>("Type").is_some_and(|t| {
        matches!(
            t.as_ref(),
            b"Page" | b"Pages" | b"Catalog" | b"StructTreeRoot" | b"StructElem"
        )
    })
}

/// An entry a page may take from its parents.
fn inherited<'a>(page: &Dict<'a>, key: &str) -> Option<MaybeRef<Object<'a>>> {
    let mut d = page.clone();
    for _ in 0..64 {
        if d.contains_key(key) {
            return d.get_raw::<Object>(key);
        }
        d = d.get::<Dict>("Parent")?;
    }
    None
}

/// From the page as shown (points, y down, turned) to the page's own space.
fn page_matrix(p: &Page, k: f64) -> [f64; 6] {
    let b = shown_box(p);
    match p.rotation() {
        Rotation::None => [k, 0.0, 0.0, -k, b.x0, b.y1],
        Rotation::Horizontal => [0.0, k, k, 0.0, b.x0, b.y0],
        Rotation::Flipped => [-k, 0.0, 0.0, k, b.x1, b.y0],
        Rotation::FlippedHorizontal => [0.0, -k, -k, 0.0, b.x1, b.y1],
    }
}

/// The part of the page that is shown, in the page's own space.
pub(crate) fn shown_box(p: &Page) -> Rect {
    let b = p.intersected_crop_box();
    let (w, h) = p.base_dimensions();
    Rect::new(b.x0, b.y0, b.x0 + f64::from(w), b.y0 + f64::from(h))
}

#[allow(clippy::too_many_arguments)]
fn source_page<'a>(
    w: &mut Writer,
    copy: &mut Copier<'a>,
    p: &Page<'a>,
    index: usize,
    size: (f32, f32),
    shapes: &[Shape],
    gray_print: bool,
    (number, tree, multiply, half): (u32, u32, u32, u32),
) -> Result<(), Error> {
    let raw = p.raw();
    let crop = shown_box(p);
    let mut objects = Vec::new();
    let mut content = Vec::new();

    // The page itself, as a form: whatever state its content leaves behind
    // ends with it.
    if let Some(form) = page_form(w, copy, p, index)? {
        objects.push((b"FoP".to_vec(), form));
        content.extend(b"/FoP Do\n");
    }
    // Then what lies on top of it.
    let mut links = Vec::new();
    if let Some(notes) = raw.get::<Array>("Annots") {
        for a in notes.iter::<Dict>().take(5000) {
            if a.get::<u32>("F").unwrap_or(0) & 2 != 0 {
                continue;
            }
            if let Some((matrix, form)) = appearance(&a) {
                let n = copy.reference(w, form);
                let id = format!("FoA{}", objects.len()).into_bytes();
                content.extend(b"q ");
                matrix.iter().for_each(|v| real(&mut content, *v));
                content.extend(b"cm/");
                content.extend(&id);
                content.extend(b" Do Q\n");
                objects.push((id, n));
            }
            if let Some(link) = web_link(&a) {
                links.push(link);
            }
        }
    }
    if gray_print {
        content.extend(b"q/FoH gs 1 g ");
        for v in [crop.x0, crop.y0, crop.width(), crop.height()] {
            real(&mut content, v);
        }
        content.extend(b"re f Q\n");
    }
    let k = f64::from(size.0) / f64::from(PAGE_UNITS);
    let m = page_matrix(p, k);
    let grouped = has_multiply(shapes);
    if grouped {
        let bbox = [crop.x0, crop.y0, crop.x1, crop.y1];
        let (entries, bytes) = highlights_form(m, bbox, shapes);
        let n = w.number();
        w.stream(n, &entries, &bytes)?;
        objects.push((b"FoHi".to_vec(), n));
        content.extend(b"q/FoM gs/FoHi Do Q\n");
    }
    draw(&mut content, m, shapes, grouped);
    let at = w.number();
    w.stream(at, b"", &content)?;

    let mut o = format!("<</Type/Page/Parent {tree} 0 R").into_bytes();
    for (key, b) in [("/MediaBox[", p.media_box()), ("/CropBox[", crop)] {
        o.extend(key.bytes());
        // A page without a usable box is shown as A4; say so.
        let b = if key == "/MediaBox[" && (b.width() < 1.0 || b.height() < 1.0) {
            crop
        } else {
            b
        };
        [b.x0, b.y0, b.x1, b.y1]
            .iter()
            .for_each(|v| real(&mut o, *v));
        o.push(b']');
    }
    let turn = match p.rotation() {
        Rotation::None => 0,
        Rotation::Horizontal => 90,
        Rotation::Flipped => 180,
        Rotation::FlippedHorizontal => 270,
    };
    if turn != 0 {
        o.extend(format!("/Rotate {turn}").bytes());
    }
    if let Some(v) = raw.get::<f32>("UserUnit").filter(|v| *v > 0.0) {
        o.extend(b"/UserUnit ");
        real(&mut o, f64::from(v));
    }
    if let Some(g) = raw.get_raw::<Object>("Group") {
        o.extend(b"/Group ");
        copy.value(w, &mut o, &g, 0)?;
    }
    o.extend(format!("/Resources<</ExtGState<</FoM {multiply} 0 R/FoH {half} 0 R>>").bytes());
    if !objects.is_empty() {
        o.extend(b"/XObject<<");
        for (id, n) in &objects {
            name(&mut o, id);
            o.extend(format!(" {n} 0 R").bytes());
        }
        o.extend(b">>");
    }
    o.extend(format!(">>/Contents {at} 0 R").bytes());
    if !links.is_empty() {
        o.extend(b"/Annots[");
        links.iter().for_each(|l| o.extend(l));
        o.push(b']');
    }
    o.extend(b">>");
    w.object(number, &o)?;
    Ok(())
}

/// Writes the page's content as a form object. `None`: the page is empty.
fn page_form<'a>(
    w: &mut Writer,
    copy: &mut Copier<'a>,
    p: &Page<'a>,
    index: usize,
) -> Result<Option<u32>, Error> {
    let raw = p.raw();
    if !raw.contains_key("Contents") {
        return Ok(None);
    }
    let bad = || Error::Damaged(format!("page {} has no readable content", index + 1));
    let parts: Vec<Stream> = match raw.get::<Object>("Contents") {
        Some(Object::Stream(s)) => vec![s],
        Some(Object::Array(a)) => a.iter::<Stream>().collect(),
        Some(Object::Null(_)) => return Ok(None),
        _ => return Err(bad()),
    };
    if parts.is_empty() {
        return match raw.get::<Array>("Contents") {
            Some(a) if a.raw_iter().next().is_some() => Err(bad()),
            _ => Ok(None),
        };
    }
    let mut o = b"/Type/XObject/Subtype/Form/BBox[".to_vec();
    let b = shown_box(p);
    [b.x0, b.y0, b.x1, b.y1]
        .iter()
        .for_each(|v| real(&mut o, *v));
    o.extend(b"]/Resources ");
    match inherited(raw, "Resources") {
        Some(v @ MaybeRef::Ref(_)) => copy.value(w, &mut o, &v, 0)?,
        Some(MaybeRef::NotRef(Object::Dict(d))) => copy.dict(w, &mut o, &d, &[], 0)?,
        _ => o.extend(b"<<>>"),
    }
    let number = w.number();
    if let [one] = &parts[..] {
        // One stream: its bytes as they are.
        for key in ["Filter", "DecodeParms"] {
            if let Some(v) = one.dict().get_raw::<Object>(key) {
                name(&mut o, key.as_bytes());
                o.push(b' ');
                copy.value(w, &mut o, &v, 0)?;
            }
        }
        w.raw_stream(number, &o, &one.raw_data())?;
    } else {
        let mut all = Vec::new();
        let mut read = 0;
        for s in &parts {
            if let Ok(d) = s.decoded() {
                all.extend_from_slice(&d);
                all.push(b'\n');
                read += 1;
            }
        }
        if read == 0 {
            return Err(bad());
        }
        w.stream(number, &o, &all)?;
    }
    Ok(Some(number))
}

/// The look of an annotation and the matrix that puts it in its place
/// (PDF 32000-1, 12.5.5), as the renderer does it.
fn appearance(a: &Dict) -> Option<([f64; 6], ObjectIdentifier)> {
    let ap = a.get::<Dict>("AP")?;
    let s = match ap.get::<Object>("N")? {
        Object::Stream(s) => s,
        Object::Dict(states) => a
            .get::<Name>("AS")
            .and_then(|n| states.get::<Stream>(n))
            .or_else(|| states.get::<Stream>("Off"))?,
        _ => return None,
    };
    let rect = a.get::<Rect>("Rect")?;
    let bbox = s.dict().get::<Rect>("BBox")?;
    let m: Vec<f64> = s
        .dict()
        .get::<Array>("Matrix")
        .map(|m| {
            m.iter::<Object>()
                .filter_map(|v| v.into_number())
                .map(|n| n.as_f64())
                .collect()
        })
        .filter(|m: &Vec<f64>| m.len() == 6)
        .unwrap_or_else(|| vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in [
        (bbox.x0, bbox.y0),
        (bbox.x1, bbox.y0),
        (bbox.x0, bbox.y1),
        (bbox.x1, bbox.y1),
    ] {
        let (u, v) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        x0 = x0.min(u);
        y0 = y0.min(v);
        x1 = x1.max(u);
        y1 = y1.max(v);
    }
    let (sx, sy) = (rect.width() / (x1 - x0), rect.height() / (y1 - y0));
    let out = [sx, 0.0, 0.0, sy, rect.x0 - x0 * sx, rect.y0 - y0 * sy];
    out.iter()
        .all(|v| v.is_finite() && v.abs() < 1.0e9)
        .then(|| (out, s.obj_id()))
}

/// A link to the web is kept; links inside the file lead to pages that may
/// not be here any more.
fn web_link(a: &Dict) -> Option<Vec<u8>> {
    if a.get::<Name>("Subtype")?.as_ref() != b"Link" {
        return None;
    }
    let go = a.get::<Dict>("A")?;
    if go.get::<Name>("S")?.as_ref() != b"URI" {
        return None;
    }
    let Some(Object::String(uri)) = go.get::<Object>("URI") else {
        return None;
    };
    let r = a.get::<Rect>("Rect")?;
    let mut o = b"<</Type/Annot/Subtype/Link/Border[0 0 0]/Rect[".to_vec();
    [r.x0, r.y0, r.x1, r.y1]
        .iter()
        .for_each(|v| real(&mut o, *v));
    o.extend(b"]/A<</S/URI/URI ");
    string(&mut o, uri.as_bytes());
    o.extend(b">>>>");
    Some(o)
}

/// Whether any shape multiplies (a highlight): those go into one
/// transparency group per page (see `highlights_form`), never stroke by
/// stroke, so overlaps multiply the paper once.
fn has_multiply(shapes: &[Shape]) -> bool {
    shapes
        .iter()
        .any(|s| matches!(s, Shape::Stroke { multiply: true, .. }))
}

/// The highlights of a page as one form object: the strokes drawn
/// normally (opaque gray on transparent) into its isolated group, the
/// form painted over the page under the shared Multiply state
/// (`q/FoM gs ... Do Q`), so the group is blended once. Inside the group the
/// strokes paint the same gray over each other, so the union multiplies
/// the paper exactly once however often the pen went over it. `m` turns
/// page units into the form's space, which is the page's own; the form
/// is invoked with an identity matrix over a box of `bbox`. Returns the
/// stream dictionary entries (without `<<`/`>>`) and the stream bytes.
fn highlights_form(m: [f64; 6], bbox: [f64; 4], shapes: &[Shape]) -> (Vec<u8>, Vec<u8>) {
    let mut o = Vec::new();
    o.extend(b"q ");
    m.iter().for_each(|v| real(&mut o, *v));
    o.extend(b"cm 1 j\n");
    for s in shapes {
        if let Shape::Stroke {
            points,
            width,
            gray,
            round,
            multiply: true,
        } = s
        {
            emit_stroke(&mut o, points, *width, *gray, *round, false);
        }
    }
    o.extend(b"Q\n");
    let mut entries = b"/Type/XObject/Subtype/Form/BBox[".to_vec();
    bbox.iter().for_each(|v| real(&mut entries, *v));
    entries.extend(b"]/Matrix[1 0 0 1 0 0]/Resources<<>>/Group<</Type/Group/S/Transparency/I true/CS/DeviceGray>>");
    (entries, o)
}

/// One pen/highlighter stroke path, with round or cut ends. `gs` puts
/// the shared Multiply state around it (per-stroke highlights only;
/// the group form draws without).
fn emit_stroke(
    o: &mut Vec<u8>,
    points: &[(f32, f32)],
    width: f32,
    gray: u8,
    round: bool,
    gs: bool,
) {
    if points.is_empty() || !points.iter().all(|p| ok(p.0) && ok(p.1)) || !ok(width) {
        return;
    }
    o.extend(if gs { &b"q/FoM gs "[..] } else { b"" });
    level(o, gray);
    o.extend(b"G ");
    short(o, width);
    o.extend(if round { &b"w 1 J "[..] } else { b"w 0 J " });
    let mut at = points[0];
    pair(o, at);
    o.extend(b"m ");
    if points.len() == 1 {
        pair(o, at);
        o.extend(b"l ");
    }
    for (c, e) in smooth_quads(points) {
        if c == e {
            pair(o, e);
            o.extend(b"l ");
        } else {
            quad(o, at, c, e);
        }
        at = e;
    }
    o.extend(if gs { &b"S Q\n"[..] } else { b"S\n" });
}

/// The drawing, in page units turned into page space by `m`. Multiply
/// strokes are skipped when `grouped` (they are in the page's highlight
/// form instead; see `highlights_form`).
fn draw(o: &mut Vec<u8>, m: [f64; 6], shapes: &[Shape], grouped: bool) {
    if shapes.is_empty() {
        return;
    }
    o.extend(b"q ");
    // More digits than elsewhere: this one is multiplied by up to 1754.
    m.iter().for_each(|v| real(o, *v));
    o.extend(b"cm 1 j\n");
    for s in shapes {
        match s {
            Shape::Stroke {
                points,
                width,
                gray,
                round,
                multiply,
            } => {
                if *multiply && grouped {
                    continue;
                }
                emit_stroke(o, points, *width, *gray, *round, *multiply);
            }
            Shape::Lines { lines, width, gray } => {
                if !ok(*width) {
                    continue;
                }
                level(o, *gray);
                o.extend(b"G ");
                short(o, *width);
                o.extend(b"w 0 J ");
                for l in lines.iter().filter(|l| l.iter().all(|v| ok(*v))) {
                    pair(o, (l[0], l[1]));
                    o.extend(b"m ");
                    pair(o, (l[2], l[3]));
                    o.extend(b"l ");
                }
                o.extend(b"S\n");
            }
            Shape::Fill { outline, gray } => {
                level(o, *gray);
                o.extend(b"g ");
                let mut at = (0.0, 0.0);
                let mut any = false;
                for s in outline {
                    match *s {
                        OutlineStep::Move(x, y) if ok(x) && ok(y) => {
                            at = (x, y);
                            any = true;
                            pair(o, at);
                            o.extend(b"m ");
                        }
                        OutlineStep::Line(x, y) if any && ok(x) && ok(y) => {
                            at = (x, y);
                            pair(o, at);
                            o.extend(b"l ");
                        }
                        OutlineStep::Quad(q) if any && q.iter().all(|v| ok(*v)) => {
                            quad(o, at, (q[0], q[1]), (q[2], q[3]));
                            at = (q[2], q[3]);
                        }
                        OutlineStep::Cubic(c) if any && c.iter().all(|v| ok(*v)) => {
                            pair(o, (c[0], c[1]));
                            pair(o, (c[2], c[3]));
                            pair(o, (c[4], c[5]));
                            o.extend(b"c ");
                            at = (c[4], c[5]);
                        }
                        OutlineStep::Close if any => o.extend(b"h "),
                        _ => {}
                    }
                }
                o.extend(if any { &b"f\n"[..] } else { b"\n" });
            }
        }
    }
    o.extend(b"Q\n");
}

fn ok(v: f32) -> bool {
    v.is_finite() && v.abs() < 1.0e6
}

/// PDF has only cubic curves.
fn quad(o: &mut Vec<u8>, a: (f32, f32), c: (f32, f32), e: (f32, f32)) {
    let to = |p: (f32, f32)| (p.0 + (c.0 - p.0) * 2.0 / 3.0, p.1 + (c.1 - p.1) * 2.0 / 3.0);
    pair(o, to(a));
    pair(o, to(e));
    pair(o, e);
    o.extend(b"c ");
}

fn pair(o: &mut Vec<u8>, p: (f32, f32)) {
    short(o, p.0);
    short(o, p.1);
}

/// A number to 1/100 unit and a space.
fn short(o: &mut Vec<u8>, v: f32) {
    let v = (f64::from(v) * 100.0).round() / 100.0;
    real(o, v);
}

fn level(o: &mut Vec<u8>, gray: u8) {
    real(o, (f64::from(gray) / 255.0 * 1000.0).round() / 1000.0);
}

/// A number, never with an exponent, and a space.
fn real(o: &mut Vec<u8>, v: f64) {
    let v = if v.is_finite() { v } else { 0.0 };
    if v == v.trunc() && v.abs() < 1.0e15 {
        o.extend(format!("{} ", v as i64).bytes());
    } else {
        let s = format!("{v:.8}");
        o.extend(s.trim_end_matches('0').trim_end_matches('.').bytes());
        o.push(b' ');
    }
}

fn name(o: &mut Vec<u8>, n: &[u8]) {
    o.push(b'/');
    for &b in n {
        if b.is_ascii_graphic() && !b"#()<>[]{}/%".contains(&b) {
            o.push(b);
        } else {
            o.extend(format!("#{b:02X}").bytes());
        }
    }
}

fn string(o: &mut Vec<u8>, s: &[u8]) {
    if s.iter().all(|b| (32..127).contains(b)) {
        o.push(b'(');
        for &b in s {
            if b"()\\".contains(&b) {
                o.push(b'\\');
            }
            o.push(b);
        }
        o.push(b')');
    } else {
        o.push(b'<');
        s.iter().for_each(|b| o.extend(format!("{b:02X}").bytes()));
        o.push(b'>');
    }
}

/// A PDF text string: as it is when ASCII, UTF-16 otherwise (Hindi titles).
fn text_string(o: &mut Vec<u8>, s: &str) {
    if s.is_ascii() {
        return string(o, s.as_bytes());
    }
    let mut b = vec![0xFE, 0xFF];
    s.encode_utf16().for_each(|u| b.extend(u.to_be_bytes()));
    string(o, &b);
}
