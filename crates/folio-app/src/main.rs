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
    // Logged by `start` after its first USB poll, so the line is held (not
    // written to log.txt) while the Mac has the drive.
    app.set_version_line(version_string());
    install_stop_signals();
    let code = match app.start() {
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
            // A panic is logged by the panic hook. Catch it here so the app
            // still saves and turns Wi-Fi off before the process ends.
            std::panic::catch_unwind(AssertUnwindSafe(|| {
                run_loop(&mut app, &mut input, powerd.as_ref())
            }))
            .unwrap_or(1)
        }
    };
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

/// Input wait while soft-asleep. A tap still ends it at once. The wait is
/// bounded so the loop can see the USB cable (DESIGN §7.9): a plug-in wakes
/// the device within this time. Nothing is redrawn on each wait.
#[cfg(any(target_os = "linux", test))]
const SLEEP_POLL_MS: u32 = 2_000;

/// How long the input wait may block: the sleep wait is bounded so USB is seen,
/// and it is shorter while covers are being made.
#[cfg(any(target_os = "linux", test))]
fn poll_timeout_ms(asleep: bool, covers_busy: bool) -> u32 {
    if asleep {
        SLEEP_POLL_MS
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
        let timeout = Some(poll_timeout_ms(app.is_sleeping(), app.covers_busy()));
        match input.next_event(timeout) {
            Ok(Some(g)) => {
                if app.on_gesture(g) == Outcome::Exit {
                    return 0;
                }
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("folio run: input: {e}");
                return 1;
            }
        }
        app.on_tick();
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
        assert_eq!(poll_timeout_ms(true, false), 2_000);
        assert_eq!(poll_timeout_ms(true, true), 2_000);
        assert_eq!(poll_timeout_ms(false, false), 500);
        assert_eq!(poll_timeout_ms(false, true), 300, "covers poll faster");
    }
}
