//! The `folio` binary: the device run loop, M1 check and the `render` dev tool.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process;

use folio_app::book::Book;
use folio_layout::{draw_footer, paginate_from, render, Canvas, Fonts, Page, Pos, Settings};

/// `folio <version> (<git sha>, <build date>)`, stamped by build.rs.
fn version_string() -> String {
    format!(
        "folio {} ({}, {})",
        env!("CARGO_PKG_VERSION"),
        env!("FOLIO_GIT_SHA"),
        env!("FOLIO_BUILD_DATE")
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("{}", version_string());
            0
        }
        None | Some("help") | Some("--help") | Some("-h") => {
            print_usage();
            0
        }
        Some("m1") => m1(),
        Some("run") => run_cmd(&args[1..]),
        Some("render") => render_cmd(&args[1..]),
        Some("bench") => bench_cmd(&args[1..]),
        Some(other) => {
            eprintln!("folio: unknown command `{other}`");
            print_usage();
            2
        }
    };
    process::exit(code);
}

fn print_usage() {
    println!("usage:");
    println!("  folio --version                            print version, git sha and build date");
    println!("  folio m1                                 draw a test frame on the Kindle");
    println!("  folio run [--root DIR]                   run the app (default root /mnt/us/folio)");
    println!("  folio render <file> [--out DIR] [--pages N] [--size PX]");
    println!("                                           render pages to DIR as .pgm files");
    println!("  folio render --screens DIR               write PNG shots of every screen to DIR");
    println!("  folio render --formats DIR               write PNG shots of each format to DIR");
    println!(
        "  folio render --landscape DIR             write PNG shots of landscape screens to DIR"
    );
    println!("  folio bench                                time page turns and zooms (host, relative only)");
}

/// M1 check (RUNBOOK §5): draw a test frame and show it on the panel.
#[cfg(target_os = "linux")]
fn m1() -> i32 {
    use folio_hal::fb::KindleFb;
    use folio_hal::{Display as _, RefreshMode};
    use folio_layout::Face;

    // A portrait test frame, straight to the panel (no rotation).
    let mut canvas = Canvas::new(folio_hal::SCREEN_WIDTH, folio_hal::SCREEN_HEIGHT);
    let mut fonts = Fonts::new();
    fonts.draw_text(&mut canvas, Face::Serif, 48.0, 40.0, 200.0, "Hello e-ink");
    fonts.draw_text(&mut canvas, Face::Sans, 24.0, 40.0, 260.0, "Folio M1");

    match KindleFb::open() {
        Ok(mut fb) => match fb.present(&canvas.pixels, RefreshMode::Gc16Full) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("folio m1: {e}");
                2
            }
        },
        Err(e) => {
            eprintln!("folio m1: {e}");
            2
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn m1() -> i32 {
    eprintln!("m1 runs only on the device");
    2
}

/// Default root on the Kindle (DESIGN §7.1).
const DEVICE_ROOT: &str = "/mnt/us/folio";

/// `folio run [--root DIR]`: the app's main loop (DESIGN §7.1, §6, §7.9).
fn run_cmd(args: &[String]) -> i32 {
    let mut root = PathBuf::from(DEVICE_ROOT);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--root" => match value(&mut it, "--root") {
                Ok(dir) => root = PathBuf::from(dir),
                Err(msg) => {
                    eprintln!("folio run: {msg}");
                    print_usage();
                    return 2;
                }
            },
            other => {
                eprintln!("folio run: unknown option `{other}`");
                print_usage();
                return 2;
            }
        }
    }

    // Safe mode (§6.2): leave the display alone so the user can fix things.
    if root.join("SAFE").exists() {
        println!("safe mode: SAFE file present");
        return 0;
    }
    install_panic_hook(&root);
    run_device(&root)
}

/// Appends panics to root/log.txt, then runs the default hook (which exits non-zero).
fn install_panic_hook(root: &Path) {
    let log = root.join("log.txt");
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // While the Mac has the drive, the panic goes to stderr only (DESIGN §7.9).
        if folio_app::app::drive_exported() {
            eprintln!("panic: {info}");
        } else if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(f, "panic: {info}");
        }
        default(info);
    }));
}

#[cfg(target_os = "linux")]
fn run_device(root: &Path) -> i32 {
    use folio_app::app::App;
    use folio_app::config::Config;
    use folio_app::storage::Paths;
    use folio_hal::evdev::EvdevInput;
    use folio_hal::fb::KindleFb;
    use folio_hal::lipc::{KindlePower, KindleWifi};
    use folio_hal::suspend::SysfsSuspend;
    use folio_hal::usb::KindleUsb;
    use folio_hal::{Calibration, GestureConfig};
    use std::panic::AssertUnwindSafe;

    let display = match KindleFb::open() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("folio run: display: {e}");
            return 2;
        }
    };
    let mut input = match EvdevInput::open(Calibration::default(), GestureConfig::default()) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("folio run: touch: {e}");
            return 2;
        }
    };
    let paths = Paths::new(root);
    let (config, warning) = Config::load(&paths.config);
    if let Some(w) = warning {
        eprintln!("folio run: config: {w}");
    }
    let mut app = App::new(display, KindlePower, KindleWifi, KindleUsb, paths, config);
    // Only this (Kindle) binary installs a suspend control: the shared
    // `App` defaults to `NoSuspend`, so real sleep stays impossible
    // until this explicit install, before anything can tick (AGENTS.md).
    app.set_real_suspend(Box::new(SysfsSuspend::device_default()));
    // Logged by `start` after its first USB poll, so the line is held (not
    // written to log.txt) while the Mac has the drive.
    app.set_version_line(version_string());
    install_stop_signals();
    // A panic in start or in the loop is logged by the panic hook. Catching it
    // here lets `shutdown` still save and turn Wi-Fi off before the process ends.
    let code = std::panic::catch_unwind(AssertUnwindSafe(|| match app.start() {
        Err(e) => {
            eprintln!("folio run: start: {e}");
            2
        }
        Ok(()) => {
            // Optional diagnostics: powerd's events, if lipc-wait-event exists.
            let powerd = folio_hal::lipc::PowerdEvents::start();
            app.note(if powerd.is_some() {
                "powerd events: lipc-wait-event running (diagnostics)"
            } else {
                "powerd events: lipc-wait-event not found (diagnostics off)"
            });
            run_loop(&mut app, &mut input, powerd.as_ref())
        }
    }))
    .unwrap_or(1);
    // Every exit path ends here (AGENTS.md): save, Wi-Fi off, upload stopped.
    app.shutdown();
    code
}

/// Set by SIGHUP, SIGINT or SIGTERM. The loop checks it and returns, so the
/// launcher can restore the stock UI.
#[cfg(target_os = "linux")]
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "linux")]
extern "C" fn on_stop_signal(_sig: libc::c_int) {
    // Only an atomic store here: it is async-signal-safe.
    STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Installs the stop-flag handler. Signals only set a flag, so the app exits
/// through its normal shutdown path.
#[cfg(target_os = "linux")]
fn install_stop_signals() {
    let handler = on_stop_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
        // SAFETY: `handler` is an `extern "C"` function that only stores to an
        // atomic, so it is safe to run in a signal context.
        unsafe {
            libc::signal(sig, handler);
        }
    }
}

/// Input wait while awake: 500 ms, for upload events, the idle check and the
/// minute clock. Long presses and holds are timed by the input layer itself,
/// so this does not delay them.
#[cfg(any(target_os = "linux", test))]
const AWAKE_POLL_MS: u32 = 500;

/// Input wait while covers are being made: 300 ms, so a new picture shows soon.
#[cfg(any(target_os = "linux", test))]
const COVER_POLL_MS: u32 = 300;

/// Input wait while the reader has text work left (`App::text_work_pending`).
#[cfg(any(target_os = "linux", test))]
const WORK_POLL_MS: u32 = 50;

/// Input wait while soft-asleep. A tap still ends it at once. The wait is
/// bounded so the loop can see the USB cable (DESIGN §7.9): a plug-in wakes
/// the device within this time. Nothing is redrawn on each wait.
#[cfg(any(target_os = "linux", test))]
const SLEEP_POLL_MS: u32 = 2_000;

/// How long the input wait may block: the sleep wait is bounded so USB is seen,
/// and it is shorter while covers are being made or pages laid out ahead.
#[cfg(any(target_os = "linux", test))]
fn poll_timeout_ms(asleep: bool, covers_busy: bool, text_work: bool) -> u32 {
    if asleep {
        SLEEP_POLL_MS
    } else if text_work {
        WORK_POLL_MS
    } else if covers_busy {
        COVER_POLL_MS
    } else {
        AWAKE_POLL_MS
    }
}

/// The event loop. Returns the exit code. `shutdown` is the caller's job.
#[cfg(target_os = "linux")]
fn run_loop(
    app: &mut folio_app::app::App<
        folio_hal::fb::KindleFb,
        folio_hal::lipc::KindlePower,
        folio_hal::lipc::KindleWifi,
        folio_hal::usb::KindleUsb,
    >,
    input: &mut folio_hal::evdev::EvdevInput,
    powerd: Option<&folio_hal::lipc::PowerdEvents>,
) -> i32 {
    use folio_app::app::Outcome;
    use folio_hal::Input as _;

    loop {
        if STOP.load(std::sync::atomic::Ordering::SeqCst) {
            app.note("stop signal: saving and exiting");
            return 0;
        }
        if app.exit_requested() {
            return 0;
        }
        if let Some(p) = powerd {
            while let Some(line) = p.try_next() {
                app.on_powerd_line(&line);
            }
        }
        let timeout = Some(poll_timeout_ms(
            app.is_sleeping(),
            app.covers_busy(),
            app.text_work_pending(),
        ));
        let timed_out = match input.next_event(timeout) {
            Ok(Some(g)) => {
                if app.on_gesture(g) == Outcome::Exit {
                    return 0;
                }
                false
            }
            // The wait timed out (or a signal interrupted it, which the
            // stop flag below also covers).
            Ok(None) => true,
            Err(e) => {
                eprintln!("folio run: input: {e}");
                return 1;
            }
        };
        // A wait is idle only if it really timed out with nothing down:
        // a drag reports no gesture until it lifts, so its waits time
        // out too, and background work then would stall the drag. A stop
        // signal arriving during the wait also ends idleness.
        let touching = input.touching();
        app.set_touching(touching);
        app.set_wait_idle(
            timed_out && !touching && !STOP.load(std::sync::atomic::Ordering::SeqCst),
        );
        app.on_tick();
        // A real suspend resumed inside the tick: drop stale touch
        // contacts before reading input again.
        if app.take_resumed() {
            input.reset_after_resume();
        }
        if app.exit_requested() {
            return 0;
        }
        if let Err(e) = app.check_display() {
            eprintln!("folio run: display: {e}");
            return 2;
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn run_device(_root: &Path) -> i32 {
    eprintln!("run is device-only; use `folio render` on the Mac");
    2
}

struct RenderOpts {
    file: PathBuf,
    out: PathBuf,
    pages: usize,
    size: Option<f32>,
}

fn render_cmd(args: &[String]) -> i32 {
    if let Some(i) = args.iter().position(|a| a == "--screens") {
        return match args.get(i + 1) {
            Some(dir) => render_screens(Path::new(dir)),
            None => {
                eprintln!("folio render: --screens needs a directory");
                2
            }
        };
    }
    if let Some(i) = args.iter().position(|a| a == "--landscape") {
        return match args.get(i + 1) {
            Some(dir) => print_shots(folio_app::shots::render_landscape(Path::new(dir))),
            None => {
                eprintln!("folio render: --landscape needs a directory");
                2
            }
        };
    }
    if let Some(i) = args.iter().position(|a| a == "--formats") {
        return match args.get(i + 1) {
            Some(dir) => render_formats(Path::new(dir)),
            None => {
                eprintln!("folio render: --formats needs a directory");
                2
            }
        };
    }
    let opts = match parse_render(args) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("folio render: {msg}");
            print_usage();
            return 2;
        }
    };
    match run_render(&opts) {
        Ok(()) => 0,
        Err(msg) => {
            eprintln!("folio render: {msg}");
            1
        }
    }
}

/// `folio render --screens DIR`: the dev screenshot set (mock HAL, sample library).
fn render_screens(out: &Path) -> i32 {
    print_shots(folio_app::shots::render_all(out))
}

/// `folio render --formats DIR`: page and menu shots for each format in tests/fixtures.
fn render_formats(out: &Path) -> i32 {
    print_shots(folio_app::shots::render_formats(out))
}

fn print_shots(result: Result<Vec<std::path::PathBuf>, String>) -> i32 {
    match result {
        Ok(files) => {
            for f in &files {
                println!("{}", f.display());
            }
            0
        }
        Err(msg) => {
            eprintln!("folio render: {msg}");
            1
        }
    }
}

fn parse_render(args: &[String]) -> Result<RenderOpts, String> {
    let mut file: Option<PathBuf> = None;
    let mut out = PathBuf::from("./render-out");
    let mut pages = 20usize;
    let mut size: Option<f32> = None;

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--out" => out = PathBuf::from(value(&mut it, "--out")?),
            "--pages" => {
                pages = value(&mut it, "--pages")?
                    .parse()
                    .map_err(|_| "--pages needs a number".to_string())?
            }
            "--size" => {
                size = Some(
                    value(&mut it, "--size")?
                        .parse()
                        .map_err(|_| "--size needs a number of pixels".to_string())?,
                )
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            path => {
                if file.is_some() {
                    return Err("only one file can be given".to_string());
                }
                file = Some(PathBuf::from(path));
            }
        }
    }
    let file = file.ok_or_else(|| "missing <file>".to_string())?;
    Ok(RenderOpts {
        file,
        out,
        pages,
        size,
    })
}

fn value<'a>(it: &mut std::slice::Iter<'a, String>, flag: &str) -> Result<&'a String, String> {
    it.next().ok_or_else(|| format!("{flag} needs a value"))
}

/// Opens the file in place (no copy) and writes DIR/pNNN.pgm for each page.
fn run_render(opts: &RenderOpts) -> Result<(), String> {
    let name = opts
        .file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{}: not a valid file name", opts.file.display()))?;
    let dir: &Path = match opts.file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut book = Book::open(dir, name).map_err(|e| format!("{name}: {e}"))?;
    println!("title:  {}", book.title);
    println!("author: {}", book.author.as_deref().unwrap_or("(none)"));

    fs::create_dir_all(&opts.out).map_err(|e| format!("{}: {e}", opts.out.display()))?;

    let mut settings = Settings::default();
    if let Some(pt) = opts.size {
        settings.size_px = pt;
    }
    let mut fonts = Fonts::new();
    fonts.set_contrast(folio_app::config::DEFAULT_CONTRAST);

    let chapters = book.spine_len();
    let mut written = 0usize;
    for i in 0..chapters {
        if written >= opts.pages {
            break;
        }
        let ch = book
            .chapter(i)
            .map_err(|e| format!("chapter {}: {e}", i + 1))?;
        let mut pos: Pos = (0, 0);
        loop {
            if written >= opts.pages {
                break;
            }
            let page: Page = paginate_from(&mut fonts, &settings, &ch, pos, &mut book.images());
            let byte = ch.byte_of(page.start.0 as usize).unwrap_or(0) as u64;
            let label = book.progress_label(i as u32, byte);

            let mut canvas = Canvas::new(settings.width, settings.height);
            render(&mut fonts, &page, &mut canvas);
            draw_footer(&mut fonts, &mut canvas, &settings, &label, "", 0.0);

            written += 1;
            let path = opts.out.join(format!("p{written:03}.pgm"));
            fs::write(&path, canvas.to_pgm()).map_err(|e| format!("{}: {e}", path.display()))?;

            if page.at_chapter_end || page.end <= page.start {
                break;
            }
            pos = page.end;
        }
    }
    println!("chapters: {chapters}");
    println!("pages written: {written} to {}", opts.out.display());
    Ok(())
}

// ----- bench: host timings for page turns and zooms -----
//
// `folio bench` times the work a page turn or a zoom step does on the CPU,
// with a release build on the host. Host numbers are only relative: the
// Kindle's Cortex-A9 is far slower, and the panel wait (~0.5 s) is not
// included. The generated PDF has 12 dense text pages; the text fixture is
// one long .txt chapter. Each line is the median of its repetitions.

fn bench_cmd(_args: &[String]) -> i32 {
    use folio_app::book::Book;
    use folio_app::library::Library;
    use folio_app::pdf_geom::{self, Panel, PdfGeom};
    use folio_layout::layout::{page_starts, paginate_cached, PageCache};
    use folio_layout::{render_clipped, Canvas, Fonts, Settings};
    use std::time::Instant;

    fn median_ms(mut samples: Vec<f64>) -> (f64, f64) {
        samples.sort_by(|a, b| a.total_cmp(b));
        let min = samples.first().copied().unwrap_or(0.0);
        let med = samples.get(samples.len() / 2).copied().unwrap_or(0.0);
        (med, min)
    }
    fn report(name: &str, samples: Vec<f64>) {
        let (med, min) = median_ms(samples);
        println!("bench {name:<44} median {med:8.2} ms  min {min:8.2} ms");
    }
    fn timed<F: FnMut()>(reps: usize, mut f: F) -> Vec<f64> {
        // One warm-up, then `reps` measured runs.
        f();
        let mut out = Vec::with_capacity(reps);
        for _ in 0..reps {
            let at = Instant::now();
            f();
            out.push(at.elapsed().as_secs_f64() * 1000.0);
        }
        out
    }

    // Drops every cached raster (toggling trim clears them), so a timed
    // render really renders instead of hitting a previous bench op's cache.
    fn cold(b: &mut Book) {
        b.set_pdf_trim(false);
        b.set_pdf_trim(true);
    }

    let dir = std::env::temp_dir().join(format!("folio-bench-{}", process::id()));
    let _ = fs::create_dir_all(&dir);
    let cleanup = || {
        let _ = fs::remove_dir_all(&dir);
    };
    // Dense 12-page PDF: 48 lines of 10 pt text per page, with some rules.
    let pdf_pages: Vec<String> = (0..12)
        .map(|p| {
            let mut s = String::from("BT /F1 10 Tf 36 750 Td ");
            for line in 0..48 {
                let text = format!(
                    "Page {} line {:02}: the quick brown fox jumps over the lazy dog {}. {}",
                    p + 1,
                    line + 1,
                    line * 7 % 13,
                    clock_word((line * 31 + p * 7) % 40)
                );
                s.push_str(&format!("({}) Tj 0 -14 Td ", pdf_escape_bench(&text)));
            }
            s.push_str("0 20 Td 500 0 0 2 re f ET");
            s
        })
        .collect();
    let pdf_texts: Vec<&str> = pdf_pages.iter().map(String::as_str).collect();
    // `sample_pdf` writes one 24 pt line per page; the streams above use the
    // `) Tj ... Td (` trick instead, so build the file around them directly.
    if let Some(code) = bench_pdf(&dir, &pdf_texts) {
        return code;
    }
    // One long text chapter (~60 pages at 26 px).
    let mut txt = String::from("Bench book\n\n");
    let para = "The quick brown fox jumps over the lazy dog while the library keeps \
its folders in order. Every book keeps its place when it is moved, and every \
page turn is a full refresh on the panel.";
    for i in 0..240 {
        txt.push_str(&format!("{para} Paragraph {}.\n\n", i + 1));
    }
    if let Err(e) = fs::write(dir.join("bench.txt"), &txt) {
        eprintln!("folio bench: {e}");
        cleanup();
        return 1;
    }
    println!("bench: host timings, relative only (panel wait excluded)");

    // -- Library save: what a deferred position save avoids on every turn. --
    {
        let mut lib = Library::default();
        for i in 0..400 {
            lib.record_open(&format!("books/book-{i}.epub"));
        }
        let path = dir.join("library.json");
        report(
            "library_save_400_books",
            timed(5, || {
                lib.save(&path).unwrap();
            }),
        );
    }

    // -- PDF: trim ratio (cold boxes), full renders, draws, zoom, pan. --
    let mut book = match Book::open(&dir, "bench.pdf") {
        Ok(b) => b,
        Err(e) => {
            eprintln!("folio bench: {e}");
            cleanup();
            return 1;
        }
    };
    {
        let mut samples = Vec::new();
        for p in 0..book.spine_len() {
            let at = Instant::now();
            std::hint::black_box(book.pdf_page_ratio(p));
            samples.push(at.elapsed().as_secs_f64() * 1000.0);
        }
        report("pdf_trim_ratio_first_call_per_page", samples);
    }
    // Full-page renders at the reader's widths, cycling pages so the single
    // held raster never serves the next call.
    for width in [600u32, 1500, 2400] {
        let mut page = 0usize;
        let n = book.spine_len();
        report(
            &format!("pdf_page_at_w{width}_cycling"),
            timed(7, || {
                cold(&mut book);
                std::hint::black_box(book.pdf_page_at(page, width).map(|i| i.pixels.len()));
                page = (page + 1) % n;
            }),
        );
    }
    // Turn back: page 0, page 1, page 0 again. This now measures a cache
    // hit (page 0 stays in the bounded raster cache); before the cache
    // it measured a full re-render, because only one raster was held.
    {
        let mut samples = Vec::new();
        for _ in 0..7 {
            book.pdf_page_at(0, 600);
            book.pdf_page_at(1, 600);
            let at = Instant::now();
            std::hint::black_box(book.pdf_page_at(0, 600).map(|i| i.pixels.len()));
            samples.push(at.elapsed().as_secs_f64() * 1000.0);
        }
        report("pdf_turn_back_w600_cache_hit", samples);
    }
    // Draws at a fixed raster: shrink, enlarge, one-to-one, into 600x800.
    {
        let big = book.pdf_page_at(0, 2400).unwrap().clone();
        let small = book.pdf_page_at(0, 600).unwrap().clone();
        let mut canvas = Canvas::new(600, 800);
        let clip600 = folio_hal::Rect::full(600, 800);
        report(
            "pdf_draw_shrink_2400_to_600",
            timed(20, || {
                pdf_geom::draw(&big, (0.0, 0.0, 600.0, 800.0), clip600, &mut canvas);
                std::hint::black_box(canvas.pixels[300]);
            }),
        );
        report(
            "pdf_draw_enlarge_600_to_1800_clip600",
            timed(20, || {
                pdf_geom::draw(
                    &small,
                    (-600.0, -200.0, 1800.0, 2400.0),
                    clip600,
                    &mut canvas,
                );
                std::hint::black_box(canvas.pixels[300]);
            }),
        );
        report(
            "pdf_draw_one_to_one_600",
            timed(20, || {
                pdf_geom::draw(&small, (0.0, 0.0, 600.0, 800.0), clip600, &mut canvas);
                std::hint::black_box(canvas.pixels[300]);
            }),
        );
        // Zoom step and pan through the reader's geometry at zoom 1..3.
        let (pw, ph) = book.pdf_page_ratio(0).unwrap();
        let mut geom = PdfGeom::new();
        geom.set_page(pw, ph);
        geom.set_screen(false, Panel::None);
        geom.zoom_to(2.5, 300.0, 400.0);
        geom.sync();
        let (dest, view) = (geom.dest(), geom.view());
        let w = (dest.2.round().max(1.0) as u32).min(2400);
        let mut page = 0usize;
        let n = book.spine_len();
        report(
            "pdf_zoom25_region_render_and_draw",
            timed(7, || {
                cold(&mut book);
                let (img, place) = book.pdf_view_at(page, dest, view).unwrap();
                let img = img.clone();
                pdf_geom::draw(&img, place, view, &mut canvas);
                std::hint::black_box(canvas.pixels[300]);
                page = (page + 1) % n;
            }),
        );
        // Pan: same page and width, only the offset changes.
        book.pdf_page_at(0, w);
        let mut pans = 0;
        report(
            "pdf_pan_cached_zoom25_draw_only",
            timed(20, || {
                geom.pan_by(if pans % 2 == 0 { -24.0 } else { 24.0 }, 0.0);
                let img = book.pdf_page_at(0, w).unwrap().clone();
                pdf_geom::draw(&img, geom.dest(), view, &mut canvas);
                std::hint::black_box(canvas.pixels[300]);
                pans += 1;
            }),
        );
        // Six tap-steps across a zoomed page, each on a fresh page: whole
        // raster once plus six draws, versus one region render per step.
        let base = geom.clone();
        let mut seq_page = 0usize;
        report(
            "pdf_pan_seq6_zoom25_full_then_draws",
            timed(5, || {
                cold(&mut book);
                let img = book.pdf_page_at(seq_page % n, w).unwrap().clone();
                let mut g = base.clone();
                g.px = 0.0;
                g.py = 0.0;
                for _ in 0..6 {
                    pdf_geom::draw(&img, g.dest(), view, &mut canvas);
                    g.pan_by(-528.0, 0.0);
                }
                std::hint::black_box(canvas.pixels[300]);
                seq_page += 1;
            }),
        );
        let mut seq_page = 0usize;
        report(
            "pdf_pan_seq6_zoom25_region_each_step",
            timed(5, || {
                cold(&mut book);
                let mut g = base.clone();
                g.px = 0.0;
                g.py = 0.0;
                for _ in 0..6 {
                    let (img, place) = book.pdf_view_at(seq_page % n, g.dest(), view).unwrap();
                    let img = img.clone();
                    pdf_geom::draw(&img, place, view, &mut canvas);
                    g.pan_by(-528.0, 0.0);
                }
                std::hint::black_box(canvas.pixels[300]);
                seq_page += 1;
            }),
        );
        // Landscape at zoom 3 through the reader's view path.
        {
            let mut land = PdfGeom::new();
            land.set_page(pw, ph);
            land.set_screen(true, Panel::None);
            land.zoom_to(3.0, 400.0, 300.0);
            land.sync();
            let (ldest, lview) = (land.dest(), land.view());
            let mut canvas = Canvas::new(800, 600);
            let mut page = 0usize;
            {
                let (img, place) = book.pdf_view_at(0, ldest, lview).unwrap();
                println!(
                    "bench pdf_zoom3_landscape dest {ldest:?} view {lview:?} -> img {}x{} place {place:?}",
                    img.w, img.h
                );
            }
            report(
                "pdf_zoom3_landscape_region_render_and_draw",
                timed(7, || {
                    cold(&mut book);
                    let (img, place) = book.pdf_view_at(page, ldest, lview).unwrap();
                    let img = img.clone();
                    pdf_geom::draw(&img, place, lview, &mut canvas);
                    std::hint::black_box(canvas.pixels[300]);
                    page = (page + 1) % n;
                }),
            );
        }
    }
    drop(book);

    // -- Text: page turn (paginate + render one page) and size change. --
    for (label, width, height) in [("portrait", 600u32, 800u32), ("landscape", 800, 600)] {
        let mut book = match Book::open(&dir, "bench.txt") {
            Ok(b) => b,
            Err(e) => {
                eprintln!("folio bench: {e}");
                cleanup();
                return 1;
            }
        };
        let chapter = book.chapter(0).unwrap();
        let mut fonts = Fonts::new();
        fonts.set_contrast(folio_app::config::DEFAULT_CONTRAST);
        let mut settings = Settings {
            size_px: 26.0,
            width,
            height,
            ..Settings::default()
        };
        let starts = page_starts(&mut fonts, &settings, &chapter, &mut book.images());
        report(
            &format!("text_{label}_pages_in_chapter"),
            vec![starts.len() as f64],
        );
        let mut cache = PageCache::new();
        let mut canvas = Canvas::new(width, height);
        let mut at = 0usize;
        report(
            &format!("text_{label}_turn_paginate_and_render"),
            timed(20, || {
                let start = starts[at % starts.len()];
                let page = paginate_cached(
                    &mut fonts,
                    &settings,
                    &chapter,
                    start,
                    &mut book.images(),
                    &mut cache,
                );
                render_clipped(&mut fonts, &page, &mut canvas, 0, height as i32);
                std::hint::black_box(canvas.pixels[300]);
                at += 1;
            }),
        );
        settings.size_px = 30.0;
        report(
            &format!("text_{label}_size_change_relayout_chapter"),
            timed(7, || {
                std::hint::black_box(
                    page_starts(&mut fonts, &settings, &chapter, &mut book.images()).len(),
                );
            }),
        );
    }
    cleanup();
    0
}

fn clock_word(i: usize) -> &'static str {
    const WORDS: [&str; 41] = [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
        "juliet", "kilo", "lima", "mike", "november", "oscar", "papa", "quebec", "romeo", "sierra",
        "tango", "uniform", "victor", "whiskey", "xray", "yankee", "zulu", "one", "two", "three",
        "four", "five", "six", "seven", "eight", "nine", "ten", "north", "south", "east", "west",
        "river",
    ];
    WORDS[i % WORDS.len()]
}

fn pdf_escape_bench(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

/// Writes `bench.pdf` (12 pages, MediaBox Letter) around the given content
/// streams. `Some(code)` is an exit code on failure.
fn bench_pdf(dir: &Path, streams: &[&str]) -> Option<i32> {
    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: String = (0..streams.len())
        .map(|i| format!("{} 0 R ", 4 + i * 2))
        .collect();
    objs.push(format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", streams.len()).into_bytes());
    objs.push(b"<< /Title (Folio Bench) /Author (Folio Test) >>".to_vec());
    for (i, stream) in streams.iter().enumerate() {
        let cont = 5 + i * 2;
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                 /Resources << /Font << /F1 {} 0 R >> >> /Contents {cont} 0 R >>",
                4 + streams.len() * 2
            )
            .into_bytes(),
        );
        objs.push(
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            )
            .into_bytes(),
        );
    }
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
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
            "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    match fs::write(dir.join("bench.pdf"), out) {
        Ok(()) => None,
        Err(e) => {
            eprintln!("folio bench: {e}");
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_string_carries_version_sha_and_date() {
        let v = version_string();
        assert!(
            v.starts_with(&format!("folio {} (", env!("CARGO_PKG_VERSION"))),
            "{v}"
        );
        assert!(v.ends_with(')'), "{v}");
        assert!(v.contains(", "), "{v}");
        // build.rs always stamps both halves (sha may be "unknown" off-repo).
        assert!(!env!("FOLIO_GIT_SHA").is_empty());
        assert_eq!(env!("FOLIO_BUILD_DATE").len(), 10);
    }

    #[test]
    fn sleep_wait_is_bounded_so_a_usb_plug_in_is_seen() {
        // A tap still ends the wait at once; the bound only lets USB be polled.
        assert_eq!(poll_timeout_ms(true, false, false), 2_000);
        assert_eq!(poll_timeout_ms(true, true, true), 2_000);
        assert_eq!(poll_timeout_ms(false, false, false), 500);
        assert_eq!(
            poll_timeout_ms(false, true, false),
            300,
            "covers poll faster"
        );
        assert_eq!(poll_timeout_ms(false, true, true), 50, "text work first");
    }
}
