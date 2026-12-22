//! Folio app logic: pure modules with no device or HTTP code.
//!
//! - `config`: `config.toml` parsing (§7.3)
//! - `naming`: file-name rules and sanitizing (§7.8)
//! - `keyboard`: what the New folder keys do to the typed name
//! - `covers`: cover pictures for the Library tiles, read on one background thread
//! - `clock`: the local time for the status line
//! - `pagecount`: whole-book page counts for EPUB, cached per font size
//! - `library`: `state/library.json`, scan and sort (§7.8)
//! - `zipcheck`: safe extraction of `.zip` uploads (§7.8)
//! - `storage`: paths, free space and deletion (§7.8)
//! - `scene`: what the v6 views draw and which touches they take
//! - `zones`: touch zones for each screen (§7.7)

pub mod app;
pub mod book;
pub mod clock;
pub mod config;
pub mod covers;
pub mod icons;
pub mod keyboard;
pub mod kit;
pub mod library;
pub mod limits;
pub mod naming;
pub mod pagecount;
pub mod pdf_geom;
pub mod pdf_view;
pub mod place;
pub mod resume;
pub mod scene;
pub mod shots;
pub mod storage;
pub mod ui;
pub mod upload;
pub mod views;
pub mod zipcheck;
pub mod zones;
