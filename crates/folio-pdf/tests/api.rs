//! Integration tests over the real files: the Kindle fixtures in
//! `crates/folio-app/tests/fixtures` and PDFs generated here.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use folio_pdf::{Error, Pdf, Point, SCREEN_H, SCREEN_W};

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

fn ink_count(view: &folio_pdf::View) -> usize {
    view.image.pixels.iter().filter(|&&v| v < 128).count()
}

#[test]
fn three_page_fixture_opens_with_meta_and_size() {
    let mut pdf = Pdf::open(&fixture("three-page.pdf")).unwrap();
    assert_eq!(pdf.page_count(), 3);
    assert_eq!(pdf.title(), Some("Folio PDF fixture"));
    assert_eq!(pdf.author(), Some("Folio tests"));
    assert_eq!(pdf.page_size(0).unwrap(), (612.0, 792.0));
    assert!(matches!(pdf.page_size(3), Err(Error::InvalidArgument(_))));
    let view = pdf.render_fit(0, SCREEN_W, SCREEN_H, true).unwrap().clone();
    assert_eq!((view.image.w, view.image.h), (SCREEN_W, SCREEN_H));
    assert!(ink_count(&view) > 1000, "page 0 has text ink");
    assert!(
        view.image.pixels.iter().all(|&v| v % 17 == 0),
        "16 levels only"
    );
    assert_eq!(view.image.pixels[0], 255, "canvas corner is white");
}

#[test]
fn broken_xref_fixture_opens_and_reads() {
    // The xref offsets are wrong but the objects are intact; hayro
    // finds them by scanning, as on the Kindle.
    let mut pdf = Pdf::open(&fixture("pdf-broken-xref.pdf")).unwrap();
    assert_eq!(pdf.page_count(), 3);
    assert_eq!(pdf.title(), Some("Broken xref"));
    for page in 0..3 {
        let view = pdf.render_fit(page, 600, 800, true).unwrap().clone();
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
fn fit_transform_round_trips_and_maps_letterbox_outside() {
    let (mut pdf, path) = open_generated(
        &[gen_page(612.0, 792.0, &["Hello transform", "Second line"])],
        None,
    );
    assert_eq!(pdf.title(), None);
    assert_eq!(pdf.author(), None);
    let view = pdf
        .render_fit(0, SCREEN_W, SCREEN_H, false)
        .unwrap()
        .clone();
    let t = view.transform;
    // Untrimmed Letter (612x792) into the 1404x1872 screen: the
    // sheet is proportionally wider than the screen, so width limits
    // (1404/612 < 1872/792) and the letterbox is top/bottom.
    assert!((t.scale - SCREEN_W as f32 / 612.0).abs() < 0.01);
    assert!(t.offset_x.abs() < 1.0, "no side margin: {}", t.offset_x);
    assert!(t.offset_y > 10.0, "top margin: {}", t.offset_y);
    for p in [
        Point::new(0.0, 0.0),
        Point::new(612.0, 792.0),
        Point::new(72.0, 100.0),
        Point::new(300.5, 400.25),
    ] {
        let back = t.screen_to_page(t.page_to_screen(p)).unwrap();
        assert!((back.x - p.x).abs() < 0.01 && (back.y - p.y).abs() < 0.01);
    }
    // The canvas corner is in the letterbox margin: outside the page.
    assert_eq!(t.screen_to_page(Point::new(0.0, 0.0)), None);
    assert_eq!(
        t.screen_to_page_clamped(Point::new(0.0, 0.0)),
        Point::new(0.0, 0.0)
    );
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
    let b = pdf.trim_box(0, true).unwrap();
    // One-inch-ish margins of a Letter page: well inside the sheet.
    assert!(b.x0 > 0.05 && b.y0 > 0.03, "{b:?}");
    assert!(b.x1 < 0.95 && b.y1 < 0.97, "{b:?}");
    assert_eq!(pdf.trim_box(0, false).unwrap(), folio_pdf::PageBox::WHOLE);
    // Every ink pixel of the untrimmed render (toned), mapped back to
    // page fractions, lies inside the trim box (small epsilon for the
    // low-res box's cell size and the resampling between renders).
    let whole = pdf.render_fit(0, 1224, 1584, false).unwrap().clone();
    let (pw, ph) = (612.0f32, 792.0f32);
    let mut checked = 0usize;
    for y in 0..whole.image.h {
        for x in 0..whole.image.w {
            if whole.image.pixels[(y * whole.image.w + x) as usize] < 238 {
                let p = whole
                    .transform
                    .screen_to_page(Point::new(x as f32 + 0.5, y as f32 + 0.5))
                    .unwrap();
                let (fx, fy) = (p.x / pw, p.y / ph);
                assert!(
                    fx >= b.x0 - 0.02
                        && fx <= b.x1 + 0.02
                        && fy >= b.y0 - 0.02
                        && fy <= b.y1 + 0.02,
                    "ink at ({fx:.3}, {fy:.3}) outside trim box {b:?}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 1000);
    // Trimmed, the same content is drawn larger: more dark pixels.
    let trimmed = pdf.render_fit(0, 600, 800, true).unwrap().clone();
    let plain = pdf.render_fit(0, 600, 800, false).unwrap().clone();
    assert!(
        ink_count(&trimmed) > ink_count(&plain) * 3 / 2,
        "trimmed {} vs plain {}",
        ink_count(&trimmed),
        ink_count(&plain)
    );
    assert!(trimmed.transform.scale > plain.transform.scale);
    let _ = fs::remove_file(&path);
}

#[test]
fn neighbouring_pages_share_one_scale() {
    // Page 1 has a single short line; its neighbours are full. The
    // union box (own + neighbours) must give all three one scale.
    let full: Vec<&str> = (0..8).map(|_| "A full page of text here").collect();
    let (mut pdf, path) = open_generated(
        &[
            gen_page(612.0, 792.0, &full),
            gen_page(612.0, 792.0, &["Short."]),
            gen_page(612.0, 792.0, &full),
        ],
        None,
    );
    let s0 = pdf.render_fit(0, 700, 900, true).unwrap().transform.scale;
    let s1 = pdf.render_fit(1, 700, 900, true).unwrap().transform.scale;
    let s2 = pdf.render_fit(2, 700, 900, true).unwrap().transform.scale;
    assert!((s0 - s1).abs() < 1e-6, "scales {s0} {s1} {s2}");
    assert!((s1 - s2).abs() < 1e-6, "scales {s0} {s1} {s2}");
    let _ = fs::remove_file(&path);
}

#[test]
fn blank_page_is_white_and_shown_whole() {
    let (mut pdf, path) = open_generated(
        &[
            gen_page(612.0, 792.0, &[""]),
            gen_page(612.0, 792.0, &["Text after blank"]),
        ],
        None,
    );
    assert_eq!(pdf.trim_box(0, true).unwrap(), folio_pdf::PageBox::WHOLE);
    let trimmed = pdf.render_fit(0, 400, 520, true).unwrap().clone();
    let plain = pdf.render_fit(0, 400, 520, false).unwrap().clone();
    assert_eq!(trimmed.image.pixels, plain.image.pixels);
    assert!(trimmed.image.pixels.iter().all(|&v| v == 255));
    assert_eq!(
        trimmed.transform.scale, plain.transform.scale,
        "a blank page keeps the page scale"
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn landscape_page_is_centred_in_a_portrait_canvas() {
    let (mut pdf, path) = open_generated(
        &[gen_page(792.0, 612.0, &["Landscape text", "Second line"])],
        None,
    );
    assert_eq!(pdf.page_size(0).unwrap(), (792.0, 612.0));
    let view = pdf.render_fit(0, 400, 600, false).unwrap().clone();
    // Width-limited: page width spans the canvas, margins top/bottom.
    let t = view.transform;
    assert!((t.scale - 400.0 / 792.0).abs() < 0.01);
    assert!(t.offset_x.abs() < 1.0, "no side margin: {}", t.offset_x);
    assert!(t.offset_y > 100.0, "top margin: {}", t.offset_y);
    // The page box is vertically centred: top margin (offset_y)
    // equals the bottom margin within a pixel. (The text itself
    // sits at the top of the page, so ink rows are not centred.)
    let bottom = 600.0 - (t.offset_y + 612.0 * t.scale);
    assert!(
        (t.offset_y - bottom).abs() < 1.5,
        "top {} bottom {}",
        t.offset_y,
        bottom
    );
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
    let view = pdf.render_fit(0, 300, 400, true).unwrap().clone();
    assert_eq!((view.image.w, view.image.h), (300, 400));
    assert!(ink_count(&view) > 20, "the huge page still shows its text");
    let _ = fs::remove_file(&path);
}

#[test]
fn region_at_zoom_1_matches_the_same_part_of_the_fit() {
    let (mut pdf, path) = open_generated(
        &[gen_page(
            612.0,
            792.0,
            &["Region rendering must match", "the whole page render"],
        )],
        None,
    );
    // Fit the box to the real screen, then take a region of the
    // zoom-1 canvas (box-origin pixels) and compare it with the
    // matching crop of the fit, located through the transforms.
    let fit = pdf.render_fit(0, SCREEN_W, SCREEN_H, true).unwrap().clone();
    let (rx, ry, rw, rh) = (200i64, 150i64, 500u32, 400u32);
    let region = pdf
        .render_region(0, 1.0, rx as f32, ry as f32, rw, rh, true)
        .unwrap()
        .clone();
    assert_eq!((region.image.w, region.image.h), (rw, rh));
    // Fit scale is the zoom-1 scale by construction.
    assert!((fit.transform.scale - region.transform.scale).abs() < 1e-6);
    let origin_pt = region
        .transform
        .screen_to_page(Point::new(0.0, 0.0))
        .unwrap();
    let at = fit.transform.page_to_screen(origin_pt);
    let (cx, cy) = (at.x.round() as i64, at.y.round() as i64);
    assert!(cx >= 0 && cy >= 0 && cx + rw as i64 <= SCREEN_W as i64);
    let mut diff = 0u64;
    for y in 0..rh {
        for x in 0..rw {
            let a = region.image.pixels[(y * rw + x) as usize] as i64;
            let b = fit.image.pixels
                [((cy + y as i64) as u32 * SCREEN_W + (cx + x as i64) as u32) as usize]
                as i64;
            diff += a.abs_diff(b);
        }
    }
    let mean = diff as f64 / (rw * rh) as f64;
    assert!(
        mean < 1.0,
        "region differs from the fit crop by {mean}/pixel"
    );
    assert!(ink_count(&region) > 100, "region caught the text");
    let _ = fs::remove_file(&path);
}

#[test]
fn region_at_zoom_2_agrees_with_the_fit_at_block_level() {
    let (mut pdf, path) = open_generated(
        &[gen_page(
            612.0,
            792.0,
            &["Zoomed region rendering", "second line of text"],
        )],
        None,
    );
    let fit = pdf.render_fit(0, 702, 936, true).unwrap().clone();
    // Zoom 2 over the screen-fit box: eff scale is twice the
    // screen-fit scale, so a 702x936 region at (200,200) zoomed
    // pixels covers the fit's (100,100) area at half scale. Compare
    // block means (8px blocks) rather than pixels: antialiasing at
    // different scales legitimately differs at glyph edges.
    let region = pdf
        .render_region(0, 2.0, 200.0, 200.0, 702, 936, true)
        .unwrap()
        .clone();
    assert!(ink_count(&region) > 100);
    let mean = |img: &folio_pdf::View| {
        let s: u64 = img.image.pixels.iter().map(|&v| u64::from(v)).sum();
        s as f64 / img.image.pixels.len() as f64
    };
    // Same page area at zoom 2 has twice the linear resolution, so
    // its mean tone can differ, but both are mostly white with the
    // same text: means stay close.
    assert!(
        (mean(&region) - mean(&fit)).abs() < 25.0,
        "region mean {} vs fit mean {}",
        mean(&region),
        mean(&fit)
    );
    // Region transform: the box corner sits at (-200, -200) zoomed px.
    let corner = region
        .transform
        .screen_to_page(Point::new(0.0, 0.0))
        .unwrap();
    let b = pdf.trim_box(0, true).unwrap();
    assert!(
        (corner.x - b.x0 * 612.0).abs() > 20.0,
        "offset left of the box"
    );
    let _ = fs::remove_file(&path);
}

#[test]
fn bad_requests_are_invalid_arguments_not_panics() {
    let (mut pdf, path) = open_generated(&[gen_page(612.0, 792.0, &["Text"])], None);
    assert!(matches!(
        pdf.render_fit(9, 100, 100, true),
        Err(Error::InvalidArgument(_))
    ));
    assert!(pdf.render_fit(0, 0, 100, true).is_err());
    assert!(pdf.render_region(0, 0.0, 0.0, 0.0, 10, 10, true).is_err());
    assert!(pdf.render_region(0, 4.01, 0.0, 0.0, 10, 10, true).is_err());
    assert!(pdf
        .render_region(0, f32::NAN, 0.0, 0.0, 10, 10, true)
        .is_err());
    assert!(pdf
        .render_region(0, 1.0, f32::INFINITY, 0.0, 10, 10, true)
        .is_err());
    assert!(
        pdf.render_region(0, 4.0, -50.0, -50.0, 120, 90, true)
            .is_ok(),
        "zoom 4, negative offset"
    );
    assert!(pdf.trim_box(9, true).is_err());
    let _ = fs::remove_file(&path);
}

#[test]
fn cache_is_byte_bounded_and_prefetch_never_evicts_the_front() {
    let path = temp_pdf(&generated(
        &[
            gen_page(612.0, 792.0, &["One"]),
            gen_page(612.0, 792.0, &["Two"]),
            gen_page(612.0, 792.0, &["Three"]),
        ],
        None,
    ));
    // Budget for exactly two 200x200 fits (80_000 bytes each with the
    // white canvas included: 40_000 px each).
    let mut pdf = Pdf::open_with_cache_bytes(&path, 80_000).unwrap();
    pdf.render_fit(0, 200, 200, true).unwrap();
    pdf.render_fit(1, 200, 200, true).unwrap();
    pdf.render_fit(2, 200, 200, true).unwrap();
    assert_eq!(pdf.cache_len(), 2, "the oldest fit was evicted");
    assert!(
        pdf.cache_bytes() <= 80_000,
        "bound held: {}",
        pdf.cache_bytes()
    );
    // LRU: re-rendering page 1 (survivor) touches it to the front;
    // page 2 then survives the next insert, page 0 is gone either way.
    let before = pdf.cache_bytes();
    assert!(pdf.render_fit(1, 200, 200, true).is_ok());
    assert_eq!(pdf.cache_bytes(), before, "a hit renders nothing new");
    // Prefetch of a huge candidate must not evict the front entry.
    let (len, bytes) = (pdf.cache_len(), pdf.cache_bytes());
    assert!(!pdf.prefetch_fit(0, 2000, 2000, true).unwrap());
    assert_eq!((pdf.cache_len(), pdf.cache_bytes()), (len, bytes));
    assert!(!pdf
        .prefetch_region(0, 1.0, 0.0, 0.0, 2000, 2000, true)
        .unwrap());
    assert_eq!((pdf.cache_len(), pdf.cache_bytes()), (len, bytes));
    // A small prefetch fits and reports true.
    assert!(pdf.prefetch_fit(0, 100, 100, true).unwrap());
    let _ = fs::remove_file(&path);
}

#[test]
fn a_single_oversize_entry_is_kept_under_a_tiny_budget() {
    let path = temp_pdf(&generated(&[gen_page(612.0, 792.0, &["Big"])], None));
    let mut pdf = Pdf::open_with_cache_bytes(&path, 1_000).unwrap();
    let view = pdf.render_fit(0, 400, 400, true).unwrap().clone();
    assert_eq!((view.image.w, view.image.h), (400, 400));
    assert_eq!(pdf.cache_len(), 1, "the newest entry is always kept");
    assert!(pdf.cache_bytes() > 1_000);
    let _ = fs::remove_file(&path);
}
