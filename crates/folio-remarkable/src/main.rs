//! `folio-remarkable` binary.
//!
//! Normal mode is driven by the shell through `FOLIO_SOCKET`,
//! `FOLIO_FRAME` and `FOLIO_ROOT` (see `remarkable/docs/ARCHITECTURE.md`).
//!
//! Hidden mode: `--screens-out DIR` writes the library and reader
//! screens as PGM/PNG into `DIR` at the real panel size, for a person
//! to look at. `FOLIO_ROOT` selects the library (default
//! `/home/root/folio`).

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::env::var("FOLIO_ROOT")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/root/folio"));

    let mut screens_out: Option<PathBuf> = None;
    let mut check_out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--screens-out" {
            i += 1;
            match args.get(i) {
                Some(v) => screens_out = Some(PathBuf::from(v)),
                None => {
                    eprintln!("folio-remarkable: --screens-out needs a directory");
                    return ExitCode::from(2);
                }
            }
        } else if let Some(v) = a.strip_prefix("--screens-out=") {
            screens_out = Some(PathBuf::from(v));
        } else if let Some(v) = a.strip_prefix("--check-books=") {
            check_out = Some(PathBuf::from(v));
        } else if a == "--help" || a == "-h" {
            println!(
                "folio-remarkable: normally started by folio-shell with \
                 FOLIO_SOCKET, FOLIO_FRAME and FOLIO_ROOT set.\n\
                 --screens-out DIR  write sample screens (PNG) to DIR\n\
                 --check-books=DIR  open every book, report failures, small pages to DIR"
            );
            return ExitCode::SUCCESS;
        } else {
            eprintln!("folio-remarkable: unknown argument {a:?} (normal mode needs no arguments)");
            return ExitCode::from(2);
        }
        i += 1;
    }

    let code = match (screens_out, check_out) {
        (Some(out), _) => folio_remarkable::app::run_screens(&root, &out),
        (None, Some(out)) => folio_remarkable::app::run_check(&root, &out),
        (None, None) => folio_remarkable::app::run_real(),
    };
    ExitCode::from(code.clamp(0, 255) as u8)
}
