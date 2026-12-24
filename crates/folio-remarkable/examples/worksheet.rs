//! Host tool: views and export of a PDF with writing on it.
//! worksheet FILE OUTDIR [SEED]
use folio_layout::{Canvas, Fonts};
use folio_pdf::{Margins, Pdf};
use folio_remarkable::ink::{self, Area, InkView, Kind as Tool, LiveStroke, Stroke};
use folio_remarkable::worksheet::*;
use std::path::Path;
use std::time::Instant;

fn save(c: &Canvas, p: &Path) {
    image::save_buffer(p, &c.pixels, c.width, c.height, image::ColorType::L8).unwrap();
}
fn rss() -> String {
    std::fs::read_to_string("/proc/self/status").unwrap().lines()
        .filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM"))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" ")
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (file, out) = (Path::new(&a[1]), Path::new(&a[2]));
    let stem = file.file_stem().unwrap().to_str().unwrap();
    std::fs::create_dir_all(out).unwrap();
    let t = Instant::now();
    let mut pdf = match Pdf::open(file) { Ok(p) => p, Err(e) => { println!("{stem}: refused: {e}"); return; } };
    println!("{stem}: open {:?} {} pages, {}", t.elapsed(), pdf.page_count(), rss());
    let mut n = 0;
    loop { let t = Instant::now(); n += 1; let done = pdf.survey_step(); println!("  survey {n} {:?}", t.elapsed()); if done { break; } }
    let text = pdf.survey().to_text();
    assert_eq!(folio_pdf::Survey::from_text(&text).as_ref(), Some(pdf.survey()));
    println!("  survey text {} bytes", text.len());
    let mut w = Worksheet::new(pdf.page_count());
    let mut marks = vec![];
    if let Some(seed) = a.get(3) {
        let s = std::fs::read_to_string(seed).unwrap();
        let g: Vec<Vec<Stroke>> = s.split("--").map(|p| p.trim().lines().map(|l| {
            let v: Vec<f32> = l.split(' ').map(|x| x.parse().unwrap()).collect();
            Stroke::new(if v[0] > 0.0 { Tool::Highlight } else { Tool::Pen }, v[1], v[2..].chunks(2).map(|p| (p[0], p[1])).collect()).unwrap()
        }).collect()).collect();
        for s in &g[0] { w.add_stroke(0, s.clone()); }
        let mut l = LiveStroke::new(Tool::Highlight, 0.0, (200.0, 480.0));
        for i in 0..100 { l.add((200.0 + i as f32 * 5.0, 480.0 + (i % 5) as f32)); }
        w.add_stroke(0, l.finish());
        let mut l = LiveStroke::new(Tool::Highlight, 0.0, (200.0, 700.0));
        for i in 0..100 { l.add((200.0 + i as f32 * 5.0, 700.0 + i as f32)); }
        w.add_stroke(0, l.finish());
        let last = w.len() - 1;
        let h = answer_height(pdf.page_size(last.min(1)).unwrap());
        let at = w.add_answers(Paper::Lined, 2, Place::AtEnd, last, h, &mut marks).unwrap();
        for s in &g[1] { w.add_stroke(at, s.clone()); }
        for s in &g[2] { w.add_stroke(at + 1, s.clone()); }
        w.add_answers(Paper::Squared, 1, Place::AtEnd, 0, h, &mut marks);
    }
    let boxes = w.ink_boxes();
    let mut fonts = Fonts::new();
    for (name, m, top) in [("thin", Margins::Thin, 0), ("normal", Margins::Normal, 0), ("print", Margins::Printed, 0), ("write", Margins::Thin, 124)] {
        for i in 0..w.len().min(7) {
            let (vw, vh) = (1404u32, 1872 - top as u32);
            let mut c = Canvas::new(1404, 1872);
            let clip = Area::new(0, top, 1404, 1872);
            let t = Instant::now();
            match w.pages()[i].kind {
                Kind::Source(s) => {
                    let ink = if name == "write" { &[][..] } else { &boxes[..] };
                    let f = pdf.frame(s, m, (vw, vh), ink).unwrap();
                    let t1 = t.elapsed();
                    let at = f.place(1.0, 0.5, 0.5, vw as f32, vh as f32, top > 0);
                    let v = pdf.render_placed(s, &at, vw, vh).unwrap();
                    let mut px = v.image.pixels.clone();
                    if top > 0 { ink::fade(&mut px); }
                    c.pixels[(top as usize) * 1404..].copy_from_slice(&px);
                    let t2 = t.elapsed();
                    ink::draw_strokes(&mut c, &w.pages()[i].ink, &InkView::placed(&at, (0, top), clip));
                    println!("  {name} {i}: k {:.4} x {:.1} y {:.1} box {:?} frame {:?} render {:?} ink {:?}", at.scale, at.x, at.y, f.shown.map(|v| v.round()), t1, t2 - t1, t.elapsed() - t2);
                }
                Kind::Answer { paper, height, .. } => {
                    let f = folio_pdf::Frame::whole(height, vw as f32, vh as f32);
                    let at = f.place(1.0, 0.5, 0.5, vw as f32, vh as f32, true);
                    let v = InkView::placed(&at, (0, top), clip);
                    let head = w.heading(i, "Maths Worksheet 4").unwrap();
                    draw_paper(&mut c, &mut fonts, paper, Some(&head), height, &v);
                    let t2 = t.elapsed();
                    ink::draw_strokes(&mut c, &w.pages()[i].ink, &v);
                    println!("  {name} {i}: answer paper {:?} ink {:?}", t2, t.elapsed() - t2);
                }
            }
            save(&c, &out.join(format!("{stem}-{name}-{i}.png")));
        }
    }
    let mut c = Canvas::new(1000, 400);
    for (i, p) in Paper::ALL.into_iter().enumerate() { draw_paper_sample(&mut c, p, Area::new(12 + 300 * i as i32, 12, 252 + 300 * i as i32, 322)); }
    save(&c, &out.join("samples.png"));
    for (n, what) in [("all", ExportWhat::default()), ("gray", ExportWhat { gray_print: true, ..Default::default() }), ("answers", ExportWhat { answers_only: true, ..Default::default() })] {
        let t = Instant::now();
        match w.export_job(&pdf, stem, what).and_then(|j| j.run(&out.join(format!("{stem}-{n}")), None, &mut |_, _| true)) {
            Ok(e) => println!("  export {n}: {:?} {} pages {} bytes {:?} {}", e.path, e.pages, e.bytes, t.elapsed(), rss()),
            Err(e) => println!("  export {n}: {e}"),
        }
    }
}
