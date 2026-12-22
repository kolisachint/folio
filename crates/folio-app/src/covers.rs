//! Cover pictures for the Library tiles (prototype `cover()`).
//!
//! Decoding a book's cover is slow on the 800 MHz Kindle, and a damaged book
//! may hang or crash the decoder. So covers are read on ONE background thread,
//! and the UI only ever asks [`CoverStore::get`], which never waits.
//!
//! - A picture is kept in memory (the last [`MEMORY_CAP`] used) and on disk in
//!   `state/covers/`, one file per book, named by a hash of the book's path.
//! - A disk entry holds the book's size and modification time. If the book has
//!   changed since, the entry is stale and the cover is made again.
//! - Before the loader runs, a "no picture" entry is written for the book, and
//!   it is replaced on success. A book that crashes Folio while its cover is
//!   read is therefore tried once, not on every start.
//! - Nothing may be read or written under `/mnt/us` while a Mac has the drive
//!   (see [`CoverStore::set_writes_allowed`]); queued work waits for that.

use folio_layout::GrayImage;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Reads a book's cover: `(books dir, path relative to it, max width, max
/// height)`. Returns `None` when the book has no picture or cannot be read.
pub type Loader = fn(&Path, &str, u32, u32) -> Option<GrayImage>;

/// Width of a cover picture, in device pixels.
pub const COVER_W: u32 = 240;
/// Height of a cover picture, in device pixels.
pub const COVER_H: u32 = 320;

/// Pictures kept in memory. The Library shows at most a page of tiles.
const MEMORY_CAP: usize = 24;
/// Marks a cover cache file.
const MAGIC: &[u8; 8] = b"FOLIOCOV";
/// Bumped when the file layout changes. Other versions are ignored.
const VERSION: u32 = 1;
/// Longest path kept in a cache file, so a damaged file cannot ask for a huge read.
const MAX_REL_BYTES: usize = 4096;
/// How long [`CoverStore::wait`] blocks at most.
const WAIT_LIMIT: Duration = Duration::from_secs(60);
/// How often a held job checks the drive flag again.
const HOLD_POLL: Duration = Duration::from_millis(200);

/// A stable cover slot for a book with no picture, 0 to 3, so the Library
/// can show one of four drawn covers. The same book always gets the same one.
pub fn art_for(rel: &str) -> u8 {
    (fnv1a(rel.as_bytes()) % 4) as u8
}

/// 64-bit FNV-1a. Used for file names, so the value must never change between
/// Rust versions (the std hashers do not promise that).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The book file an entry was made from. Any change makes the entry stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileKey {
    size: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
}

impl FileKey {
    /// The key of the book at `path`, or `None` if it cannot be read.
    fn of(path: &Path) -> Option<FileKey> {
        let meta = fs::metadata(path).ok()?;
        let (mtime_secs, mtime_nanos) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
        Some(FileKey {
            size: meta.len(),
            mtime_secs,
            mtime_nanos,
        })
    }
}

/// One cache file: the book it is for and its picture, or `None` for "no picture".
#[derive(Debug, PartialEq, Eq)]
struct Record {
    rel: String,
    key: FileKey,
    pixels: Option<GrayImage>,
}

/// Bytes of a cache file. Layout, all little-endian: magic, version, path
/// length and path, file size, mtime seconds, mtime nanoseconds, width,
/// height, then `width * height` gray bytes (none when the height is 0).
fn encode(rel: &str, key: FileKey, pixels: Option<&GrayImage>) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + pixels.map_or(0, |p| p.pixels.len()));
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(rel.len() as u32).to_le_bytes());
    out.extend_from_slice(rel.as_bytes());
    out.extend_from_slice(&key.size.to_le_bytes());
    out.extend_from_slice(&key.mtime_secs.to_le_bytes());
    out.extend_from_slice(&key.mtime_nanos.to_le_bytes());
    let (w, h) = pixels.map_or((0, 0), |p| (p.w, p.h));
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    if let Some(p) = pixels {
        out.extend_from_slice(&p.pixels);
    }
    out
}

/// Reads a cache file made by [`encode`]. Anything that does not match the
/// layout, or a picture bigger than a cover, gives `None`.
fn decode(bytes: &[u8]) -> Option<Record> {
    let mut at = Cursor { bytes, pos: 0 };
    if at.take(MAGIC.len())? != MAGIC || at.u32()? != VERSION {
        return None;
    }
    let rel_len = at.u32()? as usize;
    if rel_len > MAX_REL_BYTES {
        return None;
    }
    let rel = String::from_utf8(at.take(rel_len)?.to_vec()).ok()?;
    let key = FileKey {
        size: at.u64()?,
        mtime_secs: at.u64()?,
        mtime_nanos: at.u32()?,
    };
    let w = at.u32()?;
    let h = at.u32()?;
    if w > COVER_W || h > COVER_H {
        return None;
    }
    let pixels = if w == 0 || h == 0 {
        None
    } else {
        let count = (w as usize) * (h as usize);
        Some(GrayImage {
            w,
            h,
            pixels: at.take(count)?.to_vec(),
        })
    };
    if at.pos != bytes.len() {
        return None;
    }
    Some(Record { rel, key, pixels })
}

/// A forward reader over bytes that never panics: each read is `None` past the end.
struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let slice = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        let b = self.take(8)?;
        Some(u64::from_le_bytes(b.try_into().ok()?))
    }
}

/// True for a picture that fits a cover and has one byte per pixel.
fn fits_cover(pic: &GrayImage) -> bool {
    pic.w > 0
        && pic.h > 0
        && pic.w <= COVER_W
        && pic.h <= COVER_H
        && pic.pixels.len() == (pic.w as usize) * (pic.h as usize)
}

/// The cache file for `rel` inside `cache_dir`.
fn entry_path(cache_dir: &Path, rel: &str) -> PathBuf {
    cache_dir.join(format!("{:016x}.cov", fnv1a(rel.as_bytes())))
}

/// Reads the cache entry for `rel`, if there is a valid one for that path.
fn read_entry(cache_dir: &Path, rel: &str) -> Option<Record> {
    read_record(&entry_path(cache_dir, rel)).filter(|r| r.rel == rel)
}

fn read_record(path: &Path) -> Option<Record> {
    decode(&fs::read(path).ok()?)
}

/// Writes `bytes` to `path` atomically: a temp file, synced, then renamed over.
fn write_atomic(cache_dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

/// Everything the worker needs, moved into its thread.
struct WorkerCtx {
    books: PathBuf,
    cache: PathBuf,
    loader: Loader,
    writes: Arc<AtomicBool>,
}

/// A finished job: the path and the picture, or `None` for no picture.
struct Done {
    rel: String,
    pixels: Option<GrayImage>,
}

/// Blocks while the drive is held by a Mac. Never reached from the UI thread.
fn hold(writes: &AtomicBool) {
    while !writes.load(Ordering::SeqCst) {
        thread::sleep(HOLD_POLL);
    }
}

/// Makes the cover for one book, writing its cache entries on the way.
fn make_cover(ctx: &WorkerCtx, rel: &str) -> Option<GrayImage> {
    hold(&ctx.writes);
    let key = FileKey::of(&ctx.books.join(rel))?;
    // Placeholder first: if the loader crashes the process, the next start
    // finds "no picture" and does not try this book again.
    hold(&ctx.writes);
    let path = entry_path(&ctx.cache, rel);
    let _ = write_atomic(&ctx.cache, &path, &encode(rel, key, None));

    let loaded = panic::catch_unwind(AssertUnwindSafe(|| {
        (ctx.loader)(&ctx.books, rel, COVER_W, COVER_H)
    }))
    .ok()
    .flatten()
    .filter(fits_cover);

    if let Some(pic) = &loaded {
        hold(&ctx.writes);
        let _ = write_atomic(&ctx.cache, &path, &encode(rel, key, Some(pic)));
    }
    loaded
}

/// The worker's loop: one job at a time, until the store is dropped.
fn run_worker(jobs: Receiver<String>, done: Sender<Done>, ctx: WorkerCtx) {
    for rel in jobs {
        let pixels = make_cover(&ctx, &rel);
        if done.send(Done { rel, pixels }).is_err() {
            break;
        }
    }
}

/// Cover pictures for the Library tiles. The UI calls [`get`](Self::get)
/// and [`poll`](Self::poll); neither waits for the worker.
pub struct CoverStore {
    cache_dir: PathBuf,
    books_dir: PathBuf,
    writes: Arc<AtomicBool>,
    memory: HashMap<String, Slot>,
    tick: u64,
    /// Paths queued or being made.
    pending: HashSet<String>,
    jobs: Option<Sender<String>>,
    done: Option<Receiver<Done>>,
    /// A new picture arrived since [`poll`](Self::poll) last said so.
    gained: bool,
}

/// A remembered cover, or "no picture", with the time it was last used.
struct Slot {
    used: u64,
    pic: Option<Arc<GrayImage>>,
}

impl CoverStore {
    /// A store that reads covers from `books_dir` with `loader` and keeps
    /// its cache files in `cache_dir` (created on the first write). The
    /// worker thread starts here. If it cannot start, covers are simply never
    /// made, and the tiles keep their drawn art.
    pub fn new(cache_dir: PathBuf, books_dir: PathBuf, loader: Loader) -> CoverStore {
        let writes = Arc::new(AtomicBool::new(true));
        let (job_tx, job_rx) = mpsc::channel::<String>();
        let (done_tx, done_rx) = mpsc::channel::<Done>();
        let ctx = WorkerCtx {
            books: books_dir.clone(),
            cache: cache_dir.clone(),
            loader,
            writes: Arc::clone(&writes),
        };
        let spawned = thread::Builder::new()
            .name("folio-covers".to_string())
            .spawn(move || run_worker(job_rx, done_tx, ctx));
        let (jobs, done) = match spawned {
            Ok(_) => (Some(job_tx), Some(done_rx)),
            Err(_) => (None, None),
        };
        CoverStore {
            cache_dir,
            books_dir,
            writes,
            memory: HashMap::new(),
            tick: 0,
            pending: HashSet::new(),
            jobs,
            done,
            gained: false,
        }
    }

    /// The cover of `rel` (a path relative to `books/`), if it is known.
    ///
    /// From memory first, then the disk cache. If neither has a current
    /// entry, the book is queued for the worker and `None` is returned; a
    /// later [`poll`](Self::poll) reports when it is ready. A book with no
    /// picture gives `None` without being queued again.
    pub fn get(&mut self, rel: &str) -> Option<Arc<GrayImage>> {
        self.tick += 1;
        let now = self.tick;
        if let Some(slot) = self.memory.get_mut(rel) {
            slot.used = now;
            return slot.pic.clone();
        }
        if self.pending.contains(rel) || !self.writes_allowed() {
            return None;
        }
        let key = FileKey::of(&self.books_dir.join(rel))?;
        if let Some(record) = read_entry(&self.cache_dir, rel) {
            if record.key == key {
                let pic = record.pixels.map(Arc::new);
                self.remember(rel, pic.clone());
                return pic;
            }
        }
        if let Some(jobs) = &self.jobs {
            if jobs.send(rel.to_string()).is_ok() {
                self.pending.insert(rel.to_string());
            }
        }
        None
    }

    /// Collects finished work without waiting. Returns true once, when work
    /// gave new pictures and the queue is empty, so the app redraws once.
    pub fn poll(&mut self) -> bool {
        while let Some(msg) = self.done.as_ref().map(Receiver::try_recv) {
            match msg {
                Ok(done) => self.finish(done),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker_gone();
                    break;
                }
            }
        }
        self.ready()
    }

    /// True while work is queued or being made.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Blocks until the queue is empty, for screenshots and tests. Returns at
    /// once while the drive is held, and after [`WAIT_LIMIT`] at most.
    pub fn wait(&mut self) {
        let deadline = Instant::now() + WAIT_LIMIT;
        while !self.pending.is_empty() && self.writes_allowed() && Instant::now() < deadline {
            let msg = match self.done.as_ref() {
                Some(rx) => rx.recv_timeout(Duration::from_millis(50)),
                None => break,
            };
            match msg {
                Ok(done) => self.finish(done),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.worker_gone();
                    break;
                }
            }
        }
    }

    /// Allows or holds all reads and writes under `/mnt/us`. While false,
    /// nothing new is queued and the worker waits before its next read or write.
    /// A read already running when this turns false is not stopped.
    pub fn set_writes_allowed(&mut self, allowed: bool) {
        self.writes.store(allowed, Ordering::SeqCst);
    }

    /// Forgets covers of books that are no longer in `present` (paths
    /// relative to `books/`): memory entries, and cache files that are for
    /// another book or unreadable. Does nothing to the disk while held.
    pub fn forget_missing(&mut self, present: &[String]) {
        let keep: HashSet<&str> = present.iter().map(String::as_str).collect();
        self.memory.retain(|rel, _| keep.contains(rel.as_str()));
        if !self.writes_allowed() {
            return;
        }
        let Ok(dir) = fs::read_dir(&self.cache_dir) else {
            return;
        };
        for entry in dir.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "cov") {
                continue;
            }
            let keep_file = read_record(&path).is_some_and(|r| keep.contains(r.rel.as_str()));
            if !keep_file {
                let _ = fs::remove_file(&path);
            }
        }
    }

    fn writes_allowed(&self) -> bool {
        self.writes.load(Ordering::SeqCst)
    }

    /// Stores a finished job's picture in memory and clears it from the queue.
    fn finish(&mut self, done: Done) {
        self.pending.remove(&done.rel);
        if done.pixels.is_some() {
            self.gained = true;
        }
        let pic = done.pixels.map(Arc::new);
        self.remember(&done.rel, pic);
    }

    /// The worker has stopped. Nothing is queued any more, and covers keep
    /// showing their drawn art.
    fn worker_gone(&mut self) {
        self.pending.clear();
        self.jobs = None;
        self.done = None;
    }

    /// True once when pictures came in and nothing is left queued.
    fn ready(&mut self) -> bool {
        if self.gained && self.pending.is_empty() {
            self.gained = false;
            true
        } else {
            false
        }
    }

    /// Keeps `pic` in memory, dropping the least recently used covers over the cap.
    fn remember(&mut self, rel: &str, pic: Option<Arc<GrayImage>>) {
        self.tick += 1;
        let used = self.tick;
        self.memory.insert(rel.to_string(), Slot { used, pic });
        while self.memory.len() > MEMORY_CAP {
            let oldest = self
                .memory
                .iter()
                .min_by_key(|(_, slot)| slot.used)
                .map(|(rel, _)| rel.clone());
            match oldest {
                Some(rel) => {
                    self.memory.remove(&rel);
                }
                None => break,
            }
        }
    }

    #[cfg(test)]
    fn memory_len(&self) -> usize {
        self.memory.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::SystemTime;

    /// A 2 x 2 picture with four different greys.
    fn small_pic() -> GrayImage {
        GrayImage {
            w: 2,
            h: 2,
            pixels: vec![0, 85, 170, 255],
        }
    }

    fn picture_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        Some(small_pic())
    }

    fn no_picture_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        None
    }

    fn crashing_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        panic!("the decoder fell over on this book");
    }

    fn oversized_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        Some(GrayImage {
            w: COVER_W + 1,
            h: 1,
            pixels: vec![0; (COVER_W + 1) as usize],
        })
    }

    fn sleeping_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        thread::sleep(Duration::from_secs(3));
        None
    }

    // One counter per test, so tests running in parallel do not count each other.
    static COUNT_NO_PICTURE: AtomicUsize = AtomicUsize::new(0);
    static COUNT_CRASH: AtomicUsize = AtomicUsize::new(0);
    static COUNT_CHANGED: AtomicUsize = AtomicUsize::new(0);

    fn count_no_picture(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_NO_PICTURE.fetch_add(1, Ordering::SeqCst);
        Some(small_pic())
    }

    fn count_crash(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_CRASH.fetch_add(1, Ordering::SeqCst);
        Some(small_pic())
    }

    fn count_changed(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_CHANGED.fetch_add(1, Ordering::SeqCst);
        Some(small_pic())
    }

    /// A temp folder with `books/` and `state/covers/` and the given book files.
    fn setup(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path().join("books");
        let cache = dir.path().join("state").join("covers");
        for (rel, body) in files {
            let p = books.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        (dir, books, cache)
    }

    fn store(books: &Path, cache: &Path, loader: Loader) -> CoverStore {
        CoverStore::new(cache.to_path_buf(), books.to_path_buf(), loader)
    }

    /// Asks for `rel` and waits for the worker. Returns the picture, if any.
    fn fetch(s: &mut CoverStore, rel: &str) -> Option<Arc<GrayImage>> {
        let first = s.get(rel);
        if first.is_some() {
            return first;
        }
        s.wait();
        s.poll();
        s.get(rel)
    }

    #[test]
    fn fnv1a_matches_the_published_values() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn art_for_is_stable_and_in_range() {
        for rel in ["a.epub", "Fiction/b.md", "हिंदी", ""] {
            let a = art_for(rel);
            assert!(a <= 3);
            assert_eq!(a, art_for(rel));
        }
    }

    #[test]
    fn a_cover_is_queued_then_ready_after_wait() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        let mut s = store(&books, &cache, picture_loader);
        assert!(s.get("a.epub").is_none(), "queued, not ready yet");
        assert!(s.busy());
        s.wait();
        assert!(!s.busy());
        let pic = s.get("a.epub").expect("picture after the worker ran");
        assert_eq!((pic.w, pic.h), (2, 2));
        assert_eq!(pic.pixels, vec![0, 85, 170, 255]);
    }

    #[test]
    fn poll_says_yes_once_when_new_pictures_arrive() {
        let (_d, books, cache) = setup(&[("a.epub", "x"), ("b.epub", "yy")]);
        let mut s = store(&books, &cache, picture_loader);
        s.get("a.epub");
        s.get("b.epub");
        let mut seen = 0;
        let start = Instant::now();
        while s.busy() && start.elapsed() < Duration::from_secs(10) {
            if s.poll() {
                seen += 1;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(seen, 1, "one redraw for the batch");
        assert!(!s.poll(), "and no more after that");
    }

    #[test]
    fn a_finished_picture_is_written_to_disk_and_reused_by_a_new_store() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        {
            let mut s = store(&books, &cache, picture_loader);
            assert!(fetch(&mut s, "a.epub").is_some());
        }
        // A new store with a loader that would crash still shows the picture.
        let mut again = store(&books, &cache, crashing_loader);
        let pic = again.get("a.epub").expect("from the disk cache");
        assert_eq!(pic.pixels, vec![0, 85, 170, 255]);
        assert!(!again.busy(), "nothing was queued");
    }

    #[test]
    fn no_leftover_temp_files_after_writing() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        let mut s = store(&books, &cache, picture_loader);
        fetch(&mut s, "a.epub");
        let names: Vec<String> = fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].ends_with(".cov"), "{names:?}");
    }

    #[test]
    fn a_book_with_no_picture_is_not_tried_again() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        let mut s = store(&books, &cache, no_picture_loader);
        assert!(fetch(&mut s, "a.epub").is_none());
        let mut later = store(&books, &cache, count_no_picture);
        assert!(later.get("a.epub").is_none());
        assert!(!later.busy(), "the no-picture entry is final");
        later.wait();
        assert_eq!(COUNT_NO_PICTURE.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_book_that_crashes_the_loader_is_tried_only_once() {
        let (_d, books, cache) = setup(&[("crash.epub", "bad")]);
        let mut s = store(&books, &cache, crashing_loader);
        assert!(fetch(&mut s, "crash.epub").is_none());
        // Next start: the placeholder is on disk, so the loader never runs again.
        let mut next_start = store(&books, &cache, count_crash);
        assert!(next_start.get("crash.epub").is_none());
        assert!(!next_start.busy());
        next_start.wait();
        assert_eq!(COUNT_CRASH.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_oversized_picture_is_refused_as_no_picture() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        let mut s = store(&books, &cache, oversized_loader);
        assert!(fetch(&mut s, "a.epub").is_none());
    }

    #[test]
    fn a_changed_book_makes_its_cache_entry_stale() {
        let (_d, books, cache) = setup(&[("a.epub", "short")]);
        {
            let mut s = store(&books, &cache, picture_loader);
            assert!(fetch(&mut s, "a.epub").is_some());
        }
        fs::write(books.join("a.epub"), "a much longer body than before").unwrap();
        let mut s = store(&books, &cache, count_changed);
        assert!(s.get("a.epub").is_none(), "stale, so queued again");
        s.wait();
        assert_eq!(COUNT_CHANGED.load(Ordering::SeqCst), 1);
        assert!(s.get("a.epub").is_some());
    }

    #[test]
    fn a_dead_or_slow_worker_never_blocks_the_ui() {
        let (_d, books, cache) = setup(&[("slow.epub", "x")]);
        let mut s = store(&books, &cache, sleeping_loader);
        let start = Instant::now();
        assert!(s.get("slow.epub").is_none());
        assert!(!s.poll());
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn held_drive_means_no_reads_writes_or_queueing() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        let mut s = store(&books, &cache, picture_loader);
        s.set_writes_allowed(false);
        assert!(s.get("a.epub").is_none());
        assert!(!s.busy(), "nothing queued while held");
        s.wait();
        assert!(!cache.exists(), "no write while held");
        s.set_writes_allowed(true);
        assert!(fetch(&mut s, "a.epub").is_some());
    }

    #[test]
    fn memory_is_capped_and_evicted_covers_come_back_from_disk() {
        let names: Vec<String> = (0..30).map(|i| format!("book {i}.epub")).collect();
        let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "x")).collect();
        let (_d, books, cache) = setup(&files);
        let mut s = store(&books, &cache, picture_loader);
        for n in &names {
            s.get(n);
        }
        s.wait();
        s.poll();
        assert!(s.memory_len() <= MEMORY_CAP, "{}", s.memory_len());
        assert!(
            s.get(&names[0]).is_some(),
            "the first book is still on disk"
        );
    }

    #[test]
    fn forget_missing_removes_cache_files_of_other_books() {
        let (_d, books, cache) = setup(&[("a.epub", "x"), ("b.epub", "yy")]);
        let mut s = store(&books, &cache, picture_loader);
        fetch(&mut s, "a.epub");
        fetch(&mut s, "b.epub");
        s.forget_missing(&["a.epub".to_string()]);
        let count = fs::read_dir(&cache).unwrap().count();
        assert_eq!(count, 1);
        assert!(s.get("a.epub").is_some());
    }

    #[test]
    fn entries_round_trip_and_bad_bytes_are_refused() {
        let key = FileKey {
            size: 9,
            mtime_secs: 1_700_000_000,
            mtime_nanos: 5,
        };
        let pic = small_pic();
        let bytes = encode("Fiction/Dune.epub", key, Some(&pic));
        let back = decode(&bytes).expect("decodes");
        assert_eq!(back.rel, "Fiction/Dune.epub");
        assert_eq!(back.key, key);
        assert_eq!(back.pixels, Some(pic));

        let none = decode(&encode("a.md", key, None)).expect("decodes");
        assert!(none.pixels.is_none());

        assert!(decode(&bytes[..bytes.len() - 1]).is_none(), "truncated");
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode(&extra).is_none(), "trailing bytes");
        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(decode(&wrong_magic).is_none());
        assert!(decode(b"").is_none());
    }

    #[test]
    fn file_key_reads_size_and_time() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        fs::write(&p, "abc").unwrap();
        let key = FileKey::of(&p).unwrap();
        assert_eq!(key.size, 3);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(key.mtime_secs <= now && key.mtime_secs + 3600 > now);
        assert!(FileKey::of(&dir.path().join("missing")).is_none());
    }
}
