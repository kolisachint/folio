//! Integration tests over the real files: the Kindle fixtures in
//! `crates/folio-app/tests/fixtures` and PDFs generated here.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use folio_layout::GrayImage;
use folio_pdf::{Error, Frame, Margins, Pdf, Placement, PAGE_UNITS, SCREEN_H, SCREEN_W};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../folio-app/tests/fixtures")
        .join(name)
}

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn temp_pdf(bytes: &[u8]) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("folio-pdf-test-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("doc.pdf");
    fs::write(&path, bytes).unwrap();
    path
}

fn pdf_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

/// One page of generated PDF: MediaBox size and text lines (each line
/// drawn 36 pt below the previous, from the top).
struct GenPage {
    w: f32,
    h: f32,
    lines: Vec<String>,
}

fn gen_page(w: f32, h: f32, lines: &[&str]) -> GenPage {
    GenPage {
        w,
        h,
        lines: lines.iter().map(|s| s.to_string()).collect(),
    }
}

/// Minimal valid PDF with computed xref offsets, shaped like the
/// builder in folio-parse's tests. `Some(meta)` adds an Info dict.
fn generated(pages: &[GenPage], meta: Option<(&str, &str)>) -> Vec<u8> {
    // Objects: 1 catalog, 2 pages, 3 info (or a null), then per page
    // (page, contents), then one shared font.
    let font_obj = 4 + pages.len() * 2;
    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 4 + i * 2))
        .collect();
    objs.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids, pages.len()).into_bytes());
    objs.push(match meta {
        Some((title, author)) => format!(
            "<< /Title ({}) /Author ({}) >>",
            pdf_escape(title),
            pdf_escape(author)
        )
        .into_bytes(),
        None => b"null".to_vec(),
    });
    for (i, page) in pages.iter().enumerate() {
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] \
                 /Resources << /Font << /F1 {} 0 R >> >> /Contents {} 0 R >>",
                page.w as i32,
                page.h as i32,
                font_obj,
                5 + i * 2
            )
            .into_bytes(),
        );
        let mut stream = String::new();
        for (n, line) in page.lines.iter().enumerate() {
            let y = page.h - 72.0 - n as f32 * 36.0;
            stream.push_str(&format!(
                "BT /F1 24 Tf 72 {y} Td ({}) Tj ET\n",
                pdf_escape(line)
            ));
        }
        objs.push(
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                stream.len(),
                stream
            )
            .into_bytes(),
        );
    }
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    let info_ref = if meta.is_some() { " /Info 3 0 R" } else { "" };
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref_at = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R{info_ref} >>\nstartxref\n{xref_at}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn open_generated(pages: &[GenPage], meta: Option<(&str, &str)>) -> (Pdf, PathBuf) {
    let path = temp_pdf(&generated(pages, meta));
    (Pdf::open(&path).unwrap(), path)
}

fn ink_count(img: &GrayImage) -> usize {
    img.pixels.iter().filter(|&&v| v < 128).count()
}

fn placed(f: &Frame, zoom: f32, w: u32, h: u32) -> Placement {
    f.place(zoom, 0.5, 0.5, w as f32, h as f32, false)
}

/// A whole page in a `w` x `h` view, as it is read.
fn fit(pdf: &mut Pdf, page: usize, margins: Margins, w: u32, h: u32) -> GrayImage {
    let f = pdf.frame(page, margins, (w, h), &[]).unwrap();
    pdf.render_placed(page, &placed(&f, 1.0, w, h), w, h)
        .unwrap()
}

#[test]
fn three_page_fixture_opens_with_meta_and_size() {
    let mut pdf = Pdf::open(&fixture("three-page.pdf")).unwrap();
    assert_eq!(pdf.page_count(), 3);
    assert_eq!(pdf.title(), Some("Folio PDF fixture"));
    assert_eq!(pdf.author(), Some("Folio tests"));
    assert_eq!(pdf.page_size(0).unwrap(), (612.0, 792.0));
    assert!(matches!(pdf.page_size(3), Err(Error::InvalidArgument(_))));
    let view = fit(&mut pdf, 0, Margins::Thin, SCREEN_W, SCREEN_H);
    assert_eq!((view.w, view.h), (SCREEN_W, SCREEN_H));
    assert!(ink_count(&view) > 1000, "page 0 has text ink");
    assert!(view.pixels.iter().all(|&v| v % 17 == 0), "16 levels only");
    assert_eq!(view.pixels[0], 255, "canvas corner is white");
}

#[test]
fn broken_xref_fixture_opens_and_reads() {
    // The xref offsets are wrong but the objects are intact; hayro
    // finds them by scanning, as on the Kindle.
    let mut pdf = Pdf::open(&fixture("pdf-broken-xref.pdf")).unwrap();
    assert_eq!(pdf.page_count(), 3);
    assert_eq!(pdf.title(), Some("Broken xref"));
    for page in 0..3 {
        let view = fit(&mut pdf, page, Margins::Thin, 600, 800);
        assert!(ink_count(&view) > 100, "page {page} has ink");
    }
}

#[test]
fn empty_missing_junk_and_directory_are_typed_errors() {
    assert!(matches!(
        Pdf::open(&fixture("empty.pdf")),
        Err(Error::Empty)
    ));
    let missing = fixture("no-such-file.pdf");
    assert!(matches!(Pdf::open(&missing), Err(Error::Io(_))));
    let junk = temp_pdf(b"not a pdf");
    assert!(matches!(Pdf::open(&junk), Err(Error::Damaged(_))));
    let dir = std::env::temp_dir();
    assert!(matches!(Pdf::open(&dir), Err(Error::Io(_))));
    let _ = fs::remove_file(&junk);
}

#[test]
fn oversized_file_is_refused_before_parsing() {
    // A sparse file past the cap: refused from metadata alone, so
    // this needs no real 128 MB.
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("folio-pdf-test-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("huge.pdf");
    let f = fs::File::create(&path).unwrap();
    f.set_len(folio_pdf::MAX_PDF_BYTES + 1).unwrap();
    drop(f);
    assert!(matches!(Pdf::open(&path), Err(Error::TooLarge(_))));
    let _ = fs::remove_file(&path);
}

#[test]
fn trimming_is_tighter_holds_all_ink_and_scales_up_content() {
    let (mut pdf, path) = open_generated(
        &[
            gen_page(
                612.0,
                792.0,
                &[
                    "Trimming keeps every stroke",
                    "Second line of text",
                    "A third line here",
                ],
            ),
            gen_page(612.0, 792.0, &["Page two text"]),
            gen_page(612.0, 792.0, &["Page three text", "More of it"]),
        ],
        Some(("Trim", "Tester")),
    );
    let f = pdf.frame(0, Margins::Thin, (600, 800), &[]).unwrap();
    let b = f.shown;
    // One-inch-ish margins of a Letter page: well inside the sheet.
    assert!(b[0] > 60.0 && b[1] > 45.0, "{b:?}");
    assert!(b[2] < 1180.0 && b[3] < f.page_h * 0.97, "{b:?}");
    // Every ink pixel of the page as printed lies inside the box (a little
    // room for the size of a pixel in the small rendering it is found in).
    let whole = pdf.small(0, 1240, 2000).unwrap();
    let mut checked = 0usize;
    for (i, _) in whole.pixels.iter().enumerate().filter(|p| *p.1 < 238) {
        let k = PAGE_UNITS / whole.w as f32;
        let x = (i as u32 % whole.w) as f32 * k;
        let y = (i as u32 / whole.w) as f32 * k;
        assert!(
            x >= b[0] - 5.0 && x <= b[2] + 5.0 && y >= b[1] - 5.0 && y <= b[3] + 5.0,
            "ink at ({x}, {y}) outside {b:?}"
        );
        checked += 1;
    }
    assert!(checked > 1000);
    // Trimmed, the same content is drawn larger: more dark pixels.
    let trimmed = fit(&mut pdf, 0, Margins::Thin, 600, 800);
    let plain = fit(&mut pdf, 0, Margins::Printed, 600, 800);
    assert!(
        ink_count(&trimmed) > ink_count(&plain) * 3 / 2,
        "trimmed {} vs plain {}",
        ink_count(&trimmed),
        ink_count(&plain)
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn neighbouring_pages_share_one_scale() {
    // Page 1 has a single short line; its neighbours are full.
    let full: Vec<&str> = (0..8).map(|_| "A full page of text here").collect();
    let (mut pdf, path) = open_generated(
        &[
            gen_page(612.0, 792.0, &full),
            gen_page(612.0, 792.0, &["Short."]),
            gen_page(612.0, 792.0, &full),
        ],
        None,
    );
    let s0 = pdf.frame(0, Margins::Thin, (700, 900), &[]).unwrap().scale;
    let s1 = pdf.frame(1, Margins::Thin, (700, 900), &[]).unwrap().scale;
    let s2 = pdf.frame(2, Margins::Thin, (700, 900), &[]).unwrap().scale;
    assert!((s0 - s1).abs() < 1e-6, "scales {s0} {s1} {s2}");
    assert!((s1 - s2).abs() < 1e-6, "scales {s0} {s1} {s2}");
    let _ = fs::remove_file(&path);
}

#[test]
fn a_blank_page_is_white() {
    let (mut pdf, path) = open_generated(
        &[
            gen_page(612.0, 792.0, &[""]),
            gen_page(612.0, 792.0, &["Text after blank"]),
        ],
        None,
    );
    let img = fit(&mut pdf, 0, Margins::Thin, 400, 520);
    assert!(img.pixels.iter().all(|&v| v == 255));
    let whole = pdf.small(0, 400, 520).unwrap();
    assert_eq!((whole.w, whole.h), (400, 518), "nothing around it");
    let _ = fs::remove_file(&path);
}

#[test]
fn landscape_page_is_centred_in_a_portrait_canvas() {
    let (mut pdf, path) = open_generated(
        &[gen_page(792.0, 612.0, &["Landscape text", "Second line"])],
        None,
    );
    assert_eq!(pdf.page_size(0).unwrap(), (792.0, 612.0));
    let f = pdf.frame(0, Margins::Printed, (400, 600), &[]).unwrap();
    let at = placed(&f, 1.0, 400, 600);
    // The width fits; the page stands in the middle of the height.
    assert!((at.scale - 400.0 / PAGE_UNITS).abs() < 1e-4 && at.x.abs() < 1.0);
    let bottom = 600.0 - (at.y + f.page_h * at.scale);
    assert!(
        at.y > 100.0 && (at.y - bottom).abs() < 1.5,
        "{} {bottom}",
        at.y
    );
    let view = pdf.render_placed(0, &at, 400, 600).unwrap();
    assert!(ink_count(&view) > 100, "landscape text rendered");
    let _ = fs::remove_file(&path);
}

#[test]
fn huge_page_fits_a_small_canvas() {
    let (mut pdf, path) = open_generated(
        &[gen_page(3000.0, 4000.0, &["Huge page", "tiny text"])],
        None,
    );
    assert_eq!(pdf.page_size(0).unwrap(), (3000.0, 4000.0));
    let view = fit(&mut pdf, 0, Margins::Thin, 300, 400);
    assert_eq!((view.w, view.h), (300, 400));
    assert!(ink_count(&view) > 20, "the huge page still shows its text");
    let _ = fs::remove_file(&path);
}

#[test]
fn a_view_inside_a_wider_rendering_is_cut_out_of_it() {
    let (mut pdf, path) = open_generated(
        &[gen_page(
            612.0,
            792.0,
            &["Moving must not shimmer", "the whole page render"],
        )],
        None,
    );
    let f = pdf.frame(0, Margins::Thin, (700, 900), &[]).unwrap();
    let mut at = f.place(2.0, 0.2, 0.0, 700.0, 900.0, false);
    assert!(pdf.print_ahead(0, &at, (700, 900), (175, 225)).unwrap());
    assert!(!pdf.print_ahead(0, &at, (700, 900), (0, 0)).unwrap());
    assert_eq!(pdf.cache_len(), 1);
    let first = pdf.render_placed(0, &at, 700, 900).unwrap();
    // The view moves by whole pixels and shows the same pixels, moved.
    at.x -= 37.0;
    at.y -= 21.0;
    let moved = pdf.render_placed(0, &at, 700, 900).unwrap();
    assert_eq!(pdf.cache_len(), 1, "nothing was drawn anew");
    assert!(ink_count(&moved) > 500);
    for y in 0..879usize {
        assert_eq!(
            first.pixels[(y + 21) * 700 + 37..(y + 22) * 700],
            moved.pixels[y * 700..y * 700 + 663],
            "row {y}"
        );
    }
    // Out of its reach: a rendering of its own, and never what is on the
    // screen thrown out for one that is not needed yet.
    at.x -= 400.0;
    pdf.print(0, &at, 700, 900).unwrap();
    assert_eq!(pdf.cache_len(), 2);
    let _ = fs::remove_file(&path);
}

#[test]
fn a_view_drawn_from_another_corner_is_the_same_but_for_a_gray_level() {
    let page = gen_page(612.0, 792.0, &["Region rendering must match", "all of it"]);
    let (mut pdf, path) = open_generated(&[page], None);
    let f = pdf.frame(0, Margins::Thin, (700, 900), &[]).unwrap();
    let at = f.place(2.0, 0.2, 0.0, 700.0, 900.0, false);
    let own = pdf.render_placed(0, &at, 700, 900).unwrap();
    let mut wide = pdf.reopen().unwrap();
    wide.print_ahead(0, &at, (700, 900), (175, 225)).unwrap();
    let cut = wide.render_placed(0, &at, 700, 900).unwrap();
    let mut off = 0;
    for (a, b) in own.pixels.iter().zip(&cut.pixels) {
        assert!(a.abs_diff(*b) <= 17);
        off += usize::from(a != b);
    }
    assert!(off < 700, "{off}");
    let _ = fs::remove_file(&path);
}

#[test]
fn bolder_print_is_darker_and_nothing_else_changes() {
    let page = gen_page(612.0, 792.0, &["Thin print of a school", "worksheet"]);
    let (mut pdf, path) = open_generated(&[page], None);
    let plain = fit(&mut pdf, 0, Margins::Thin, 700, 900);
    pdf.set_darker(true);
    let bold = fit(&mut pdf, 0, Margins::Thin, 700, 900);
    assert!(plain.pixels.iter().zip(&bold.pixels).all(|(a, b)| b <= a));
    let dark = |i: &GrayImage| i.pixels.iter().map(|&v| 255 - u64::from(v)).sum::<u64>();
    let (a, b) = (dark(&plain), dark(&bold));
    assert!(b > a * 11 / 10, "{a} {b}");
    pdf.set_darker(false);
    assert_eq!(fit(&mut pdf, 0, Margins::Thin, 700, 900), plain);
    let _ = fs::remove_file(&path);
}

#[test]
fn bad_requests_are_invalid_arguments_not_panics() {
    let (mut pdf, path) = open_generated(&[gen_page(612.0, 792.0, &["Text"])], None);
    let f = pdf.frame(0, Margins::Thin, (300, 300), &[]).unwrap();
    let at = placed(&f, 1.0, 300, 300);
    let bad = |r: Result<GrayImage, Error>| matches!(r, Err(Error::InvalidArgument(_)));
    assert!(bad(pdf.render_placed(9, &at, 100, 100)));
    assert!(bad(pdf.render_placed(0, &at, 0, 100)));
    assert!(bad(pdf.small(9, 10, 10)) && bad(pdf.small(0, 10, 0)));
    for (scale, x) in [
        (0.0, 0.0),
        (f32::NAN, 0.0),
        (1.0, f32::INFINITY),
        (1.0, 1e9),
    ] {
        let at = Placement { scale, x, ..at };
        assert!(bad(pdf.render_placed(0, &at, 10, 10)), "{scale} {x}");
    }
    let far = placed(&f, 4.0, 120, 90);
    assert!(pdf.render_placed(0, &far, 120, 90).is_ok());
    assert!(pdf.frame(9, Margins::Thin, (300, 300), &[]).is_err());
    let _ = fs::remove_file(&path);
}

#[test]
fn the_cache_is_bounded_and_work_ahead_keeps_what_is_on_screen() {
    let words = ["One", "Two", "Three"].map(|t| gen_page(612.0, 792.0, &[t]));
    let path = temp_pdf(&generated(&words, None));
    // Room for exactly two 200x200 pictures.
    let mut pdf = Pdf::open_with_cache_bytes(&path, 80_000).unwrap();
    let f = pdf.frame(0, Margins::Printed, (200, 200), &[]).unwrap();
    let at = placed(&f, 1.0, 200, 200);
    for page in 0..3 {
        pdf.print(page, &at, 200, 200).unwrap();
    }
    assert_eq!((pdf.cache_len(), pdf.cache_bytes()), (2, 80_000));
    pdf.print(1, &at, 200, 200).unwrap();
    assert_eq!(pdf.cache_bytes(), 80_000, "a hit draws nothing");
    // Page 1 is on the screen now: work ahead pushes page 2 out, not it.
    assert!(pdf.print_ahead(0, &at, (200, 200), (0, 0)).unwrap());
    assert!(!pdf.print_ahead(1, &at, (200, 200), (0, 0)).unwrap());
    assert!(!pdf.print_ahead(2, &at, (200, 200), (100, 100)).unwrap());
    assert_eq!((pdf.cache_len(), pdf.cache_bytes()), (2, 80_000));
    let _ = fs::remove_file(&path);
}

#[test]
fn a_single_oversize_picture_is_kept_under_a_tiny_budget() {
    let path = temp_pdf(&generated(&[gen_page(612.0, 792.0, &["Big"])], None));
    let mut pdf = Pdf::open_with_cache_bytes(&path, 1_000).unwrap();
    let view = fit(&mut pdf, 0, Margins::Thin, 400, 400);
    assert_eq!((view.w, view.h), (400, 400));
    assert_eq!(pdf.cache_len(), 1, "the newest is always kept");
    let _ = fs::remove_file(&path);
}
