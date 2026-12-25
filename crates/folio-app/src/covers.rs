//! Cover pictures for the Library tiles (prototype `cover()`).
//!
//! Decoding a book's cover is slow on the 800 MHz Kindle, and a damaged book
//! may hang or crash the decoder. So covers are read on ONE background thread,
//! and the UI only ever asks [`CoverStore::get`], which never waits.
//!
//! - A picture is kept in memory (the last [`MEMORY_CAP`] used) and on disk in
//!   `state/covers/`, one file per book, named by a hash of the book's path.
//! - A disk entry holds the book's size and modification time. If the book has
//!   changed since, the entry is stale and the cover is made again. A scan
//!   ([`CoverStore::forget_missing`]) also drops the memory entries of changed
//!   books, so the tiles show the new cover.
//! - An entry is one of three states: an attempt in progress (written before
//!   the loader runs), "no picture" (the loader returned none), or a picture.
//!   An attempt that never finished, because Folio exited or died during it,
//!   is tried once more on the next start. After that it is "no picture", so a
//!   file that kills the process does not do so on every start.
//! - Nothing may be read or written under `/mnt/us` while a Mac has the drive
//!   (see [`CoverStore::set_writes_allowed`]); queued work waits for that.

use folio_layout::GrayImage;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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
/// Bumped when the file layout changes. Other versions are ignored, so their
/// covers are made again once.
const VERSION: u32 = 2;
/// Longest path kept in a cache file, so a damaged file cannot ask for a huge read.
const MAX_REL_BYTES: usize = 4096;
/// Attempts at one cover while the process may die during it. The second
/// unfinished attempt is final: the book shows its drawn art.
const MAX_ATTEMPTS: u8 = 2;
/// How long [`CoverStore::wait`] blocks at most.
const WAIT_LIMIT: Duration = Duration::from_secs(60);
/// How often a held write checks the drive flag again.
const HOLD_POLL: Duration = Duration::from_millis(200);
/// Least time between two redraws asked for by new covers. A new cover also
/// waits at most this long for the rest of its page.
const REDRAW_GAP: Duration = Duration::from_secs(3);
/// How long one book may take before the worker is given up on (a hung decoder).
const GIVE_UP: Duration = Duration::from_secs(60);
/// Workers replaced after a hang in one session. After the next hang no
/// worker is started again: the store makes no more covers until the
/// session ends, so hung decoders cannot pile up threads (also while asleep).
const MAX_REPLACEMENTS: u32 = 3;

/// The times that govern redraws and the worker. Tests shorten them.
#[derive(Debug, Clone, Copy)]
struct Timing {
    redraw_gap: Duration,
    give_up: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            redraw_gap: REDRAW_GAP,
            give_up: GIVE_UP,
        }
    }
}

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

/// The state a cache file records for its book.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Body {
    /// An attempt has started: attempt `n` (1 or [`MAX_ATTEMPTS`]). It stays
    /// on disk if the process ends before the loader returns.
    Attempt(u8),
    /// The loader returned: a picture, or `None` for "no picture".
    Made(Option<GrayImage>),
}

/// One cache file: the book it is for, the file it was made from, and its state.
#[derive(Debug, PartialEq, Eq)]
struct Record {
    rel: String,
    key: FileKey,
    body: Body,
}

const TAG_ATTEMPT: u8 = 0;
const TAG_NO_PICTURE: u8 = 1;
const TAG_PICTURE: u8 = 2;

/// Bytes of a cache file. Layout, all little-endian: magic, version, path
/// length and path, file size, mtime seconds, mtime nanoseconds, a state tag,
/// then the state: for an attempt its number (one byte); for a picture its
/// width and height (u32 each) and `width * height` gray bytes.
fn encode(rel: &str, key: FileKey, body: &Body) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(rel.len() as u32).to_le_bytes());
    out.extend_from_slice(rel.as_bytes());
    out.extend_from_slice(&key.size.to_le_bytes());
    out.extend_from_slice(&key.mtime_secs.to_le_bytes());
    out.extend_from_slice(&key.mtime_nanos.to_le_bytes());
    match body {
        Body::Attempt(n) => {
            out.push(TAG_ATTEMPT);
            out.push(*n);
        }
        Body::Made(None) => out.push(TAG_NO_PICTURE),
        Body::Made(Some(p)) => {
            out.reserve(p.pixels.len());
            out.push(TAG_PICTURE);
            out.extend_from_slice(&p.w.to_le_bytes());
            out.extend_from_slice(&p.h.to_le_bytes());
            out.extend_from_slice(&p.pixels);
        }
    }
    out
}

/// Reads a cache file made by [`encode`]. Anything that does not match the
/// layout, an attempt number of 0, or a picture bigger than a cover gives `None`.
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
    let body = match at.byte()? {
        TAG_ATTEMPT => match at.byte()? {
            0 => return None,
            n => Body::Attempt(n),
        },
        TAG_NO_PICTURE => Body::Made(None),
        TAG_PICTURE => {
            let w = at.u32()?;
            let h = at.u32()?;
            if w == 0 || h == 0 || w > COVER_W || h > COVER_H {
                return None;
            }
            let count = (w as usize) * (h as usize);
            Body::Made(Some(GrayImage {
                w,
                h,
                pixels: at.take(count)?.to_vec(),
            }))
        }
        _ => return None,
    };
    if at.pos != bytes.len() {
        return None;
    }
    Some(Record { rel, key, body })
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

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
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

/// The book a cache file is for, read from the start of the file only. A
/// scan looks at every cache file, so it must not decode the pictures.
fn read_rel(path: &Path) -> Option<String> {
    let head_len = MAGIC.len() + 4 + 4 + MAX_REL_BYTES;
    let mut head = Vec::with_capacity(head_len);
    fs::File::open(path)
        .ok()?
        .take(head_len as u64)
        .read_to_end(&mut head)
        .ok()?;
    let mut at = Cursor {
        bytes: &head,
        pos: 0,
    };
    if at.take(MAGIC.len())? != MAGIC || at.u32()? != VERSION {
        return None;
    }
    let rel_len = at.u32()? as usize;
    if rel_len > MAX_REL_BYTES {
        return None;
    }
    String::from_utf8(at.take(rel_len)?.to_vec()).ok()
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

/// Locks the drive gate. A poisoned lock still holds its flag, so it is used anyway.
fn lock(gate: &Mutex<bool>) -> MutexGuard<'_, bool> {
    gate.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes `bytes` once writes are allowed. The gate is held from the check to
/// the end of the write, so [`CoverStore::set_writes_allowed`] (false) cannot
/// return while a write is under way. The wait between checks holds nothing.
fn write_when_allowed(
    gate: &Mutex<bool>,
    cache_dir: &Path,
    path: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    loop {
        {
            let allowed = lock(gate);
            if *allowed {
                return write_atomic(cache_dir, path, bytes);
            }
        }
        thread::sleep(HOLD_POLL);
    }
}

/// Everything the worker needs, moved into its thread.
struct WorkerCtx {
    books: PathBuf,
    cache: PathBuf,
    loader: Loader,
    writes: Arc<Mutex<bool>>,
}

/// What the worker stored for a book it finished: the file key the picture
/// was made from, and the picture (`None` for "no picture").
struct Made {
    key: FileKey,
    pixels: Option<GrayImage>,
}

/// A finished job. `made` is `None` when nothing was stored (the book could
/// not be read now), so the book is asked for again on a later draw.
struct Done {
    rel: String,
    made: Option<Made>,
}

/// Makes the cover for one book, writing its cache entries on the way.
fn make_cover(ctx: &WorkerCtx, rel: &str) -> Option<Made> {
    let path = ctx.books.join(rel);
    let key = FileKey::of(&path)?;
    // A book that cannot be opened now is not stored as "no picture": it is
    // not the book's fault, so a later draw tries it again.
    fs::File::open(&path).ok()?;
    let attempt = match read_entry(&ctx.cache, rel) {
        Some(Record {
            key: stored,
            body: Body::Attempt(n),
            ..
        }) if stored == key => n.saturating_add(1),
        _ => 1,
    };
    if attempt > MAX_ATTEMPTS {
        return None;
    }
    // The attempt is recorded before the loader runs. If Folio exits while the
    // loader runs, the record stays and the next start counts this attempt.
    let entry = entry_path(&ctx.cache, rel);
    write_when_allowed(
        &ctx.writes,
        &ctx.cache,
        &entry,
        &encode(rel, key, &Body::Attempt(attempt)),
    )
    .ok()?;

    let pixels = panic::catch_unwind(AssertUnwindSafe(|| {
        (ctx.loader)(&ctx.books, rel, COVER_W, COVER_H)
    }))
    .ok()
    .flatten()
    .filter(fits_cover);

    // The loader has returned, so the result (picture or none) replaces the attempt.
    let body = Body::Made(pixels.clone());
    let _ = write_when_allowed(&ctx.writes, &ctx.cache, &entry, &encode(rel, key, &body));
    Some(Made { key, pixels })
}

/// The worker's loop: one job at a time, until the store is dropped or
/// replaced.
fn run_worker(jobs: Receiver<String>, done: Sender<Done>, ctx: WorkerCtx) {
    for rel in jobs {
        let made = make_cover(&ctx, &rel);
        if done.send(Done { rel, made }).is_err() {
            break;
        }
    }
}

/// Cover pictures for the Library tiles. The UI calls [`get`](Self::get)
/// and [`poll`](Self::poll); neither waits for the worker.
pub struct CoverStore {
    cache_dir: PathBuf,
    books_dir: PathBuf,
    loader: Loader,
    /// True while writes under `/mnt/us` are allowed. Held by each write.
    writes: Arc<Mutex<bool>>,
    memory: HashMap<String, Slot>,
    tick: u64,
    /// Books waiting for the worker, in the order they were asked for.
    queue: VecDeque<String>,
    /// Books queued or being made.
    pending: HashSet<String>,
    /// The book the worker is making, and when it started.
    in_flight: Option<(String, Instant)>,
    /// Books the current Library page asked for (see [`begin_page`](Self::begin_page)).
    on_page: HashSet<String>,
    jobs: Option<Sender<String>>,
    done: Option<Receiver<Done>>,
    /// When the first new picture came in and no redraw has been asked for since.
    gained_at: Option<Instant>,
    /// When the last redraw was asked for.
    last_redraw: Option<Instant>,
    /// Workers started again after a hang (at most [`MAX_REPLACEMENTS`]).
    replacements: u32,
    /// Set when the store retires, until [`take_retired_notice`](Self::take_retired_notice).
    retired_news: bool,
    timing: Timing,
}

/// A remembered cover, or "no picture", with the file it was made from and the
/// time it was last used.
struct Slot {
    used: u64,
    key: FileKey,
    pic: Option<Arc<GrayImage>>,
    /// Set when the worker was given up on this book. The next scan drops
    /// such a slot, so the book is tried again.
    gave_up: bool,
}

impl CoverStore {
    /// A store that reads covers from `books_dir` with `loader` and keeps
    /// its cache files in `cache_dir` (created on the first write). The
    /// worker thread starts here. If it cannot start, covers are simply never
    /// made, and the tiles keep their drawn art.
    pub fn new(cache_dir: PathBuf, books_dir: PathBuf, loader: Loader) -> CoverStore {
        let mut store = CoverStore {
            cache_dir,
            books_dir,
            loader,
            writes: Arc::new(Mutex::new(true)),
            memory: HashMap::new(),
            tick: 0,
            queue: VecDeque::new(),
            pending: HashSet::new(),
            in_flight: None,
            on_page: HashSet::new(),
            jobs: None,
            done: None,
            gained_at: None,
            last_redraw: None,
            replacements: 0,
            retired_news: false,
            timing: Timing::default(),
        };
        store.start_worker();
        store
    }

    /// Starts a new draw of the Library page. Covers asked for from now on
    /// are the page's: when the worker is free it takes those before any
    /// others, and a redraw waits for all of them.
    pub fn begin_page(&mut self) {
        self.on_page.clear();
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
        self.collect();
        self.expire();
        if !self.on_page.contains(rel) {
            self.on_page.insert(rel.to_string());
        }
        if let Some(slot) = self.memory.get_mut(rel) {
            slot.used = now;
            return slot.pic.clone();
        }
        if self.pending.contains(rel) || !self.writes_allowed() {
            return None;
        }
        let key = FileKey::of(&self.books_dir.join(rel))?;
        match read_entry(&self.cache_dir, rel) {
            Some(Record {
                key: stored, body, ..
            }) if stored == key => match body {
                Body::Made(pic) => {
                    let pic = pic.map(Arc::new);
                    self.remember(rel, key, pic.clone());
                    return pic;
                }
                Body::Attempt(n) if n >= MAX_ATTEMPTS => {
                    self.remember(rel, key, None);
                    return None;
                }
                Body::Attempt(_) => {}
            },
            _ => {}
        }
        self.enqueue(rel);
        None
    }

    /// Collects finished work without waiting. Returns true once when new
    /// pictures are ready to show: when all covers of the page are there, or
    /// [`REDRAW_GAP`] after the first new one, and at least a gap after the
    /// last redraw.
    pub fn poll(&mut self) -> bool {
        self.collect();
        self.expire();
        self.pump();
        self.redraw_due()
    }

    /// True once after the store has stopped making covers for the session
    /// (see [`MAX_REPLACEMENTS`]), so the caller can log it once.
    pub fn take_retired_notice(&mut self) -> bool {
        std::mem::take(&mut self.retired_news)
    }

    /// True while work is queued or being made, or a redraw is still owed.
    /// Nothing counts while the drive is held, and a book that has taken
    /// longer than the give-up time does not count.
    pub fn busy(&self) -> bool {
        if self.gained_at.is_some() {
            return true;
        }
        if !self.writes_allowed() {
            return false;
        }
        let working = self
            .in_flight
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() < self.timing.give_up);
        working || !self.queue.is_empty()
    }

    /// Blocks until the queue is empty, for screenshots and tests. Returns at
    /// once while the drive is held, and after [`WAIT_LIMIT`] at most.
    pub fn wait(&mut self) {
        let deadline = Instant::now() + WAIT_LIMIT;
        while self.writes_allowed()
            && Instant::now() < deadline
            && (self.in_flight.is_some() || !self.queue.is_empty())
        {
            self.expire();
            self.pump();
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
    /// Returns only when no write is under way. A read already running when
    /// this turns false is not stopped.
    pub fn set_writes_allowed(&mut self, allowed: bool) {
        *lock(&self.writes) = allowed;
        if allowed {
            // Time spent with the drive held does not count against a book.
            if let Some((_, since)) = self.in_flight.as_mut() {
                *since = Instant::now();
            }
        }
    }

    /// Syncs the store with a scan: `present` is every book now in the
    /// library (paths relative to `books/`). Memory entries of books that are
    /// gone, or whose file has changed, are dropped. Cache files that are not
    /// for a present book, or cannot be read, are deleted from `state/covers/`
    /// (nothing else is touched). Does nothing to the disk while held.
    pub fn forget_missing(&mut self, present: &[String]) {
        let keep: HashSet<&str> = present.iter().map(String::as_str).collect();
        let books = &self.books_dir;
        self.memory.retain(|rel, slot| {
            keep.contains(rel.as_str())
                && !slot.gave_up
                && FileKey::of(&books.join(rel)) == Some(slot.key)
        });
        // The gate is held while files are removed, as for a write.
        let allowed = lock(&self.writes);
        if !*allowed {
            return;
        }
        let Ok(dir) = fs::read_dir(&self.cache_dir) else {
            return;
        };
        for entry in dir.flatten() {
            let path = entry.path();
            let is_cover = path.extension().is_some_and(|e| e == "cov")
                && entry.file_type().is_ok_and(|t| t.is_file());
            if !is_cover {
                continue;
            }
            let wanted = read_rel(&path).is_some_and(|rel| keep.contains(rel.as_str()));
            if !wanted {
                let _ = fs::remove_file(&path);
            }
        }
    }

    fn writes_allowed(&self) -> bool {
        *lock(&self.writes)
    }

    /// Stores every result the worker has finished. Called before
    /// [`expire`](Self::expire), so a cover that finished while nobody was
    /// asking (the device asleep) is kept, not given up as hung.
    fn collect(&mut self) {
        while let Some(rx) = self.done.as_ref() {
            match rx.try_recv() {
                Ok(done) => self.finish(done),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker_gone();
                    break;
                }
            }
        }
    }

    /// Queues `rel` for the worker, unless it is already queued or there is no worker.
    fn enqueue(&mut self, rel: &str) {
        if self.jobs.is_none() || self.pending.contains(rel) {
            return;
        }
        self.pending.insert(rel.to_string());
        self.queue.push_back(rel.to_string());
        self.pump();
    }

    /// Sends the next job to the worker when it is free and writes are
    /// allowed. A book on the current page goes before the others.
    fn pump(&mut self) {
        if self.in_flight.is_some() || !self.writes_allowed() {
            return;
        }
        let next = self
            .queue
            .iter()
            .position(|rel| self.on_page.contains(rel))
            .unwrap_or(0);
        let Some(rel) = self.queue.remove(next) else {
            return;
        };
        let sent = match &self.jobs {
            Some(jobs) => jobs.send(rel.clone()).is_ok(),
            None => false,
        };
        if sent {
            self.in_flight = Some((rel, Instant::now()));
        } else {
            self.worker_gone();
        }
    }

    /// Gives up on a book that has taken longer than the give-up time, a hung
    /// decoder. It shows "no picture" until the next scan. The worker is
    /// replaced, so the books behind it go on; the old thread is left to end.
    /// After [`MAX_REPLACEMENTS`] replacements the store retires instead.
    fn expire(&mut self) {
        let Some((rel, since)) = self.in_flight.as_ref() else {
            return;
        };
        if since.elapsed() < self.timing.give_up || !self.writes_allowed() {
            return;
        }
        let rel = rel.clone();
        self.in_flight = None;
        self.pending.remove(&rel);
        if let Some(key) = FileKey::of(&self.books_dir.join(&rel)) {
            self.remember(&rel, key, None);
            if let Some(slot) = self.memory.get_mut(&rel) {
                slot.gave_up = true;
            }
        }
        if self.replacements >= MAX_REPLACEMENTS {
            self.retire();
            return;
        }
        self.replacements += 1;
        self.start_worker();
        self.pump();
    }

    /// Stops making covers for the rest of the session: the worker is let go
    /// and the queue dropped. Covers already known still show, and nothing is
    /// queued, so the store is not busy.
    fn retire(&mut self) {
        self.worker_gone();
        self.retired_news = true;
    }

    /// Starts a worker thread with fresh channels. If it cannot start, covers
    /// are never made.
    fn start_worker(&mut self) {
        let (job_tx, job_rx) = mpsc::channel::<String>();
        let (done_tx, done_rx) = mpsc::channel::<Done>();
        let ctx = WorkerCtx {
            books: self.books_dir.clone(),
            cache: self.cache_dir.clone(),
            loader: self.loader,
            writes: Arc::clone(&self.writes),
        };
        let spawned = thread::Builder::new()
            .name("folio-covers".to_string())
            .spawn(move || run_worker(job_rx, done_tx, ctx));
        if spawned.is_ok() {
            self.jobs = Some(job_tx);
            self.done = Some(done_rx);
        } else {
            self.jobs = None;
            self.done = None;
        }
    }

    /// Stores a finished job's cover in memory and clears it from the queue.
    fn finish(&mut self, done: Done) {
        self.pending.remove(&done.rel);
        if self
            .in_flight
            .as_ref()
            .is_some_and(|(rel, _)| *rel == done.rel)
        {
            self.in_flight = None;
        }
        if let Some(made) = done.made {
            if made.pixels.is_some() && self.gained_at.is_none() {
                self.gained_at = Some(Instant::now());
            }
            let pic = made.pixels.map(Arc::new);
            self.remember(&done.rel, made.key, pic);
        }
        self.pump();
    }

    /// The worker has stopped. Nothing is queued any more, and covers keep
    /// showing their drawn art.
    fn worker_gone(&mut self) {
        self.queue.clear();
        self.pending.clear();
        self.in_flight = None;
        self.jobs = None;
        self.done = None;
    }

    /// True once when a redraw is due (see [`poll`](Self::poll)).
    fn redraw_due(&mut self) -> bool {
        let Some(first) = self.gained_at else {
            return false;
        };
        let gap = self.timing.redraw_gap;
        if self.last_redraw.is_some_and(|t| t.elapsed() < gap) {
            return false;
        }
        let page_done = !self.on_page.iter().any(|rel| self.pending.contains(rel));
        if page_done || first.elapsed() >= gap {
            self.gained_at = None;
            self.last_redraw = Some(Instant::now());
            true
        } else {
            false
        }
    }

    /// Keeps `pic` in memory, with the file it was made from, dropping the
    /// least recently used covers over the cap.
    fn remember(&mut self, rel: &str, key: FileKey, pic: Option<Arc<GrayImage>>) {
        self.tick += 1;
        let used = self.tick;
        self.memory.insert(
            rel.to_string(),
            Slot {
                used,
                key,
                pic,
                gave_up: false,
            },
        );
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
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

    /// Takes far longer than any test: stands in for a process that exits
    /// (the thread is left behind, as it would be).
    fn sleeps_for_an_hour(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        thread::sleep(Duration::from_secs(3600));
        None
    }

    static RELEASE_SLOW: AtomicBool = AtomicBool::new(false);
    static RELEASE_BLOCK: AtomicBool = AtomicBool::new(false);

    /// `slow.epub` waits until [`RELEASE_SLOW`] is set; other books are quick.
    fn slow_until_released(_: &Path, rel: &str, _: u32, _: u32) -> Option<GrayImage> {
        if rel == "slow.epub" {
            while !RELEASE_SLOW.load(AtomicOrdering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
        }
        Some(small_pic())
    }

    /// Records the order in which books are made, and holds `block.epub`
    /// until [`RELEASE_BLOCK`] is set.
    static ORDER: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn recording_loader(_: &Path, rel: &str, _: u32, _: u32) -> Option<GrayImage> {
        ORDER.lock().unwrap().push(rel.to_string());
        if rel == "block.epub" {
            while !RELEASE_BLOCK.load(AtomicOrdering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
        }
        Some(small_pic())
    }

    /// `hang.epub` never returns in time; other books are quick.
    fn hang_then_picture(_: &Path, rel: &str, _: u32, _: u32) -> Option<GrayImage> {
        if rel == "hang.epub" {
            thread::sleep(Duration::from_secs(3600));
            return None;
        }
        Some(small_pic())
    }

    fn sleeping_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        thread::sleep(Duration::from_secs(3));
        None
    }

    // One counter per test, so tests running in parallel do not count each other.
    static COUNT_NO_PICTURE: AtomicUsize = AtomicUsize::new(0);
    static COUNT_CRASH: AtomicUsize = AtomicUsize::new(0);
    static COUNT_CHANGED: AtomicUsize = AtomicUsize::new(0);
    static COUNT_REPLACED: AtomicUsize = AtomicUsize::new(0);
    static COUNT_LEFT_OPEN: AtomicUsize = AtomicUsize::new(0);

    fn count_no_picture(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_NO_PICTURE.fetch_add(1, AtomicOrdering::SeqCst);
        Some(small_pic())
    }

    fn count_crash(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_CRASH.fetch_add(1, AtomicOrdering::SeqCst);
        Some(small_pic())
    }

    fn count_changed(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_CHANGED.fetch_add(1, AtomicOrdering::SeqCst);
        Some(small_pic())
    }

    fn count_replaced(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_REPLACED.fetch_add(1, AtomicOrdering::SeqCst);
        Some(small_pic())
    }

    fn count_left_open(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        COUNT_LEFT_OPEN.fetch_add(1, AtomicOrdering::SeqCst);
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

    /// Polls until `ready` holds, for at most five seconds.
    fn wait_for(mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(ready(), "timed out");
    }

    /// The state the cache file for `rel` holds now.
    fn stored_body(cache: &Path, rel: &str) -> Option<Body> {
        read_record(&entry_path(cache, rel)).map(|r| r.body)
    }

    /// The file key of `rel` under `books`.
    fn key_of(books: &Path, rel: &str) -> FileKey {
        FileKey::of(&books.join(rel)).unwrap()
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
        assert!(s.busy(), "a redraw is owed for the new cover");
        assert!(s.poll(), "and it is asked for");
        assert!(!s.busy());
        let pic = s.get("a.epub").expect("picture after the worker ran");
        assert_eq!((pic.w, pic.h), (2, 2));
        assert_eq!(pic.pixels, vec![0, 85, 170, 255]);
    }

    #[test]
    fn poll_says_yes_once_when_new_pictures_arrive() {
        let (_d, books, cache) = setup(&[("a.epub", "x"), ("b.epub", "yy")]);
        let mut s = store(&books, &cache, picture_loader);
        s.begin_page();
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
    fn a_slow_cover_does_not_hold_back_the_finished_ones() {
        let (_d, books, cache) = setup(&[("fast.epub", "x"), ("slow.epub", "y")]);
        let mut s = store(&books, &cache, slow_until_released);
        s.timing.redraw_gap = Duration::from_millis(200);
        s.begin_page();
        assert!(s.get("fast.epub").is_none());
        assert!(s.get("slow.epub").is_none());

        // The finished cover is shown at the redraw gap, though slow.epub is still being made.
        let mut redraws = 0;
        wait_for(|| {
            if s.poll() {
                redraws += 1;
            }
            redraws == 1
        });
        assert!(s.get("fast.epub").is_some(), "the finished cover shows");
        assert!(s.get("slow.epub").is_none(), "the slow one is still made");
        assert!(s.busy());

        RELEASE_SLOW.store(true, AtomicOrdering::SeqCst);
        wait_for(|| {
            if s.poll() {
                redraws += 1;
            }
            !s.busy()
        });
        assert_eq!(redraws, 2, "one more redraw when the slow cover arrives");
        assert!(s.get("slow.epub").is_some());
    }

    #[test]
    fn redraws_are_at_least_one_gap_apart() {
        let (_d, books, cache) = setup(&[("a.epub", "x"), ("b.epub", "yy"), ("c.epub", "zzz")]);
        let mut s = store(&books, &cache, picture_loader);
        s.timing.redraw_gap = Duration::from_millis(500);
        s.begin_page();
        s.get("a.epub");
        s.get("b.epub");
        s.wait();
        assert!(s.poll(), "the first batch is shown");

        s.get("c.epub");
        s.wait();
        assert!(
            !s.poll(),
            "a new cover waits for the gap after the last redraw"
        );
        assert!(s.busy(), "and the redraw is still owed");
        thread::sleep(Duration::from_millis(500));
        assert!(s.poll(), "then it is shown");
        assert!(!s.poll());
    }

    #[test]
    fn a_hung_decoder_is_given_up_after_its_time() {
        let (_d, books, cache) = setup(&[("hang.epub", "x"), ("ok.epub", "y")]);
        let mut s = store(&books, &cache, hang_then_picture);
        s.timing.give_up = Duration::from_millis(100);
        assert!(s.get("hang.epub").is_none());
        assert!(s.busy());
        thread::sleep(Duration::from_millis(200));
        assert!(
            !s.busy(),
            "a book that has taken too long does not keep the store busy"
        );

        // The next draw gives it up, and the books after it are made by a new worker.
        assert!(s.get("ok.epub").is_none());
        // Plenty of time for the healthy work, however busy the machine is.
        s.timing.give_up = GIVE_UP;
        s.wait();
        s.poll();
        assert!(s.get("ok.epub").is_some(), "the queue went on");
        assert!(s.get("hang.epub").is_none(), "given up: no picture");
        assert!(!s.busy());
    }

    /// Hangs on its first call only; later calls give a picture.
    static HANG_ONCE_CALLS: AtomicUsize = AtomicUsize::new(0);

    fn hang_first_then_picture(_: &Path, _: &str, _: u32, _: u32) -> Option<GrayImage> {
        if HANG_ONCE_CALLS.fetch_add(1, AtomicOrdering::SeqCst) == 0 {
            thread::sleep(Duration::from_secs(3600));
        }
        Some(small_pic())
    }

    /// Hangs on every book whose name starts with `h`; other books are quick.
    fn hang_names_starting_with_h(_: &Path, rel: &str, _: u32, _: u32) -> Option<GrayImage> {
        if rel.starts_with('h') {
            thread::sleep(Duration::from_secs(3600));
        }
        Some(small_pic())
    }

    #[test]
    fn a_cover_that_finished_while_asleep_is_kept_not_given_up() {
        let (_d, books, cache) = setup(&[("a.epub", "x")]);
        let mut s = store(&books, &cache, picture_loader);
        s.timing.give_up = Duration::from_millis(100);
        assert!(s.get("a.epub").is_none());
        // Nobody asks for a while, as when the device sleeps. The cover is
        // finished by the time of the next ask, and that time is past the give-up time.
        thread::sleep(Duration::from_millis(300));
        assert!(s.get("a.epub").is_some(), "the finished cover is kept");
        assert_eq!(s.replacements, 0, "no worker was given up");
    }

    #[test]
    fn poll_also_keeps_a_cover_that_finished_while_asleep() {
        let (_d, books, cache) = setup(&[("a.epub", "x")]);
        let mut s = store(&books, &cache, picture_loader);
        s.timing.give_up = Duration::from_millis(100);
        assert!(s.get("a.epub").is_none());
        thread::sleep(Duration::from_millis(300));
        assert!(s.poll(), "the redraw for it is asked for");
        assert!(s.get("a.epub").is_some());
    }

    #[test]
    fn a_given_up_book_is_tried_again_after_a_scan() {
        let (_d, books, cache) = setup(&[("hang.epub", "x")]);
        let mut s = store(&books, &cache, hang_first_then_picture);
        s.timing.give_up = Duration::from_millis(100);
        assert!(s.get("hang.epub").is_none());
        thread::sleep(Duration::from_millis(200));
        assert!(s.get("hang.epub").is_none(), "given up: no picture yet");
        s.forget_missing(&["hang.epub".to_string()]);
        // Plenty of time for the healthy work, however busy the machine is.
        s.timing.give_up = GIVE_UP;
        assert!(s.get("hang.epub").is_none(), "queued again");
        s.wait();
        s.poll();
        assert!(s.get("hang.epub").is_some(), "the scan made it try again");
    }

    #[test]
    fn hung_workers_are_replaced_three_times_then_no_more_covers_this_session() {
        let (_d, books, cache) = setup(&[
            ("done.epub", "d"),
            ("h1.epub", "1"),
            ("h2.epub", "2"),
            ("h3.epub", "3"),
            ("h4.epub", "4"),
            ("ok.epub", "o"),
        ]);
        let mut s = store(&books, &cache, hang_names_starting_with_h);
        // A cover that works is made before the hangs.
        assert!(s.get("done.epub").is_none());
        s.wait();
        assert!(s.poll());
        assert!(s.get("done.epub").is_some());
        s.timing.give_up = Duration::from_millis(100);

        for rel in ["h1.epub", "h2.epub", "h3.epub", "h4.epub"] {
            assert!(s.get(rel).is_none());
            thread::sleep(Duration::from_millis(200));
            s.poll();
        }
        assert_eq!(
            s.replacements, MAX_REPLACEMENTS,
            "three replacements, then the store stops"
        );
        assert!(s.take_retired_notice(), "the stop is reported");
        assert!(!s.take_retired_notice(), "and only once");
        assert!(!s.busy(), "nothing is queued any more");

        assert!(s.get("ok.epub").is_none());
        s.wait();
        s.poll();
        assert!(s.get("ok.epub").is_none(), "no new cover is made");
        assert!(
            s.get("done.epub").is_some(),
            "a cover already known still shows"
        );
        assert!(!s.busy());
    }

    #[test]
    fn books_on_the_visible_page_are_made_before_the_rest() {
        let (_d, books, cache) = setup(&[
            ("block.epub", "b"),
            ("old.epub", "o"),
            ("new1.epub", "n"),
            ("new2.epub", "m"),
        ]);
        ORDER.lock().unwrap().clear();
        let mut s = store(&books, &cache, recording_loader);
        s.begin_page();
        s.get("block.epub"); // in the worker until released
        s.get("old.epub"); // queued for an earlier page
        s.begin_page();
        s.get("new1.epub");
        s.get("new2.epub");
        RELEASE_BLOCK.store(true, AtomicOrdering::SeqCst);
        s.wait();
        let order = ORDER.lock().unwrap().clone();
        assert_eq!(
            order,
            ["block.epub", "new1.epub", "new2.epub", "old.epub"],
            "the page's books come first"
        );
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
        assert_eq!(COUNT_NO_PICTURE.load(AtomicOrdering::SeqCst), 0);
    }

    #[test]
    fn a_book_that_crashes_the_loader_is_tried_only_once() {
        let (_d, books, cache) = setup(&[("crash.epub", "bad")]);
        let mut s = store(&books, &cache, crashing_loader);
        assert!(fetch(&mut s, "crash.epub").is_none());
        // Next start: the panic was caught and recorded as "no picture", so the loader never runs again.
        let mut next_start = store(&books, &cache, count_crash);
        assert!(next_start.get("crash.epub").is_none());
        assert!(!next_start.busy());
        next_start.wait();
        assert_eq!(COUNT_CRASH.load(AtomicOrdering::SeqCst), 0);
    }

    #[test]
    fn an_exit_during_a_cover_leaves_it_to_be_tried_again() {
        let (_d, books, cache) = setup(&[("a.epub", "x")]);
        let mut first = store(&books, &cache, sleeps_for_an_hour);
        assert!(first.get("a.epub").is_none());
        wait_for(|| stored_body(&cache, "a.epub") == Some(Body::Attempt(1)));
        // Folio exits here: the first store is simply dropped, and nothing else is written.
        drop(first);

        let mut next_start = store(&books, &cache, picture_loader);
        assert!(
            next_start.get("a.epub").is_none(),
            "the cover is made again"
        );
        assert!(next_start.busy());
        next_start.wait();
        assert!(next_start.get("a.epub").is_some(), "and it is there now");
        assert!(matches!(
            stored_body(&cache, "a.epub"),
            Some(Body::Made(Some(_)))
        ));
    }

    #[test]
    fn a_second_unfinished_attempt_gives_no_picture_for_good() {
        let (_d, books, cache) = setup(&[("a.epub", "x")]);
        let key = key_of(&books, "a.epub");
        write_atomic(
            &cache,
            &entry_path(&cache, "a.epub"),
            &encode("a.epub", key, &Body::Attempt(MAX_ATTEMPTS)),
        )
        .unwrap();
        let mut s = store(&books, &cache, count_left_open);
        assert!(s.get("a.epub").is_none());
        assert!(!s.busy(), "no attempt is left");
        s.wait();
        assert_eq!(COUNT_LEFT_OPEN.load(AtomicOrdering::SeqCst), 0);
        assert_eq!(
            stored_body(&cache, "a.epub"),
            Some(Body::Attempt(MAX_ATTEMPTS))
        );
    }

    #[test]
    fn a_book_that_cannot_be_read_stores_nothing() {
        let (_d, books, cache) = setup(&[]);
        let ctx = WorkerCtx {
            books: books.clone(),
            cache: cache.clone(),
            loader: picture_loader,
            writes: Arc::new(Mutex::new(true)),
        };
        assert!(make_cover(&ctx, "gone.epub").is_none());
        assert!(!cache.exists(), "no entry, not even an attempt");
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
        assert_eq!(COUNT_CHANGED.load(AtomicOrdering::SeqCst), 1);
        assert!(s.get("a.epub").is_some());
    }

    #[test]
    fn a_replaced_book_gets_a_new_cover_after_the_next_scan() {
        let (_d, books, cache) = setup(&[("a.epub", "short")]);
        let mut s = store(&books, &cache, count_replaced);
        assert!(fetch(&mut s, "a.epub").is_some());
        fs::write(books.join("a.epub"), "another book, another size").unwrap();
        // The scan after the change tells the store.
        s.forget_missing(&["a.epub".to_string()]);
        assert!(s.get("a.epub").is_none(), "the old picture is not shown");
        assert!(s.busy());
        s.wait();
        assert_eq!(COUNT_REPLACED.load(AtomicOrdering::SeqCst), 2);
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
    fn set_writes_allowed_waits_for_a_write_under_way() {
        let (_d, books, cache) = setup(&[("a.epub", "book")]);
        let mut s = store(&books, &cache, picture_loader);
        let gate = Arc::clone(&s.writes);
        // A write under way holds the gate.
        let write = lock(&gate);
        thread::scope(|scope| {
            let turning_off = scope.spawn(|| s.set_writes_allowed(false));
            thread::sleep(Duration::from_millis(100));
            assert!(!turning_off.is_finished(), "it waits for the write");
            drop(write);
            turning_off.join().unwrap();
        });
        assert!(!s.writes_allowed());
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
    fn forget_missing_never_deletes_anything_but_cover_files() {
        let (dir, books, cache) = setup(&[("a.epub", "x")]);
        let mut s = store(&books, &cache, picture_loader);
        fetch(&mut s, "a.epub");
        fs::write(cache.join("notes.txt"), "not a cover").unwrap();
        let outside = dir.path().join("state").join("outside.cov");
        fs::write(&outside, "not in covers").unwrap();
        s.forget_missing(&[]);
        assert!(
            !entry_path(&cache, "a.epub").exists(),
            "the cover of a gone book"
        );
        assert!(
            cache.join("notes.txt").exists(),
            "a file that is not a cover"
        );
        assert!(outside.exists(), "a file outside state/covers");
        assert!(books.join("a.epub").exists(), "the book itself");
    }

    #[test]
    fn forget_missing_does_nothing_to_the_disk_while_held() {
        let (_d, books, cache) = setup(&[("a.epub", "x")]);
        let mut s = store(&books, &cache, picture_loader);
        fetch(&mut s, "a.epub");
        s.set_writes_allowed(false);
        s.forget_missing(&[]);
        assert!(
            entry_path(&cache, "a.epub").exists(),
            "no removal while held"
        );
    }

    #[test]
    fn entries_round_trip_and_bad_bytes_are_refused() {
        let key = FileKey {
            size: 9,
            mtime_secs: 1_700_000_000,
            mtime_nanos: 5,
        };
        let pic = small_pic();
        let bytes = encode("Fiction/Dune.epub", key, &Body::Made(Some(pic.clone())));
        let back = decode(&bytes).expect("decodes");
        assert_eq!(back.rel, "Fiction/Dune.epub");
        assert_eq!(back.key, key);
        assert_eq!(back.body, Body::Made(Some(pic)));

        let none = decode(&encode("a.md", key, &Body::Made(None))).expect("decodes");
        assert_eq!(none.body, Body::Made(None));

        let attempt = decode(&encode("a.md", key, &Body::Attempt(2))).expect("decodes");
        assert_eq!(attempt.body, Body::Attempt(2));
        assert!(
            decode(&encode("a.md", key, &Body::Attempt(0))).is_none(),
            "attempt 0"
        );

        assert!(decode(&bytes[..bytes.len() - 1]).is_none(), "truncated");
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode(&extra).is_none(), "trailing bytes");
        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(decode(&wrong_magic).is_none());
        let tag_at = MAGIC.len() + 4 + 4 + "a.md".len() + 8 + 8 + 4;
        let mut unknown_tag = encode("a.md", key, &Body::Made(None));
        unknown_tag[tag_at] = 9;
        assert!(decode(&unknown_tag).is_none(), "unknown state");
        assert!(decode(b"").is_none());
    }

    #[test]
    fn a_scan_reads_only_the_book_path_of_a_cover_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.cov");
        let key = FileKey {
            size: 1,
            mtime_secs: 2,
            mtime_nanos: 3,
        };
        let bytes = encode("Fiction/Dune.epub", key, &Body::Made(Some(small_pic())));
        fs::write(&p, &bytes).unwrap();
        assert_eq!(read_rel(&p).as_deref(), Some("Fiction/Dune.epub"));
        fs::write(&p, b"FOLIOCOV short").unwrap();
        assert!(read_rel(&p).is_none(), "damaged header");
        assert!(read_rel(&dir.path().join("missing.cov")).is_none());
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
