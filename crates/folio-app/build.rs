//! Build-time version stamping for the `folio` binary.
//!
//! Emits two env vars the binary reads with `env!`:
//!
//! - `FOLIO_GIT_SHA`: short git sha of HEAD, with a `+dirty` suffix when the
//!   tree has uncommitted changes, or `unknown` when git is absent, fails, or
//!   this is not a checkout (e.g. a source tarball from crates.io — this crate
//!   is `publish = false`, but the fallback keeps the build working).
//! - `FOLIO_BUILD_DATE`: the build date in UTC, `YYYY-MM-DD`.
//!
//! Cargo reruns this script when `.git/HEAD`, `packed-refs`, the index or
//! anything under the git dir's `refs/` changes, so the sha and the `+dirty`
//! suffix in `--version` track HEAD and the staged changes (`git add`,
//! `git rm`). In a linked worktree `.git` is a file pointing at the real git
//! dir, so the paths are resolved with `git rev-parse --git-dir` rather than
//! guessed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    // Rerun when HEAD moves. Prefer the resolved git dir (worktrees); fall
    // back to <repo>/.git so a git-less build still rebuilds if a checkout
    // appears later.
    let git_dir = git(&manifest_dir, &["rev-parse", "--git-dir"])
        .map(|out| absolutize(&manifest_dir, Path::new(out.trim())));
    let watch_root = git_dir.unwrap_or_else(|| manifest_dir.join("../..").join(".git"));
    for rel in ["HEAD", "packed-refs", "index"] {
        println!("cargo:rerun-if-changed={}", watch_root.join(rel).display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        watch_root.join("refs").display()
    );

    let sha = git_sha(&manifest_dir);
    println!("cargo:rustc-env=FOLIO_GIT_SHA={sha}");
    println!("cargo:rustc-env=FOLIO_BUILD_DATE={}", build_date());
}

/// `folio <short sha>[+dirty]`, or `unknown` with no usable git.
fn format_git_sha(short: Option<String>, dirty: bool) -> String {
    match short {
        None => "unknown".to_string(),
        Some(sha) if dirty => format!("{sha}+dirty"),
        Some(sha) => sha,
    }
}

fn git_sha(dir: &Path) -> String {
    let short = git(dir, &["rev-parse", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let dirty = git(dir, &["status", "--porcelain"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    format_git_sha(short, dirty)
}

/// Run git in `dir`; `None` when git is missing or exits non-zero.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

fn absolutize(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn build_date() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 → (year, month, day). Howard Hinnant's
/// `civil_from_days` algorithm; avoids a date crate for one date string.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha_formatting() {
        assert_eq!(format_git_sha(None, false), "unknown");
        assert_eq!(format_git_sha(None, true), "unknown");
        assert_eq!(format_git_sha(Some("241cb75".into()), false), "241cb75");
        assert_eq!(
            format_git_sha(Some("241cb75".into()), true),
            "241cb75+dirty"
        );
    }

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(10_957), (2000, 1, 1));
        // 2024-02-29 (leap day), unix 1709164800 / 86400.
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(19_783), (2024, 3, 1));
    }

    #[test]
    fn build_date_shape() {
        let d = build_date();
        assert_eq!(d.len(), 10, "{d}");
        assert_eq!(&d[4..5], "-");
        assert_eq!(&d[7..8], "-");
    }
}
