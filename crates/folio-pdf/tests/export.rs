//! Exports read back: by our own reader here; qpdf, Poppler and MuPDF were
//! used by hand while this was written.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use folio_pdf::export::{safe_stem, Options, Shape, Sheet};
use folio_pdf::{Error, Margins, Pdf, PAGE_UNITS};

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("folio-export-{}-{n}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn pdf(&self, bytes: &[u8]) -> PathBuf {
        let p = self.0.join("in.pdf");
        fs::write(&p, bytes).unwrap();
        p
    }

    fn files(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.0.join("exported"))
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file(objects: &[String]) -> Vec<u8> {
    let mut o = b"%PDF-1.4\n".to_vec();
    let mut at = Vec::new();
    for (i, b) in objects.iter().enumerate() {
        at.push(o.len());
        o.extend(format!("{} 0 obj\n{b}\nendobj\n", i + 1).bytes());
    }
    let x = o.len();
    o.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
    at.iter()
        .for_each(|a| o.extend(format!("{a:010} 00000 n \n").bytes()));
    o.extend(
        format!(
            "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF",
            at.len() + 1
        )
        .bytes(),
    );
    o
}

fn stream(entries: &str, s: &str) -> String {
    format!("<<{entries}/Length {}>>stream\n{s}\nendstream", s.len())
}

/// Pages with the given entries, each with a black square near its lower
/// left corner in page space. The font sits in the page tree.
fn pages(entries: &[&str]) -> Vec<u8> {
    let kids: String = (0..entries.len())
        .map(|i| format!("{} 0 R ", 5 + i))
        .collect();
    let mut o = vec![
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        format!(
            "<</Type/Pages/Kids[{kids}]/Count {}/MediaBox[0 0 400 600]/Resources<</Font<</F1 3 0 R>>>>>>",
            entries.len()
        ),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        // Leaves its state changed at the end: scaled, clipped, unbalanced.
        stream(
            "",
            "0 g 60 80 50 50 re f BT /F1 30 Tf 100 300 Td (Hello) Tj ET q 3 0 0 3 9 9 cm 0 0 5 5 re W n",
        ),
    ];
    for e in entries {
        o.push(format!("<</Type/Page/Parent 2 0 R/Contents 4 0 R{e}>>"));
    }
    file(&o)
}

fn line(points: &[(f32, f32)]) -> Shape {
    Shape::Stroke {
        points: points.to_vec(),
        width: 13.0,
        gray: 0,
        round: true,
        multiply: false,
    }
}

fn whole(pdf: &mut Pdf, page: usize) -> Vec<u8> {
    let f = pdf.frame(page, Margins::Printed, (620, 2000), &[]).unwrap();
    let mut at = f.place(1.0, 0.5, 0.5, 620.0, 2000.0, false);
    at.x = 0.0;
    at.y = 0.0;
    pdf.render_placed(page, &at, 620, 1000).unwrap().pixels
}

fn export(pdf: &Pdf, dir: &Dir, options: &Options, sheets: &[Sheet]) -> Result<PathBuf, Error> {
    pdf.export(
        &dir.0.join("exported"),
        "Out",
        None,
        options,
        sheets.len(),
        &mut |i| sheets[i].clone(),
        &mut |_, _| true,
    )
    .map(|e| {
        assert_eq!(fs::metadata(&e.path).unwrap().len(), e.bytes);
        e.path
    })
}

fn source(page: usize, shapes: Vec<Shape>) -> Sheet {
    Sheet::Source { page, shapes }
}

#[test]
fn turned_and_cropped_pages_come_out_as_they_are_shown() {
    let dir = Dir::new();
    let entries = [
        "",
        "/Rotate 90",
        "/Rotate 180",
        "/Rotate 270",
        "/CropBox[40 50 300 450]",
        "/Rotate 90/CropBox[40 50 300 450]/MediaBox[-10 -20 500 700]",
        "/Rotate -90/CropBox[40 50 900 450]",
    ];
    let mut src = Pdf::open(&dir.pdf(&pages(&entries))).unwrap();
    // A corner at the same place of every page as it is shown.
    let mark = vec![
        line(&[(300.0, 200.0), (700.0, 200.0)]),
        line(&[(700.0, 200.0), (700.0, 400.0)]),
    ];
    let sheets: Vec<Sheet> = (0..entries.len())
        .map(|i| source(i, mark.clone()))
        .collect();
    let path = export(&src, &dir, &Options::default(), &sheets).unwrap();
    let mut out = Pdf::open(&path).unwrap();
    assert_eq!(out.page_count(), entries.len());
    for (i, e) in entries.iter().enumerate() {
        assert_eq!(src.page_size(i).unwrap(), out.page_size(i).unwrap(), "{e}");
        let (a, b) = (whole(&mut src, i), whole(&mut out, i));
        // Half scale: the stroke runs along y 100 from x 150 to 350.
        assert!(
            b[100 * 620 + 250] < 40,
            "{e}: the stroke is where it was drawn"
        );
        assert!(b[170 * 620 + 350] < 40, "{e}");
        let print = a.iter().filter(|v| **v < 128).count();
        assert!(print > 300, "{e}: there is print to compare");
        for (at, (a, b)) in a.iter().zip(&b).enumerate() {
            let (x, y) = (at % 620, at / 620);
            let near = (140..360).contains(&x) && (90..210).contains(&y);
            assert!(near || a == b, "{e}: {x},{y} was {a}, is {b}");
        }
    }
}

#[test]
fn gray_print_is_half_strength_and_the_ink_is_not() {
    let dir = Dir::new();
    let mut src = Pdf::open(&dir.pdf(&pages(&[""]))).unwrap();
    let options = Options {
        gray_print: true,
        title: "गणित (4)".into(),
    };
    let s = [source(0, vec![line(&[(300.0, 200.0), (700.0, 200.0)])])];
    let path = export(&src, &dir, &options, &s).unwrap();
    let mut out = Pdf::open(&path).unwrap();
    assert_eq!(out.title(), Some("गणित (4)"));
    let (a, b) = (whole(&mut src, 0), whole(&mut out, 0));
    let square = 780 * 620 + 130;
    assert_eq!(a[square], 0);
    assert!((60..130).contains(&b[square]), "{}", b[square]);
    assert!(b[100 * 620 + 250] < 20);
}

#[test]
fn the_highlighter_leaves_print_readable_and_fields_do_not_hide_ink() {
    let dir = Dir::new();
    let mut o = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 620 620]/Contents[4 0 R 5 0 R]/Annots[7 0 R 8 0 R]>>".into(),
        // An array of streams is one stream, cut anywhere between tokens.
        stream("", "0 g 100 100"),
        stream("", "200 200 re f"),
        stream("/Type/XObject/Subtype/Form/BBox[0 0 100 100]", "1 g 0 0 100 100 re f"),
    ];
    o.push(
        "<</Type/Annot/Subtype/Widget/Rect[400 400 600 500]/AP<</N 6 0 R>>/Parent 3 0 R>>".into(),
    );
    o.push("<</Type/Annot/Subtype/Widget/F 2/Rect[0 0 620 620]/AP<</N 6 0 R>>>>".into());
    let src = Pdf::open(&dir.pdf(&file(&o))).unwrap();
    let hi = Shape::Stroke {
        points: vec![(100.0, 800.0), (900.0, 800.0)],
        width: 100.0,
        gray: 187,
        round: false,
        multiply: true,
    };
    let s = [source(
        0,
        vec![hi, line(&[(900.0, 300.0), (1100.0, 300.0)])],
    )];
    let mut out = Pdf::open(&export(&src, &dir, &Options::default(), &s).unwrap()).unwrap();
    let v = whole(&mut out, 0);
    let at = |x: usize, y: usize| v[y * 620 + x];
    assert_eq!(at(200, 400), 0, "print under the highlighter");
    assert!((130..200).contains(&at(400, 400)), "{}", at(400, 400));
    assert_eq!(at(500, 150), 0, "ink over a white form field");
}

#[test]
fn overlapping_highlights_multiply_once_in_the_export() {
    let dir = Dir::new();
    let src = Pdf::open(&dir.pdf(&pages(&[""]))).unwrap();
    let hi = |a: f32, b: f32| Shape::Stroke {
        points: vec![(a, 800.0), (b, 800.0)],
        width: 100.0,
        gray: 187,
        round: false,
        multiply: true,
    };
    // Two passes over the middle of the line.
    let s = [source(0, vec![hi(100.0, 900.0), hi(400.0, 1100.0)])];
    let mut out = Pdf::open(&export(&src, &dir, &Options::default(), &s).unwrap()).unwrap();
    let v = whole(&mut out, 0);
    let at = |x: usize, y: usize| v[y * 620 + x];
    // Page units at half size, y flipped: row 400 is the line. Columns 100
    // and 325 are single-pass and overlap: same gray, not darker.
    assert_eq!(at(325, 400), at(100, 400), "overlap no darker than single");
    assert!((80..=200).contains(&at(100, 400)), "{}", at(100, 400));
}

#[test]
fn pages_of_our_own_need_nothing_from_the_source() {
    let dir = Dir::new();
    let src = Pdf::open(&dir.pdf(&pages(&["", ""]))).unwrap();
    let s = [Sheet::Blank {
        width: 595.0,
        height: 770.0,
        shapes: vec![
            Shape::Lines {
                lines: vec![[0.0, 206.0, PAGE_UNITS, 206.0]],
                width: 6.0,
                gray: 0x99,
            },
            line(&[(100.0, 400.0)]),
            line(&[(f32::NAN, 0.0)]),
        ],
    }];
    let path = export(&src, &dir, &Options::default(), &s).unwrap();
    assert!(fs::metadata(&path).unwrap().len() < 3000);
    let mut out = Pdf::open(&path).unwrap();
    assert_eq!(out.page_size(0).unwrap(), (595.0, 770.0));
    let v = whole(&mut out, 0);
    assert!((60..160).contains(&v[103 * 620 + 300]));
    assert!(v[200 * 620 + 50] < 60, "a dot is a dot");
}

#[test]
fn names_are_safe_and_nothing_is_written_over() {
    let dir = Dir::new();
    let src = Pdf::open(&dir.pdf(&pages(&[""]))).unwrap();
    let goal = dir.0.join("exported");
    let go = |name: &str, replace: Option<&Path>| {
        src.export(
            &goal,
            name,
            replace,
            &Options::default(),
            1,
            &mut |_| source(0, vec![]),
            &mut |_, _| true,
        )
        .unwrap()
        .path
    };
    let a = go("Maths: 4/5, answered", None);
    assert_eq!(a.file_name().unwrap(), "Maths 4 5, answered.pdf");
    let b = go("Maths: 4/5, answered", None);
    assert_eq!(b.file_name().unwrap(), "Maths 4 5, answered 2.pdf");
    // The same screen again: its own file is replaced, the first one stays.
    let c = go("Maths: 4/5, answered", Some(&b));
    assert_eq!(c, b);
    let d = go("Other", Some(&b));
    assert_eq!(dir.files(), ["Maths 4 5, answered.pdf", "Other.pdf"]);
    assert!(d.exists());
    // Nothing outside the folder is ever taken away.
    go("Third", Some(&dir.0.join("in.pdf")));
    assert!(dir.0.join("in.pdf").exists());

    assert_eq!(safe_stem("../../etc/passwd"), "etc passwd");
    assert_eq!(safe_stem(" .\u{0}\n "), "Worksheet");
    assert_eq!(safe_stem("गणित 4."), "गणित 4");
    let long = safe_stem(&"गणित ".repeat(100));
    assert!(long.len() <= 150 && long.starts_with("गणित"));
}

#[test]
fn a_stopped_or_failed_export_leaves_nothing() {
    let dir = Dir::new();
    let src = Pdf::open(&dir.pdf(&pages(&["", ""]))).unwrap();
    let r = src.export(
        &dir.0.join("exported"),
        "Out",
        None,
        &Options::default(),
        2,
        &mut |i| source(i, vec![]),
        &mut |i, n| {
            assert_eq!(n, 2);
            i == 0
        },
    );
    assert!(matches!(r, Err(Error::Cancelled)));
    let r = export(&src, &dir, &Options::default(), &[source(9, vec![])]);
    assert!(matches!(r, Err(Error::InvalidArgument(_))));
    assert!(export(&src, &dir, &Options::default(), &[]).is_err());
    assert!(dir.files().is_empty(), "{:?}", dir.files());
}

#[test]
fn locked_and_unreadable_files_are_refused_in_words() {
    let dir = Dir::new();
    // A file that says it is encrypted, though it opens.
    let mut b = pages(&[""]);
    let src = Pdf::open(&dir.pdf(&b)).unwrap();
    assert!(!src.is_protected());
    b.extend(b"\n% trailer <</Encrypt 9 0 R>>");
    let src = Pdf::open(&dir.pdf(&b)).unwrap();
    assert!(src.is_protected());
    let e = export(&src, &dir, &Options::default(), &[source(0, vec![])]).unwrap_err();
    assert!(e.to_string().contains("password"));
    // Its answer pages can still go out.
    let own = Sheet::Blank {
        width: 595.0,
        height: 770.0,
        shapes: vec![],
    };
    export(&src, &dir, &Options::default(), &[own]).unwrap();
    // The content of page 2 is missing.
    let b = pages(&["", "/Contents 77 0 R"]);
    let src = Pdf::open(&dir.pdf(&b)).unwrap();
    let n = dir.files().len();
    match export(
        &src,
        &dir,
        &Options::default(),
        &[source(0, vec![]), source(1, vec![])],
    ) {
        Err(Error::Damaged(d)) => assert!(d.contains("page 2"), "{d}"),
        r => panic!("{r:?}"),
    }
    assert_eq!(dir.files().len(), n);
}

/// Any damage: opening, finding margins and exporting end in a result, and a
/// written file opens again with all its pages.
#[test]
fn broken_files_never_panic_and_never_write_a_broken_export() {
    let dir = Dir::new();
    let good = [
        pages(&[
            "",
            "/Rotate 90",
            "/CropBox[40 50 300 450]/Annots[<</AP<</N 4 0 R>>/Rect[0 0 9 9]>>]",
        ]),
        fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../folio-app/tests/fixtures/three-page.pdf"),
        )
        .unwrap(),
    ];
    let mut seed = 11u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize
    };
    let mut exported = 0;
    for round in 0..300 {
        let mut b = good[round % 2].clone();
        match round % 3 {
            0 => b.truncate(next() % b.len()),
            1 => {
                for _ in 0..1 + next() % 12 {
                    let at = next() % b.len();
                    b[at] = next() as u8;
                }
            }
            _ => {
                // Swap numbers around: wrong references, lengths and sizes.
                for _ in 0..1 + next() % 20 {
                    let at = next() % b.len();
                    if b[at].is_ascii_digit() {
                        b[at] = b'0' + (next() % 10) as u8;
                    }
                }
            }
        }
        let Ok(mut pdf) = Pdf::open(&dir.pdf(&b)) else {
            continue;
        };
        let n = pdf.page_count().min(6);
        for i in 0..n {
            let _ = pdf.frame(i, Margins::Thin, (300, 400), &[(i, [0.0, 0.0, 9.0, 9.0])]);
        }
        let sheets: Vec<Sheet> = (0..n)
            .map(|i| source(i, vec![line(&[(1.0, 2.0), (3.0, 4.0)])]))
            .collect();
        if let Ok(p) = export(&pdf, &dir, &Options::default(), &sheets) {
            assert_eq!(Pdf::open(&p).unwrap().page_count(), n);
            fs::remove_file(p).unwrap();
            exported += 1;
        }
    }
    assert!(exported > 60, "{exported}");
    assert!(dir.files().is_empty());
}

#[test]
fn a_pdf_can_be_worked_on_from_another_thread() {
    let dir = Dir::new();
    let mut src = Pdf::open(&dir.pdf(&pages(&["", ""]))).unwrap();
    let mut other = src.reopen().unwrap();
    let survey = std::thread::spawn(move || other.survey().clone())
        .join()
        .unwrap();
    assert!(src.known_survey().is_none());
    assert!(src.set_survey(survey.clone()));
    assert_eq!(src.survey(), &survey);
    let mut third = Pdf::open(&dir.pdf(&pages(&[""]))).unwrap();
    assert!(!third.set_survey(survey));
}
