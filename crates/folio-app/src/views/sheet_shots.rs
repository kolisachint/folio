//! Renders every library and sheet state to PNG, to look at them next to the
//! prototype's screenshots, and checks the touch areas of each state.
//!
//! The PNGs are written by an ignored test, so a normal `cargo test` writes
//! nothing:
//!
//! ```text
//! FOLIO_VIEWS_SHOTS=/path/to/dir cargo test -p folio-app --lib views::sheet_shots -- --ignored
//! ```
//!
//! Without `FOLIO_VIEWS_SHOTS` they go to the system temp directory.

use folio_hal::Rect;
use folio_layout::{Canvas, Fonts};
use std::path::{Path, PathBuf};

use super::{home, sheets};
use crate::keyboard::Key;
use crate::scene::{Action, Cover, HomeView, Hot, Scene, SheetView, Status, Tile};

const PORTRAIT: (u32, u32) = (600, 800);
const LANDSCAPE: (u32, u32) = (800, 600);

/// Touch targets must be at least this many pixels in their smaller direction.
const MIN_TOUCH: u32 = 46;

fn out_dir() -> PathBuf {
    match std::env::var_os("FOLIO_VIEWS_SHOTS") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::temp_dir(),
    }
}

/// Writes the canvas as an 8-bit gray PNG.
fn save(c: &Canvas, path: &Path) {
    let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone())
        .expect("canvas holds width x height pixels");
    img.save(path).expect("PNG is written");
}

fn status(clock: &str, wifi: bool) -> Status {
    Status {
        clock: clock.to_string(),
        battery: Some(82),
        charging: false,
        wifi,
    }
}

fn book(title: &str, art: u8, pct: u8, finished: bool) -> Tile {
    Tile {
        title: title.to_string(),
        cover: Cover::Art(art),
        pct,
        finished,
    }
}

fn folder(title: &str, count: usize, minis: &[u8]) -> Tile {
    Tile {
        title: title.to_string(),
        cover: Cover::Folder {
            count,
            minis: minis.iter().map(|&a| Cover::Art(a)).collect(),
        },
        pct: 0,
        finished: false,
    }
}

/// The library root of the prototype: five folders and "The Moon Boat".
fn root_items() -> Vec<Tile> {
    vec![
        folder("Classics", 1, &[]),
        folder("Fiction", 8, &[0, 1]),
        folder("Manuals", 1, &[2]),
        folder("मराठी", 2, &[0, 3]),
        folder("हिंदी", 2, &[0, 3]),
        book("The Moon Boat", 3, 0, false),
    ]
}

/// The Fiction folder's first six books, and its last two.
fn fiction_first() -> Vec<Tile> {
    vec![
        book("Moby-Dick", 0, 4, false),
        book("Pride and Prejudice", 1, 0, false),
        book("Sample 1", 2, 100, true),
        book("Sample 2", 3, 0, false),
        book("Sample 3", 0, 0, false),
        book("Sample 4", 1, 0, false),
    ]
}

fn fiction_last() -> Vec<Tile> {
    vec![book("Sample 5", 2, 0, false), book("Sample 6", 3, 0, false)]
}

/// The keep-reading card: Alice, a fifth of the way through.
fn alice() -> Tile {
    book("Alice in Wonderland", 0, 20, false)
}

/// Draws the library (if any) and then a sheet over it, and saves the picture.
/// Returns the scene, so a test can look at its touch areas.
fn shoot(
    fonts: &mut Fonts,
    dir: &Path,
    name: &str,
    size: (u32, u32),
    library: Option<&HomeView>,
    sheet: Option<&SheetView>,
) -> Scene {
    let mut c = Canvas::new(size.0, size.1);
    let mut s = Scene::default();
    match library {
        Some(v) => home::draw(fonts, &mut c, &mut s, v),
        None => c.fill(255),
    }
    if let Some(v) = sheet {
        // The sheet's own touch areas replace the library's, as in the app.
        s = Scene::default();
        sheets::draw(fonts, &mut c, &mut s, v);
    }
    save(&c, &dir.join(format!("{name}.png")));
    s
}

/// The library view for a state. Only the arguments that differ are given.
#[allow(clippy::too_many_arguments)]
fn library<'a>(
    title: &'a str,
    root: bool,
    toast: Option<&'a str>,
    st: &'a Status,
    keep: Option<&'a Tile>,
    tiles: &'a [Tile],
    first: usize,
    page: usize,
    pages: usize,
    pick: bool,
    kids: bool,
) -> HomeView<'a> {
    HomeView {
        title,
        root,
        toast,
        status: st,
        keep,
        tiles,
        first,
        page,
        pages,
        pick,
        kids,
    }
}

#[test]
#[ignore = "writes PNG states; run with --ignored"]
fn render_every_state() {
    let dir = out_dir().join("views_e2");
    std::fs::create_dir_all(&dir).expect("output directory is created");
    let mut f = Fonts::new();
    let clock = status("7:20", false);
    let clock_wifi = status("7:21", true);
    let clock_land = status("7:24", false);
    let alice = alice();
    let root = root_items();
    let fic1 = fiction_first();
    let fic2 = fiction_last();
    let children = vec![alice.clone()];
    let classics = vec![folder("Children", 1, &[0])];
    let manuals = vec![book("Kindle Rust Specs", 2, 0, false)];
    let hindi = vec![
        book("तीन छोटी कहानियाँ", 0, 0, false),
        book("चाँद की नाव", 3, 0, false),
    ];
    let marathi = vec![
        book("तीन छोट्या गोष्टी", 0, 0, false),
        book("चांदोबाची होडी", 3, 0, false),
    ];
    let mut root7 = root.clone();
    root7.push(book("Phone Book 1", 1, 0, false));
    let chapters: Vec<String> = [
        "Chapter I. Down the Rabbit-Hole",
        "Chapter II. The Pool of Tears",
        "Chapter III. A Caucus-Race and a Long Tale",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let specs: Vec<String> = [
        "Kindle Rust Specs",
        "1. Display pipeline",
        "2. Input and touch",
        "3. Storage layout",
        "4. Wi-Fi transfer",
        "A. Figures",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let many: Vec<String> = (1..=200)
        .map(|i| format!("Chapter {i}. A title that is rather long for one line"))
        .collect();
    let empty: Vec<Tile> = Vec::new();
    let none_names: Vec<String> = Vec::new();

    let (p, l) = (PORTRAIT, LANDSCAPE);
    // 01: the library root, the start state.
    shoot(
        &mut f,
        &dir,
        "01-root",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        None,
    );
    // 02, 03: Fiction, both pages.
    shoot(
        &mut f,
        &dir,
        "02-fiction-p1",
        p,
        Some(&library(
            "Fiction", false, None, &clock, None, &fic1, 0, 0, 2, false, false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "03-fiction-p2",
        p,
        Some(&library(
            "Fiction", false, None, &clock, None, &fic2, 6, 1, 2, false, false,
        )),
        None,
    );
    // 04-08: the other folders.
    shoot(
        &mut f,
        &dir,
        "04-classics",
        p,
        Some(&library(
            "Classics", false, None, &clock, None, &classics, 0, 0, 1, false, false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "05-children",
        p,
        Some(&library(
            "Children", false, None, &clock, None, &children, 0, 0, 1, false, false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "06-manuals",
        p,
        Some(&library(
            "Manuals", false, None, &clock, None, &manuals, 0, 0, 1, false, false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "07-hindi",
        p,
        Some(&library(
            "हिंदी",
            false,
            None,
            &clock,
            None,
            &hindi,
            0,
            0,
            1,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "08-marathi",
        p,
        Some(&library(
            "मराठी",
            false,
            None,
            &clock,
            None,
            &marathi,
            0,
            0,
            1,
            false,
            false,
        )),
        None,
    );

    // 09-12: the item, move and delete sheets over the root.
    let item = SheetView::Item { title: "Fiction" };
    shoot(
        &mut f,
        &dir,
        "09-item-sheet",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&item),
    );
    let targets: Vec<String> = [
        "Classics",
        "Classics › Children",
        "Manuals",
        "मराठी",
        "हिंदी",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mv = SheetView::Move {
        targets: &targets,
        page: 0,
    };
    shoot(
        &mut f,
        &dir,
        "10-move-sheet",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&mv),
    );
    let del = SheetView::Delete {
        title: "Fiction",
        inside: 8,
    };
    shoot(
        &mut f,
        &dir,
        "11-delete-folder",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&del),
    );
    let del1 = SheetView::Delete {
        title: "The Moon Boat",
        inside: 0,
    };
    shoot(
        &mut f,
        &dir,
        "12-delete-book",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&del1),
    );

    // 15: the library menu.
    shoot(
        &mut f,
        &dir,
        "15-menu",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::Menu),
    );

    // 16-18: the New folder sheet, empty, typed and with the digits page.
    let nf = SheetView::NewFolder {
        name: "",
        numeric: false,
        upper: true,
        error: None,
    };
    shoot(
        &mut f,
        &dir,
        "16-new-folder-empty",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&nf),
    );
    let nf = SheetView::NewFolder {
        name: "Notes",
        numeric: false,
        upper: false,
        error: None,
    };
    shoot(
        &mut f,
        &dir,
        "17-new-folder-typed",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&nf),
    );
    let nf = SheetView::NewFolder {
        name: "Notes",
        numeric: true,
        upper: false,
        error: None,
    };
    shoot(
        &mut f,
        &dir,
        "18-new-folder-symbols",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&nf),
    );

    // 19, 36: a toast over the title; 21, 37: the seventh tile and its second page.
    shoot(
        &mut f,
        &dir,
        "19-toast-made",
        p,
        Some(&library(
            "My Books",
            true,
            Some("✓ Made Notes"),
            &clock,
            Some(&alice),
            &root7,
            0,
            0,
            2,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "20-empty-folder",
        p,
        Some(&library(
            "Notes", false, None, &clock, None, &empty, 0, 0, 1, false, false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "21-root-two-pages",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root7,
            0,
            0,
            2,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "22-name-too-long",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::NewFolder {
            name: "The Very Long Name Of A Folder Ok",
            numeric: false,
            upper: false,
            error: Some("That is long enough"),
        }),
    );
    shoot(
        &mut f,
        &dir,
        "23-pick-mode",
        p,
        Some(&library(
            "My Books", true, None, &clock, None, &root, 0, 0, 1, true, false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "24-kids-confirm",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::Kids),
    );
    shoot(
        &mut f,
        &dir,
        "25-kids-locked",
        p,
        Some(&library(
            "My Books",
            true,
            Some("✓ Locked"),
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            true,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "26-kids-hint",
        p,
        Some(&library(
            "My Books",
            true,
            Some("Hold 3 seconds"),
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            true,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "27-kids-unlocked",
        p,
        Some(&library(
            "My Books",
            true,
            Some("✓ Unlocked"),
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "36-new-book-toast",
        p,
        Some(&library(
            "My Books",
            true,
            Some("✓ Got Phone Book 1"),
            &clock_wifi,
            Some(&alice),
            &root7,
            0,
            0,
            2,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "37-root-page2",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_wifi,
            Some(&alice),
            &root7,
            6,
            1,
            2,
            false,
            false,
        )),
        None,
    );

    // 47, 54, 76: the reader's sheets, drawn over a blank page.
    shoot(
        &mut f,
        &dir,
        "47-letters",
        p,
        None,
        Some(&SheetView::Letters {
            font: 0,
            roomy: false,
        }),
    );
    let toc = SheetView::Toc {
        chapters: &chapters,
        current: Some(0),
        page: 0,
    };
    shoot(&mut f, &dir, "54-toc-alice", p, None, Some(&toc));
    let toc = SheetView::Toc {
        chapters: &specs,
        current: Some(0),
        page: 0,
    };
    shoot(&mut f, &dir, "76-toc-specs", p, None, Some(&toc));

    // 78-79: landscape library, root and Fiction (the card and the pager beside it).
    shoot(
        &mut f,
        &dir,
        "78-land-root",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "79-land-fiction",
        l,
        Some(&library(
            "Fiction",
            false,
            None,
            &clock_land,
            Some(&alice),
            &fic1,
            0,
            0,
            2,
            false,
            false,
        )),
        None,
    );
    // 80-81 are the reader's. 82-83: landscape letters and chapters over a blank page.
    shoot(
        &mut f,
        &dir,
        "82-land-letters",
        l,
        None,
        Some(&SheetView::Letters {
            font: 0,
            roomy: false,
        }),
    );
    let toc = SheetView::Toc {
        chapters: &chapters,
        current: Some(0),
        page: 0,
    };
    shoot(&mut f, &dir, "83-land-toc", l, None, Some(&toc));
    // 86-87: landscape kids confirm over the library, and the locked library.
    shoot(
        &mut f,
        &dir,
        "86-land-kids-confirm",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::Kids),
    );
    shoot(
        &mut f,
        &dir,
        "87-land-kids-locked",
        l,
        Some(&library(
            "My Books",
            true,
            Some("✓ Locked"),
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            true,
        )),
        None,
    );

    // Extra states: the rest of the sheets in both orientations.
    shoot(
        &mut f,
        &dir,
        "x-land-menu",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::Menu),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-item",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&item),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-move",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&mv),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-delete",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&del),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-new-folder",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::NewFolder {
            name: "Notes",
            numeric: false,
            upper: false,
            error: None,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-new-folder-symbols",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::NewFolder {
            name: "",
            numeric: true,
            upper: false,
            error: None,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-pick",
        l,
        Some(&library(
            "My Books",
            true,
            None,
            &clock_land,
            None,
            &root,
            0,
            0,
            1,
            true,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "x-land-pick-folder",
        l,
        Some(&library(
            "Fiction",
            false,
            None,
            &clock_land,
            None,
            &fic1,
            0,
            0,
            2,
            true,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "x-land-empty",
        l,
        Some(&library(
            "Notes",
            false,
            None,
            &clock_land,
            None,
            &empty,
            0,
            0,
            1,
            false,
            false,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "x-port-empty-kids",
        p,
        Some(&library(
            "Notes", false, None, &clock, None, &empty, 0, 0, 1, false, true,
        )),
        None,
    );
    shoot(
        &mut f,
        &dir,
        "x-land-letters-kids-toc",
        l,
        None,
        Some(&SheetView::Kids),
    );
    shoot(
        &mut f,
        &dir,
        "x-port-letters-roomy",
        p,
        None,
        Some(&SheetView::Letters {
            font: 1,
            roomy: true,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-letters-roomy",
        l,
        None,
        Some(&SheetView::Letters {
            font: 2,
            roomy: true,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-toc-specs",
        l,
        None,
        Some(&SheetView::Toc {
            chapters: &specs,
            current: Some(5),
            page: 0,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-port-toc-200",
        p,
        None,
        Some(&SheetView::Toc {
            chapters: &many,
            current: Some(120),
            page: 15,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-land-toc-200",
        l,
        None,
        Some(&SheetView::Toc {
            chapters: &many,
            current: Some(3),
            page: 0,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-port-move-none",
        p,
        Some(&library(
            "My Books",
            true,
            None,
            &clock,
            Some(&alice),
            &root,
            0,
            0,
            1,
            false,
            false,
        )),
        Some(&SheetView::Move {
            targets: &none_names,
            page: 0,
        }),
    );
    shoot(
        &mut f,
        &dir,
        "x-port-empty-move",
        p,
        None,
        Some(&SheetView::Move {
            targets: &none_names,
            page: 0,
        }),
    );
}

/// The centre of a rectangle.
fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.w as i32 / 2, r.y + r.h as i32 / 2)
}

/// Whether a hot area is the sheet's full-screen close or its blank "nothing" area.
/// These cover whole regions on purpose, so the checks below leave them out.
fn is_backdrop(h: &Hot, w: u32, height: u32) -> bool {
    matches!(h.action, Action::Nothing)
        || (h.action == Action::Close && h.rect.w == w && h.rect.h == height)
}

/// Checks that each touchable part of a state is the topmost at its centre (so no later
/// part hides it), and that each one is at least `MIN_TOUCH` in its smaller direction.
fn check_scene(name: &str, s: &Scene, size: (u32, u32)) {
    for h in &s.hots {
        if is_backdrop(h, size.0, size.1) {
            continue;
        }
        let (cx, cy) = centre(h.rect);
        let top = s
            .at(cx, cy)
            .unwrap_or_else(|| panic!("{name}: nothing at {cx},{cy}"));
        assert_eq!(
            top.rect, h.rect,
            "{name}: {:?} at {:?} is hidden at its centre by {:?}",
            h.action, h.rect, top.action
        );
        assert!(
            h.rect.w.min(h.rect.h) >= MIN_TOUCH,
            "{name}: {:?} is only {}x{} px",
            h.action,
            h.rect.w,
            h.rect.h
        );
    }
}

/// Every enabled button of a state is found by `Scene::at` at its centre, with its action.
fn check_enabled(name: &str, s: &Scene, size: (u32, u32), expect: &[Action]) {
    check_scene(name, s, size);
    for a in expect {
        let hit = s
            .hots
            .iter()
            .filter(|h| h.enabled && h.action == *a)
            .find(|h| {
                let (cx, cy) = centre(h.rect);
                s.at(cx, cy).map(|t| t.action == *a).unwrap_or(false)
            });
        assert!(hit.is_some(), "{name}: no enabled {a:?} at its centre");
    }
}

fn draw_home(size: (u32, u32), v: &HomeView) -> Scene {
    let mut f = Fonts::new();
    let mut c = Canvas::new(size.0, size.1);
    let mut s = Scene::default();
    home::draw(&mut f, &mut c, &mut s, v);
    s
}

fn draw_sheet(size: (u32, u32), v: &SheetView) -> Scene {
    let mut f = Fonts::new();
    let mut c = Canvas::new(size.0, size.1);
    let mut s = Scene::default();
    sheets::draw(&mut f, &mut c, &mut s, v);
    s
}

#[test]
fn library_buttons_are_found_at_their_centres() {
    let st = status("7:20", false);
    let alice = alice();
    let root = root_items();
    let fic1 = fiction_first();
    let empty: Vec<Tile> = Vec::new();

    let v = library(
        "My Books",
        true,
        None,
        &st,
        Some(&alice),
        &root,
        0,
        0,
        1,
        false,
        false,
    );
    let s = draw_home(PORTRAIT, &v);
    check_enabled(
        "root portrait",
        &s,
        PORTRAIT,
        &[
            Action::Tile(0),
            Action::Tile(5),
            Action::KeepReading,
            Action::Turn,
            Action::Wifi,
            Action::Menu,
        ],
    );

    let v = library(
        "My Books",
        true,
        None,
        &st,
        Some(&alice),
        &root,
        0,
        0,
        1,
        false,
        false,
    );
    let s = draw_home(LANDSCAPE, &v);
    check_enabled(
        "root landscape",
        &s,
        LANDSCAPE,
        &[
            Action::Tile(0),
            Action::KeepReading,
            Action::Turn,
            Action::Wifi,
            Action::Menu,
        ],
    );

    // Folder with two pages: both arrows, and the first one greyed out.
    let v = library(
        "Fiction", false, None, &st, None, &fic1, 0, 0, 2, false, false,
    );
    let s = draw_home(PORTRAIT, &v);
    check_enabled(
        "fiction p1 portrait",
        &s,
        PORTRAIT,
        &[
            Action::Up,
            Action::LibNext,
            Action::Turn,
            Action::Wifi,
            Action::Menu,
            Action::Tile(5),
        ],
    );
    assert!(
        s.find(&Action::LibPrev).is_none(),
        "the first page has no enabled Back"
    );
    assert!(s
        .hots
        .iter()
        .any(|h| h.action == Action::LibPrev && !h.enabled));

    let v = library(
        "Fiction",
        false,
        None,
        &st,
        Some(&alice),
        &fic1,
        0,
        0,
        2,
        false,
        false,
    );
    let s = draw_home(LANDSCAPE, &v);
    check_enabled(
        "fiction p1 landscape",
        &s,
        LANDSCAPE,
        &[
            Action::LibNext,
            Action::KeepReading,
            Action::Tile(0),
            Action::Turn,
            Action::Menu,
        ],
    );

    // Pick mode shows the black OK, and the kids lock replaces Wi-Fi and Menu.
    let v = library(
        "My Books", true, None, &st, None, &root, 0, 0, 1, true, false,
    );
    let s = draw_home(PORTRAIT, &v);
    check_enabled(
        "pick portrait",
        &s,
        PORTRAIT,
        &[Action::PickOff, Action::Tile(0)],
    );
    let v = library(
        "My Books", true, None, &st, None, &root, 0, 0, 1, true, false,
    );
    let s = draw_home(LANDSCAPE, &v);
    check_enabled("pick landscape", &s, LANDSCAPE, &[Action::PickOff]);

    let v = library(
        "My Books",
        true,
        None,
        &st,
        Some(&alice),
        &root,
        0,
        0,
        1,
        false,
        true,
    );
    let s = draw_home(PORTRAIT, &v);
    check_enabled("kids portrait", &s, PORTRAIT, &[Action::Lock, Action::Turn]);
    assert!(s.find(&Action::Wifi).is_none() && s.find(&Action::Menu).is_none());

    // The empty state has a Wi-Fi button unless the lock is on.
    let v = library(
        "Notes", false, None, &st, None, &empty, 0, 0, 1, false, false,
    );
    let s = draw_home(PORTRAIT, &v);
    check_enabled("empty portrait", &s, PORTRAIT, &[Action::Wifi, Action::Up]);
    let v = library(
        "Notes", false, None, &st, None, &empty, 0, 0, 1, false, true,
    );
    let s = draw_home(PORTRAIT, &v);
    assert!(
        s.find(&Action::Wifi).is_none(),
        "kids mode has no Wi-Fi in the empty state"
    );
    check_scene("empty kids", &s, PORTRAIT);
}

#[test]
fn sheet_buttons_are_found_at_their_centres() {
    let targets: Vec<String> = (0..10).map(|i| format!("Folder {i}")).collect();
    let chapters: Vec<String> = (0..12).map(|i| format!("Chapter {i}. Something")).collect();
    let chapters_small: Vec<String> = vec![
        "Chapter I. Down the Rabbit-Hole".into(),
        "II. The Pool".into(),
    ];
    for size in [PORTRAIT, LANDSCAPE] {
        check_enabled(
            "menu",
            &draw_sheet(size, &SheetView::Menu),
            size,
            &[
                Action::NewFolder,
                Action::PickOn,
                Action::KidsOn,
                Action::Sleep,
                Action::Exit,
                Action::Close,
            ],
        );
        check_enabled(
            "item",
            &draw_sheet(size, &SheetView::Item { title: "Fiction" }),
            size,
            &[
                Action::ItemOpen,
                Action::ItemMove,
                Action::ItemDelete,
                Action::Close,
            ],
        );
        check_enabled(
            "delete",
            &draw_sheet(
                size,
                &SheetView::Delete {
                    title: "Fiction",
                    inside: 8,
                },
            ),
            size,
            &[Action::DeleteOk, Action::Close],
        );
        check_enabled(
            "kids",
            &draw_sheet(size, &SheetView::Kids),
            size,
            &[Action::KidsOk, Action::Close],
        );
        check_enabled(
            "letters",
            &draw_sheet(
                size,
                &SheetView::Letters {
                    font: 1,
                    roomy: true,
                },
            ),
            size,
            &[
                Action::Font(0),
                Action::Font(1),
                Action::Font(2),
                Action::Roomy(false),
                Action::Roomy(true),
                Action::Close,
            ],
        );
        let nf = SheetView::NewFolder {
            name: "Notes",
            numeric: false,
            upper: false,
            error: None,
        };
        check_enabled(
            "new folder",
            &draw_sheet(size, &nf),
            size,
            &[
                Action::MakeFolder,
                Action::Close,
                Action::Key(Key::Char('n')),
                Action::Key(Key::Shift),
                Action::Key(Key::Back),
                Action::Key(Key::Toggle),
                Action::Key(Key::Space),
            ],
        );
        let nf = SheetView::NewFolder {
            name: "Notes",
            numeric: true,
            upper: false,
            error: None,
        };
        check_enabled(
            "new folder digits",
            &draw_sheet(size, &nf),
            size,
            &[
                Action::Key(Key::Char('1')),
                Action::Key(Key::Char('@')),
                Action::Key(Key::Char('\'')),
                Action::Key(Key::Back),
                Action::Key(Key::Toggle),
            ],
        );
        let nf = SheetView::NewFolder {
            name: "",
            numeric: false,
            upper: true,
            error: None,
        };
        let s = draw_sheet(size, &nf);
        check_scene("new folder empty", &s, size);
        assert!(
            s.find(&Action::MakeFolder).is_none(),
            "Make folder is off while the name is empty"
        );
        let mv = SheetView::Move {
            targets: &targets,
            page: 0,
        };
        check_enabled(
            "move p1",
            &draw_sheet(size, &mv),
            size,
            &[Action::MoveTo(0), Action::SheetNext, Action::Close],
        );
        let toc = SheetView::Toc {
            chapters: &chapters,
            current: Some(2),
            page: 0,
        };
        check_enabled(
            "toc",
            &draw_sheet(size, &toc),
            size,
            &[Action::Goto(0), Action::Goto(2), Action::Close],
        );
        let toc = SheetView::Toc {
            chapters: &chapters_small,
            current: None,
            page: 0,
        };
        check_enabled(
            "toc short",
            &draw_sheet(size, &toc),
            size,
            &[Action::Goto(1), Action::Close],
        );
    }
}

#[test]
fn touch_targets_are_at_least_46_pixels() {
    // Every state above is already checked; this test keeps the smallest, the keyboard.
    for size in [PORTRAIT, LANDSCAPE] {
        let nf = SheetView::NewFolder {
            name: "",
            numeric: false,
            upper: true,
            error: None,
        };
        let s = draw_sheet(size, &nf);
        for h in s.hots.iter().filter(|h| matches!(h.action, Action::Key(_))) {
            assert!(
                h.rect.w.min(h.rect.h) >= MIN_TOUCH,
                "key {:?} is {}x{}",
                h.action,
                h.rect.w,
                h.rect.h
            );
        }
    }
}

#[test]
fn sheets_do_not_overlap_the_bar_of_the_library() {
    // A sheet from the top edge of the screen down never covers more than it should:
    // the portrait top is always below the bar of the library.
    let mut f = Fonts::new();
    let chapters: Vec<String> = (0..200).map(|i| format!("Chapter {i}. A title")).collect();
    for page in [0usize, 10, 24] {
        let v = SheetView::Toc {
            chapters: &chapters,
            current: Some(7),
            page,
        };
        let top = sheets::top(&mut f, 600, 800, &v);
        assert!((0..800).contains(&top), "top {top} is on the screen");
        assert!(top > 0, "the sheet leaves a strip of the library above it");
    }
    // A landscape panel starts at the top.
    let v = SheetView::Menu;
    assert_eq!(sheets::top(&mut f, 800, 600, &v), 0);
    // The menu's top: six rows of 76 px plus the 3 px border.
    assert_eq!(sheets::top(&mut f, 600, 800, &v), 800 - 459);
    // The New folder sheet: the sheet and the 314 px keyboard.
    let nf = SheetView::NewFolder {
        name: "",
        numeric: false,
        upper: true,
        error: None,
    };
    assert_eq!(sheets::top(&mut f, 600, 800, &nf), 800 - 235 - 314);
}

#[test]
fn extreme_inputs_do_not_panic_or_overflow() {
    let long = "A title that goes on far beyond what any single line of a tile or a bar can hold, twice over and again".to_string();
    let forty = "x".repeat(40);
    let thirty_wide: String = "W".repeat(40);
    let many_tiles: Vec<Tile> = (0..200)
        .map(|i| book(&long, (i % 4) as u8, (i % 101) as u8, i % 3 == 0))
        .collect();
    let no_tiles: Vec<Tile> = Vec::new();
    let st = status("12:59", true);
    let kids_chapters: Vec<String> = (0..200).map(|i| format!("Chapter {i}. {long}")).collect();

    for size in [PORTRAIT, LANDSCAPE] {
        // Long titles and many tiles, on the first and last page.
        let v = library(
            &long,
            false,
            Some(&long),
            &st,
            Some(&many_tiles[0]),
            &many_tiles,
            0,
            0,
            34,
            true,
            false,
        );
        let s = draw_home(size, &v);
        check_scene("long title", &s, size);
        let v = library(
            &long,
            false,
            None,
            &st,
            None,
            &many_tiles,
            198,
            33,
            34,
            false,
            true,
        );
        let s = draw_home(size, &v);
        check_scene("last page", &s, size);

        // No tiles: the empty state, with and without the lock.
        let v = library(
            "Empty", false, None, &st, None, &no_tiles, 0, 0, 1, false, false,
        );
        check_scene("no tiles", &draw_home(size, &v), size);
        let v = library(
            "Empty", false, None, &st, None, &no_tiles, 0, 0, 1, true, true,
        );
        check_scene("no tiles kids pick", &draw_home(size, &v), size);

        // A 40-character name in a sheet, and a long heading.
        let nf = SheetView::NewFolder {
            name: &thirty_wide,
            numeric: false,
            upper: false,
            error: Some("Up to 40 characters"),
        };
        check_scene("forty name", &draw_sheet(size, &nf), size);
        let nf = SheetView::NewFolder {
            name: &forty,
            numeric: true,
            upper: false,
            error: None,
        };
        check_scene("forty digits", &draw_sheet(size, &nf), size);
        check_scene(
            "long delete",
            &draw_sheet(
                size,
                &SheetView::Delete {
                    title: &long,
                    inside: 1_000_000,
                },
            ),
            size,
        );
        check_scene(
            "long item",
            &draw_sheet(size, &SheetView::Item { title: &long }),
            size,
        );

        // 200 chapters, on any page, with the current one far down the list.
        for page in [0usize, 14, 199] {
            let v = SheetView::Toc {
                chapters: &kids_chapters,
                current: Some(199),
                page,
            };
            check_scene("200 chapters", &draw_sheet(size, &v), size);
        }
        // A page number past the end is clamped, not a panic.
        let v = SheetView::Toc {
            chapters: &kids_chapters,
            current: None,
            page: 10_000,
        };
        check_scene("page past the end", &draw_sheet(size, &v), size);
        let t: Vec<String> = (0..200).map(|i| format!("Folder {i} {long}")).collect();
        let v = SheetView::Move {
            targets: &t,
            page: usize::MAX,
        };
        check_scene("move last page", &draw_sheet(size, &v), size);
    }
}

#[test]
fn a_zero_sized_or_odd_canvas_does_not_panic() {
    let st = status("0:00", false);
    let tiles = root_items();
    let v = library("", true, Some(""), &st, None, &tiles, 0, 0, 1, true, true);
    for size in [(0u32, 0u32), (1, 1), (10, 900), (900, 10)] {
        let mut f = Fonts::new();
        let mut c = Canvas::new(size.0, size.1);
        let mut s = Scene::default();
        home::draw(&mut f, &mut c, &mut s, &v);
        sheets::draw(&mut f, &mut c, &mut s, &SheetView::Menu);
        let _ = sheets::top(&mut f, size.0, size.1, &SheetView::Kids);
    }
}
