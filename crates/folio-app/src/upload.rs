//! Browser upload: a small HTTP server that takes one book per request.
//!
//! `GET /` shows a plain form with a folder picker. `POST /upload` reads an
//! optional `folder` field, then streams the `file` part to a temp file,
//! checks it, and moves it into that folder under `books/`.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tiny_http::{Header, Method, Request, Response, Server};

use crate::library;
use crate::limits::{max_bytes_for, MAX_UPLOAD_BYTES};
use crate::naming::{kind_of, sanitize, unique_folder_name, unique_name, Kind};
use crate::storage::{self, check_space, RESERVE_BYTES};
use crate::zipcheck;
const CHUNK: usize = 64 * 1024;
/// Most bytes read and thrown away after a reply, so a slow or endless
/// client cannot keep the server busy.
const DRAIN_MAX: usize = 1024 * 1024;
/// Largest header block a multipart part may carry.
const MAX_PART_HEADERS: usize = 16 * 1024;
/// How often the server thread checks the stop flag.
const POLL: Duration = Duration::from_millis(200);
/// How long `stop` waits for the server thread before it detaches it.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// Largest `folder` field value, in bytes.
const MAX_FOLDER_FIELD: u64 = 512;

/// The upload form. The folder picker comes before the file input, because
/// the browser sends fields in form order and the file is read last.
fn index_body(folders: &[String]) -> String {
    let mut options = String::from("<option value=\"\">Home</option>");
    for rel in folders {
        options.push_str(&format!("<option value=\"{0}\">{0}</option>", escape(rel)));
    }
    format!(
        "<h1>Send a book to Folio</h1>\n\
<form method=\"post\" action=\"/upload\" enctype=\"multipart/form-data\">\n\
<p><label>Folder <select name=\"folder\">{options}</select></label></p>\n\
<p><input type=\"file\" name=\"file\" accept=\".epub,.md,.txt,.pdf,.zip\"></p>\n\
<p><button type=\"submit\">Send book</button></p>\n\
</form>"
    )
}

/// Something the app should know about after an upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadEvent {
    Received(String),
    /// A page load: phone activity that renews the Get books idle
    /// limit (but is not upload bytes, so it cannot hold soft sleep off).
    Active,
    /// Upload bytes landed (a POST start or a body chunk): renews the
    /// idle limit and counts as receiving for the soft-sleep guard.
    Bytes,
}

/// Runs the upload HTTP server on a background thread.
pub struct UploadServer {
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    events: Receiver<UploadEvent>,
    port: u16,
}

impl UploadServer {
    pub fn start(
        books: PathBuf,
        tmp: PathBuf,
        addr: &str,
        free: fn(&Path) -> io::Result<u64>,
    ) -> io::Result<UploadServer> {
        fs::create_dir_all(&books)?;
        fs::create_dir_all(&tmp)?;
        let server = Server::http(addr).map_err(|e| io::Error::other(e.to_string()))?;
        let server = Arc::new(server);
        let port = match server.server_addr().to_ip() {
            Some(addr) => addr.port(),
            None => 0,
        };

        let (tx, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Arc::clone(&server);
        let flag = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let ctx = Ctx {
                books,
                tmp,
                free,
                tx,
                stop: Arc::clone(&flag),
            };
            let mut n = 0u64;
            while !flag.load(Ordering::SeqCst) {
                match worker.recv_timeout(POLL) {
                    Ok(Some(req)) => {
                        n += 1;
                        handle(req, &ctx, n);
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });

        Ok(UploadServer {
            server,
            stop,
            thread: Some(thread),
            events,
            port,
        })
    }

    pub fn events(&self) -> &Receiver<UploadEvent> {
        &self.events
    }

    pub fn local_port(&self) -> u16 {
        self.port
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Stops the server, then collects every event still queued before
    /// the receiver is dropped: an upload finishing as the stop lands
    /// must not lose its `Received` event with the channel.
    pub fn stop_and_take_events(mut self) -> Vec<UploadEvent> {
        self.shutdown();
        self.events.try_iter().collect()
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.server.unblock();
        let Some(handle) = self.thread.take() else {
            return;
        };
        // Wait a little. A request still reading its body cannot be woken
        // (tiny_http has no socket timeout), so after STOP_WAIT the thread
        // is detached and ends on its own.
        let deadline = Instant::now() + STOP_WAIT;
        while !handle.is_finished() {
            if Instant::now() >= deadline {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = handle.join();
    }
}

impl Drop for UploadServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Ctx {
    books: PathBuf,
    tmp: PathBuf,
    free: fn(&Path) -> io::Result<u64>,
    tx: Sender<UploadEvent>,
    /// The server's stop flag. A request in flight checks it before writing.
    stop: Arc<AtomicBool>,
}

/// True once the server has been stopped. After a stop a request still in
/// flight writes and deletes nothing: `prepare` clears the temp folder on eject.
fn stopped(stop: &AtomicBool) -> bool {
    stop.load(Ordering::SeqCst)
}

/// Fails once the server has been stopped. Checked before each create, write
/// and rename.
fn check_running(stop: &AtomicBool) -> Result<(), Fail> {
    if stopped(stop) {
        return Err(Fail::new(503, "Upload stopped."));
    }
    Ok(())
}

/// Removes a temp file, unless the server was stopped.
fn discard(stop: &AtomicBool, path: &Path) {
    if !stopped(stop) {
        let _ = fs::remove_file(path);
    }
}

/// A failed request: HTTP status plus the user-facing text.
struct Fail {
    status: u16,
    msg: String,
}

impl Fail {
    fn new(status: u16, msg: impl Into<String>) -> Fail {
        Fail {
            status,
            msg: msg.into(),
        }
    }
}

impl From<io::Error> for Fail {
    fn from(_: io::Error) -> Fail {
        Fail::new(400, "Upload was interrupted.")
    }
}

fn server_err(_: io::Error) -> Fail {
    Fail::new(500, "Could not save the upload.")
}

fn too_large() -> Fail {
    Fail::new(413, "File too large")
}

fn malformed() -> Fail {
    Fail::new(400, "Upload was interrupted.")
}

fn handle(req: Request, ctx: &Ctx, n: u64) {
    let path = req.url().split('?').next().unwrap_or("").to_string();
    let method = req.method().clone();
    match (method, path.as_str()) {
        (Method::Get, "/") => {
            let _ = ctx.tx.send(UploadEvent::Active);
            let folders = library::all_folders(&ctx.books);
            reply(
                req,
                200,
                &page("Send a book to Folio", &index_body(&folders)),
            )
        }
        (Method::Post, "/upload") => upload(req, ctx, n),
        (_, "/") | (_, "/upload") => reply(req, 405, &error_page("Method not allowed.")),
        _ => reply(req, 404, &error_page("Not found.")),
    }
}

fn upload(mut req: Request, ctx: &Ctx, n: u64) {
    let _ = ctx.tx.send(UploadEvent::Bytes);
    match receive(&mut req, ctx, n) {
        Ok(saved) => {
            let body = page(
                "Received",
                &format!(
                    "<h1>Received {}</h1>\n<p><a href=\"/\">Send another</a></p>",
                    escape(&saved)
                ),
            );
            let _ = ctx.tx.send(UploadEvent::Received(saved));
            reply(req, 200, &body);
        }
        Err(fail) => reply(req, fail.status, &error_page(&fail.msg)),
    }
}

fn receive(req: &mut Request, ctx: &Ctx, n: u64) -> Result<String, Fail> {
    if req
        .body_length()
        .is_some_and(|len| len as u64 > MAX_UPLOAD_BYTES)
    {
        return Err(too_large());
    }
    // Check the whole body against free space before reading any of it.
    let free = (ctx.free)(&ctx.books).map_err(server_err)?;
    if let Some(len) = req.body_length() {
        if let Err(e) = check_space(len as u64, free) {
            return Err(Fail::new(507, e.to_string()));
        }
    }
    let boundary = boundary_of(req).ok_or_else(|| Fail::new(400, "Not a file upload."))?;
    let mut mp = Multipart::new(req.as_reader(), &boundary);
    mp.activity = Some(ctx.tx.clone());

    let mut headers = match mp.part_headers() {
        Ok(headers) => headers,
        Err(fail) => {
            let _ = mp.drain();
            return Err(fail);
        }
    };
    // An optional `folder` field comes first; it names the destination.
    let mut folder = String::new();
    while field_name(&headers).as_deref() == Some("folder") {
        let mut value = Vec::new();
        if let Err(fail) = mp.copy_body(&mut value, MAX_FOLDER_FIELD, &ctx.stop) {
            let _ = mp.drain();
            return Err(fail);
        }
        folder = String::from_utf8_lossy(&value).trim().to_string();
        headers = match mp.header_block() {
            Ok(headers) => headers,
            Err(fail) => {
                let _ = mp.drain();
                return Err(fail);
            }
        };
    }
    let dest = match destination(&ctx.books, &folder) {
        Ok(dest) => dest,
        Err(fail) => {
            let _ = mp.drain();
            return Err(fail);
        }
    };
    let raw_name = match filename_of(&headers) {
        Some(name) if !name.is_empty() => name,
        _ => {
            let _ = mp.drain();
            return Err(Fail::new(400, "No file chosen."));
        }
    };
    let name = sanitize(&raw_name);
    let kind = match kind_of(&name) {
        Some(kind) => kind,
        None => {
            let _ = mp.drain();
            return Err(Fail::new(400, "Only .epub, .md, .txt, .pdf and .zip."));
        }
    };

    let part = ctx.tmp.join(format!("upload-{n}.part"));
    let copied = check_running(&ctx.stop)
        .and_then(|()| File::create(&part).map_err(server_err))
        .and_then(|mut out| mp.copy_body(&mut out, max_bytes_for(kind), &ctx.stop));
    let _ = mp.drain();
    let size = match copied {
        Ok(0) => {
            discard(&ctx.stop, &part);
            return Err(Fail::new(400, "That file is empty."));
        }
        Ok(size) => size,
        Err(fail) => {
            discard(&ctx.stop, &part);
            return Err(fail);
        }
    };

    let result = store(&part, &name, kind, size, ctx, n, free, &dest);
    discard(&ctx.stop, &part);
    result
}

/// The folder an upload goes into: `books/` for "", otherwise an existing
/// plain folder inside `books/`, no deeper than the library allows.
fn destination(books: &Path, folder: &str) -> Result<PathBuf, Fail> {
    if folder.is_empty() {
        return Ok(books.to_path_buf());
    }
    let dir = storage::real_dir(books, folder)
        .map_err(|_| Fail::new(400, "That folder is gone. Pick another."))?;
    if !library::is_plain_folder(&dir) || library::depth_of(folder) > library::MAX_DEPTH {
        return Err(Fail::new(400, "That folder is gone. Pick another."));
    }
    Ok(dir)
}

/// The `name="..."` value of a part's headers. Not `filename`.
fn field_name(headers: &str) -> Option<String> {
    headers
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("content-disposition"))?
        .split(';')
        .map(str::trim)
        .find_map(|p| p.strip_prefix("name="))
        .map(|v| v.trim_matches('"').to_string())
}

#[allow(clippy::too_many_arguments)]
fn store(
    part: &Path,
    name: &str,
    kind: Kind,
    size: u64,
    ctx: &Ctx,
    n: u64,
    free: u64,
    dest: &Path,
) -> Result<String, Fail> {
    if size > max_bytes_for(kind) {
        return Err(too_large());
    }
    match kind {
        Kind::Zip => unzip(part, name, ctx, n, free, dest),
        _ => {
            check_space(size, free).map_err(|e| Fail::new(507, e.to_string()))?;
            let saved = unique_name(dest, name);
            check_running(&ctx.stop)?;
            fs::rename(part, dest.join(&saved)).map_err(server_err)?;
            Ok(saved)
        }
    }
}

/// Extracts a zip into a fresh `tmp/x-<n>/` and moves that folder into `books/`.
///
/// `zipcheck::extract` strips the single top folder (if any), so the book
/// (its `.md` and any images) sits at the root of `dest`.
fn unzip(
    part: &Path,
    name: &str,
    ctx: &Ctx,
    n: u64,
    free: u64,
    into: &Path,
) -> Result<String, Fail> {
    check_running(&ctx.stop)?;
    let tmp_dest = ctx.tmp.join(format!("x-{n}"));
    fs::create_dir(&tmp_dest).map_err(server_err)?;
    let result = extract_into(part, name, &tmp_dest, into, unpack_limit(free), &ctx.stop);
    if result.is_err() && !stopped(&ctx.stop) {
        let _ = fs::remove_dir_all(&tmp_dest);
    }
    result
}

/// Most bytes a zip may unpack to: the free space less the reserve, and at
/// most `MAX_UNPACKED`. The compressed size alone says nothing about this.
fn unpack_limit(free: u64) -> u64 {
    zipcheck::MAX_UNPACKED.min(free.saturating_sub(RESERVE_BYTES))
}

fn extract_into(
    part: &Path,
    name: &str,
    tmp_dest: &Path,
    into: &Path,
    max_unpacked: u64,
    stop: &AtomicBool,
) -> Result<String, Fail> {
    zipcheck::extract_with_limit(part, tmp_dest, max_unpacked, &|| stopped(stop)).map_err(|e| {
        match e {
            zipcheck::ZipError::Stopped => Fail::new(503, "Upload stopped."),
            e => Fail::new(400, e.to_string()),
        }
    })?;
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let saved = unique_folder_name(into, stem);
    check_running(stop)?;
    fs::rename(tmp_dest, into.join(&saved)).map_err(server_err)?;
    Ok(saved)
}

/// Reads a multipart body in chunks and yields the first part's bytes.
struct Multipart<'a> {
    reader: &'a mut dyn Read,
    /// Receives an `Active` event per chunk read (upload activity).
    activity: Option<Sender<UploadEvent>>,
    buf: Vec<u8>,
    /// One reusable read buffer of `CHUNK` bytes.
    scratch: Vec<u8>,
    delim: Vec<u8>,
    sep: Vec<u8>,
}

impl<'a> Multipart<'a> {
    fn new(reader: &'a mut dyn Read, boundary: &str) -> Multipart<'a> {
        Multipart {
            activity: None,
            reader,
            buf: Vec::new(),
            scratch: vec![0u8; CHUNK],
            delim: format!("--{boundary}").into_bytes(),
            sep: format!("\r\n--{boundary}").into_bytes(),
        }
    }

    /// Reads one more chunk into the buffer. False at end of body.
    fn fill(&mut self) -> io::Result<bool> {
        let n = self.reader.read(&mut self.scratch)?;
        if n > 0 {
            if let Some(tx) = &self.activity {
                let _ = tx.send(UploadEvent::Bytes);
            }
            self.buf.extend_from_slice(&self.scratch[..n]);
        }
        Ok(n > 0)
    }

    /// Skips the preamble and returns the first part's header block.
    fn part_headers(&mut self) -> Result<String, Fail> {
        loop {
            if let Some(pos) = find(&self.buf, &self.delim) {
                self.buf.drain(..pos + self.delim.len());
                break;
            }
            if self.buf.len() > CHUNK {
                let cut = self.buf.len() - (self.delim.len() - 1);
                self.buf.drain(..cut);
            }
            if !self.fill()? {
                return Err(malformed());
            }
        }
        self.header_block()
    }

    /// Reads a part's header block, up to the blank line after it. Used
    /// after a boundary has already been consumed by `copy_body`.
    fn header_block(&mut self) -> Result<String, Fail> {
        // Only search bytes not yet looked at. A "\r\n\r\n" may straddle
        // the last read, so start three bytes back.
        let mut from = 0;
        loop {
            if let Some(pos) = find_from(&self.buf, b"\r\n\r\n", from) {
                if pos > MAX_PART_HEADERS {
                    return Err(bad_upload());
                }
                let headers = String::from_utf8_lossy(&self.buf[..pos]).into_owned();
                self.buf.drain(..pos + 4);
                return Ok(headers);
            }
            if self.buf.len() > MAX_PART_HEADERS {
                return Err(bad_upload());
            }
            from = self.buf.len().saturating_sub(3);
            if !self.fill()? {
                return Err(malformed());
            }
        }
    }

    /// Writes the part body to `out` up to the next boundary. Fails before any
    /// write once `stop` is set.
    fn copy_body(&mut self, out: &mut dyn Write, max: u64, stop: &AtomicBool) -> Result<u64, Fail> {
        let keep = self.sep.len() - 1;
        let mut total = 0u64;
        loop {
            if let Some(pos) = find(&self.buf, &self.sep) {
                if total + pos as u64 > max {
                    return Err(too_large());
                }
                check_running(stop)?;
                out.write_all(&self.buf[..pos]).map_err(server_err)?;
                total += pos as u64;
                self.buf.drain(..pos + self.sep.len());
                return Ok(total);
            }
            if self.buf.len() > keep {
                let cut = self.buf.len() - keep;
                if total + cut as u64 > max {
                    return Err(too_large());
                }
                check_running(stop)?;
                out.write_all(&self.buf[..cut]).map_err(server_err)?;
                total += cut as u64;
                self.buf.drain(..cut);
            }
            if !self.fill()? {
                return Err(malformed());
            }
        }
    }

    /// Reads and discards the rest of the body so the client sees our reply.
    /// Stops after `DRAIN_MAX` bytes, so an endless client cannot hold the
    /// server. The caller then replies and drops the request.
    fn drain(&mut self) -> io::Result<()> {
        self.buf.clear();
        let mut total = 0usize;
        while total < DRAIN_MAX {
            let want = CHUNK.min(DRAIN_MAX - total);
            let n = self.reader.read(&mut self.scratch[..want])?;
            if n == 0 {
                break;
            }
            total += n;
        }
        Ok(())
    }
}

fn bad_upload() -> Fail {
    Fail::new(400, "Bad upload.")
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    find_from(hay, needle, 0)
}

/// First position of `needle` in `hay` at or after `from`.
fn find_from(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let tail = hay.get(from..)?;
    if needle.is_empty() || tail.len() < needle.len() {
        return None;
    }
    tail.windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn boundary_of(req: &Request) -> Option<String> {
    let value = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))?
        .value
        .as_str();
    let lower = value.to_ascii_lowercase();
    let start = lower.find("boundary=")? + "boundary=".len();
    let raw = value[start..].split(';').next()?.trim().trim_matches('"');
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

fn filename_of(headers: &str) -> Option<String> {
    let lower = headers.to_ascii_lowercase();
    let key = "filename=\"";
    let start = lower.find(key)? + key.len();
    let rest = &headers[start..];
    let end = rest.find('"')?;
    let name = &rest[..end];
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    Some(base.to_string())
}

fn reply(req: Request, status: u16, body: &str) {
    let header = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
        .expect("static header");
    let _ = req.respond(
        Response::from_string(body)
            .with_status_code(status)
            .with_header(header),
    );
}

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n\
<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<title>{title}</title>\n\
<style>body{{font-family:-apple-system,system-ui,sans-serif;font-size:1.3rem;line-height:1.5;margin:1.5rem;}}input,button{{font-size:1.3rem;}}button{{padding:.6rem 1.2rem;}}</style>\n\
</head>\n<body>\n{body}\n</body>\n</html>\n"
    )
}

fn error_page(msg: &str) -> String {
    page(
        "Upload failed",
        &format!("<h1>{}</h1>\n<p><a href=\"/\">Back</a></p>", escape(msg)),
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpStream;
    use std::time::Duration;

    const BOUNDARY: &str = "XBOUNDARYX";

    fn free_10g(_: &Path) -> io::Result<u64> {
        Ok(10 << 30)
    }

    fn free_50mb(_: &Path) -> io::Result<u64> {
        Ok(50 << 20)
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        books: PathBuf,
        tmp: PathBuf,
        server: UploadServer,
    }

    fn fixture(free: fn(&Path) -> io::Result<u64>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path().join("books");
        let tmp = dir.path().join("tmp");
        let server = UploadServer::start(books.clone(), tmp.clone(), "127.0.0.1:0", free).unwrap();
        Fixture {
            _dir: dir,
            books,
            tmp,
            server,
        }
    }

    /// Sends head, then body in 7-byte writes, then reads until close. A body
    /// over 64 KB goes in 64 KB writes: 7-byte writes of a 32 MB body are four
    /// million system calls, and the size checks read the header alone, so the
    /// chunking does not change what they see.
    fn raw(port: u16, head: &str, body: &[u8]) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        let step = if body.len() > 64 << 10 { 64 << 10 } else { 7 };
        for c in body.chunks(step) {
            if s.write_all(c).is_err() {
                break;
            }
        }
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    fn get(port: u16, path: &str) -> String {
        let head = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
        raw(port, &head, b"")
    }

    fn post(port: u16, body: &[u8]) -> String {
        let head = format!(
            "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
Content-Type: multipart/form-data; boundary={BOUNDARY}\r\n\
Content-Length: {}\r\n\r\n",
            body.len()
        );
        raw(port, &head, body)
    }

    fn part(filename: &str, content: &[u8]) -> Vec<u8> {
        let mut b = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
Content-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        b.extend_from_slice(content);
        b.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        b
    }

    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    /// The next `Received` event, skipping `Active` activity events.
    fn next_event(server: &UploadServer) -> UploadEvent {
        loop {
            match server
                .events()
                .recv_timeout(Duration::from_secs(5))
                .expect("upload event")
            {
                ev @ UploadEvent::Received(_) => return ev,
                UploadEvent::Active | UploadEvent::Bytes => continue,
            }
        }
    }

    /// Drains queued activity events; true when no `Received` arrived.
    fn no_received(server: &UploadServer) -> bool {
        loop {
            match server.events().try_recv() {
                Ok(UploadEvent::Received(_)) => return false,
                Ok(UploadEvent::Active | UploadEvent::Bytes) => continue,
                Err(_) => return true,
            }
        }
    }

    fn status_line(resp: &str) -> &str {
        resp.lines().next().unwrap_or("")
    }

    fn is_empty(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().next().is_none()
    }

    #[test]
    fn get_root_serves_form() {
        let fx = fixture(free_10g);
        let resp = get(fx.server.local_port(), "/");
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert!(resp.contains("<form"), "{resp}");
        assert!(resp.contains("enctype=\"multipart/form-data\""));
        assert!(resp.contains("name=\"file\""));
    }

    #[test]
    fn upload_txt_and_rename_duplicate() {
        let fx = fixture(free_10g);
        let port = fx.server.local_port();

        let resp = post(port, &part("a.txt", b"hello"));
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert_eq!(fs::read(fx.books.join("a.txt")).unwrap(), b"hello");
        assert_eq!(
            next_event(&fx.server),
            UploadEvent::Received("a.txt".into())
        );

        let resp = post(port, &part("a.txt", b"again"));
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert_eq!(fs::read(fx.books.join("a (2).txt")).unwrap(), b"again");
        assert_eq!(
            next_event(&fx.server),
            UploadEvent::Received("a (2).txt".into())
        );
    }

    #[test]
    fn boundary_lookalikes_are_kept_byte_exact() {
        let fx = fixture(free_10g);
        let content: &[u8] =
            b"one\r\n--\r\n--XBOUNDAR\r\n--XBOUNDARY\r\n--XBOUNDARQ\r\n\r\n--\r\n\r\nend";
        let resp = post(fx.server.local_port(), &part("look.txt", content));
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert_eq!(fs::read(fx.books.join("look.txt")).unwrap(), content);
    }

    #[test]
    fn exe_is_rejected() {
        let fx = fixture(free_10g);
        let resp = post(fx.server.local_port(), &part("virus.exe", b"MZ"));
        assert!(status_line(&resp).contains("400"), "{resp}");
        assert!(
            resp.contains("Only .epub, .md, .txt, .pdf and .zip."),
            "{resp}"
        );
        assert!(is_empty(&fx.books));
        assert!(no_received(&fx.server));
    }

    #[test]
    fn content_length_over_50mb_is_413() {
        let fx = fixture(free_10g);
        let head = format!(
            "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
Content-Type: multipart/form-data; boundary={BOUNDARY}\r\n\
Content-Length: {}\r\n\r\n",
            50 * 1024 * 1024 + 1
        );
        let resp = raw(fx.server.local_port(), &head, b"");
        assert!(status_line(&resp).contains("413"), "{resp}");
        assert!(resp.contains("File too large"), "{resp}");
    }

    #[test]
    fn pdf_over_32mb_is_413() {
        let fx = fixture(free_10g);
        let body = part("big.pdf", &[b'x'; 32 * 1024 * 1024 + 1]);
        let resp = post(fx.server.local_port(), &body);
        assert!(status_line(&resp).contains("413"), "{resp}");
        assert!(resp.contains("File too large"), "{resp}");
        assert!(is_empty(&fx.books));
        assert!(no_received(&fx.server));
    }

    #[test]
    fn txt_over_10mb_is_413() {
        let fx = fixture(free_10g);
        let body = part("big.txt", &[b'x'; 10 * 1024 * 1024 + 1]);
        let resp = post(fx.server.local_port(), &body);
        assert!(status_line(&resp).contains("413"), "{resp}");
        assert!(resp.contains("File too large"), "{resp}");
        assert!(is_empty(&fx.books));
        assert!(no_received(&fx.server));
    }

    #[test]
    fn zip_with_root_md_becomes_folder() {
        let fx = fixture(free_10g);
        let zip = zip_bytes(&[("x.md", b"# Hi")]);
        let resp = post(fx.server.local_port(), &part("pack.zip", &zip));
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert_eq!(
            fs::read(fx.books.join("pack").join("x.md")).unwrap(),
            b"# Hi"
        );
        assert_eq!(next_event(&fx.server), UploadEvent::Received("pack".into()));
        assert!(is_empty(&fx.tmp), "temp dirs left behind");
    }

    #[test]
    fn zip_with_traversal_is_rejected() {
        let fx = fixture(free_10g);
        let zip = zip_bytes(&[("../evil.md", b"x")]);
        let resp = post(fx.server.local_port(), &part("bad.zip", &zip));
        assert!(status_line(&resp).contains("400"), "{resp}");
        assert!(!fx.books.parent().unwrap().join("evil.md").exists());
        assert!(!fx.books.join("evil.md").exists());
        assert!(is_empty(&fx.books));
        assert!(no_received(&fx.server));
    }

    #[test]
    fn storage_full_is_507() {
        let fx = fixture(free_50mb);
        let resp = post(fx.server.local_port(), &part("a.txt", b"hello"));
        assert!(status_line(&resp).contains("507"), "{resp}");
        assert!(resp.contains("Storage full"), "{resp}");
        assert!(is_empty(&fx.books));
        assert!(is_empty(&fx.tmp), "temp file left behind");
    }

    #[test]
    fn unknown_path_is_404() {
        let fx = fixture(free_10g);
        let resp = get(fx.server.local_port(), "/nope");
        assert!(status_line(&resp).contains("404"), "{resp}");
    }

    #[test]
    fn wrong_method_is_405() {
        let fx = fixture(free_10g);
        let resp = get(fx.server.local_port(), "/upload");
        assert!(status_line(&resp).contains("405"), "{resp}");
    }

    /// Yields `data` one byte per read, to test the header search across reads.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.0.is_empty() || out.is_empty() {
                return Ok(0);
            }
            out[0] = self.0[0];
            self.0 = &self.0[1..];
            Ok(1)
        }
    }

    /// An endless body. Counts the bytes handed out.
    struct Endless {
        seen: usize,
    }

    impl Read for Endless {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            out.fill(b'x');
            self.seen += out.len();
            Ok(out.len())
        }
    }

    #[test]
    fn part_headers_parse_across_one_byte_reads() {
        let body =
            b"preamble\r\n--XB\r\nContent-Disposition: form-data; filename=\"a.txt\"\r\n\r\ndata";
        let mut reader = Trickle(body);
        let mut mp = Multipart::new(&mut reader, "XB");
        let headers = match mp.part_headers() {
            Ok(h) => h,
            Err(f) => panic!("status {}: {}", f.status, f.msg),
        };
        // The CRLF that ends the boundary line stays in front of the block.
        assert_eq!(
            headers.trim_start(),
            "Content-Disposition: form-data; filename=\"a.txt\""
        );
    }

    #[test]
    fn part_headers_over_16k_is_400() {
        let mut body = format!("--{BOUNDARY}\r\nX-Pad: ").into_bytes();
        body.extend_from_slice(&vec![b'a'; 20 * 1024]);
        let mut reader = Cursor::new(body);
        let mut mp = Multipart::new(&mut reader, BOUNDARY);
        let fail = mp.part_headers().expect_err("header flood must fail");
        assert_eq!(fail.status, 400);
        assert_eq!(fail.msg, "Bad upload.");
    }

    #[test]
    fn header_flood_is_400_and_server_lives() {
        let fx = fixture(free_10g);
        let port = fx.server.local_port();
        let mut body = format!("--{BOUNDARY}\r\nX-Pad: ").into_bytes();
        body.extend_from_slice(&vec![b'a'; 20 * 1024]);
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        let resp = post(port, &body);
        assert!(status_line(&resp).contains("400"), "{resp}");
        assert!(resp.contains("Bad upload."), "{resp}");
        let resp = get(port, "/");
        assert!(status_line(&resp).contains("200"), "{resp}");
    }

    #[test]
    fn drain_stops_after_one_megabyte() {
        let mut reader = Endless { seen: 0 };
        let mut mp = Multipart::new(&mut reader, BOUNDARY);
        mp.drain().unwrap();
        assert_eq!(reader.seen, DRAIN_MAX);
    }

    #[test]
    fn stalled_upload_does_not_block_stop() {
        let fx = fixture(free_10g);
        let mut s = TcpStream::connect(("127.0.0.1", fx.server.local_port())).unwrap();
        let head = format!(
            "POST /upload HTTP/1.1\r\nHost: test\r\n\
Content-Type: multipart/form-data; boundary={BOUNDARY}\r\n\
Content-Length: 1000\r\n\r\n"
        );
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(b"0123456789").unwrap();
        // Give the server thread time to pick the request up and block on it.
        thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        fx.server.stop();
        let took = started.elapsed();
        drop(s);
        assert!(took < Duration::from_secs(3), "stop took {took:?}");
    }

    #[test]
    fn stop_during_an_upload_writes_nothing_to_books() {
        let fx = fixture(free_10g);
        let body = part("late.txt", &[b'a'; 4096]);
        let head = format!(
            "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
Content-Type: multipart/form-data; boundary={BOUNDARY}\r\n\
Content-Length: {}\r\n\r\n",
            body.len()
        );
        let (first, rest) = body.split_at(body.len() - 2000);
        let mut s = TcpStream::connect(("127.0.0.1", fx.server.local_port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        // The request is in flight with its body still pending.
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(first).unwrap();
        thread::sleep(Duration::from_millis(300));
        // The drive goes to the Mac, then the rest of the body arrives.
        fx.server.stop();
        let _ = s.write_all(rest);
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let resp = String::from_utf8_lossy(&out);
        assert!(!status_line(&resp).contains("200"), "{resp}");
        assert!(is_empty(&fx.books), "a stopped server wrote into books");
    }

    fn free_reserve_plus_1k(_: &Path) -> io::Result<u64> {
        Ok(RESERVE_BYTES + 1024)
    }

    fn free_reserve_plus_5k(_: &Path) -> io::Result<u64> {
        Ok(RESERVE_BYTES + 5 * 1024)
    }

    #[test]
    fn stop_before_zip_extraction_writes_nothing() {
        let fx = fixture(free_10g);
        let zip_path = fx._dir.path().join("in.zip");
        fs::write(
            &zip_path,
            zip_bytes(&[("Dune/book.md", b"# Dune"), ("Dune/img/a.png", b"png")]),
        )
        .unwrap();
        let tmp_dest = fx.tmp.join("x-1");
        let stop = AtomicBool::new(true);
        let result = extract_into(
            &zip_path,
            "Dune.zip",
            &tmp_dest,
            &fx.books,
            zipcheck::MAX_UNPACKED,
            &stop,
        );
        assert_eq!(result.err().map(|f| f.status), Some(503));
        assert!(!tmp_dest.exists(), "extraction wrote into tmp after stop");
        assert!(is_empty(&fx.books), "a stopped server wrote into books");
    }

    #[test]
    fn zip_is_refused_when_free_space_is_short() {
        let fx = fixture(free_reserve_plus_1k);
        let zip = zip_bytes(&[("big.md", &[b'a'; 10 * 1024][..])]);
        let resp = post(fx.server.local_port(), &part("big.zip", &zip));
        assert!(!status_line(&resp).contains("200"), "{resp}");
        assert!(is_empty(&fx.books));
        assert!(is_empty(&fx.tmp), "temp files left behind");
        assert!(no_received(&fx.server));
    }

    #[test]
    fn zip_unpack_is_capped_by_free_space_not_compressed_size() {
        let fx = fixture(free_reserve_plus_5k);
        let zip = zip_bytes(&[("big.md", &[b'a'; 10 * 1024][..])]);
        assert!(zip.len() < 5 * 1024, "test needs a small compressed zip");
        let resp = post(fx.server.local_port(), &part("big.zip", &zip));
        assert!(status_line(&resp).contains("400"), "{resp}");
        assert!(resp.contains("Zip too large or unsafe paths"), "{resp}");
        assert!(is_empty(&fx.books));
        assert!(is_empty(&fx.tmp), "temp files left behind");
    }

    #[test]
    fn unpack_limit_is_free_space_less_reserve_capped() {
        assert_eq!(unpack_limit(RESERVE_BYTES + 1024), 1024);
        assert_eq!(unpack_limit(RESERVE_BYTES / 2), 0);
        assert_eq!(unpack_limit(u64::MAX), zipcheck::MAX_UNPACKED);
    }

    /// A plain text field part, as the browser sends the folder picker.
    fn field(name: &str, value: &str) -> Vec<u8> {
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        )
        .into_bytes()
    }

    fn with_folder(folder: &str, filename: &str, content: &[u8]) -> Vec<u8> {
        let mut body = field("folder", folder);
        body.extend(part(filename, content));
        body
    }

    #[test]
    fn form_lists_home_and_folders_with_the_picker_before_the_file() {
        let fx = fixture(free_10g);
        fs::create_dir_all(fx.books.join("Fiction")).unwrap();
        let resp = get(fx.server.local_port(), "/");
        assert!(resp.contains("<option value=\"\">Home</option>"), "{resp}");
        assert!(
            resp.contains("<option value=\"Fiction\">Fiction</option>"),
            "{resp}"
        );
        let select = resp.find("name=\"folder\"").unwrap();
        let file = resp.find("name=\"file\"").unwrap();
        assert!(select < file, "folder must come before the file");
    }

    #[test]
    fn upload_into_a_folder_lands_there() {
        let fx = fixture(free_10g);
        fs::create_dir_all(fx.books.join("Fiction")).unwrap();
        let body = with_folder("Fiction", "dune.txt", b"hello");
        let resp = post(fx.server.local_port(), &body);
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert_eq!(
            fs::read(fx.books.join("Fiction/dune.txt")).unwrap(),
            b"hello"
        );
        assert!(!fx.books.join("dune.txt").exists());
        assert_eq!(
            next_event(&fx.server),
            UploadEvent::Received("dune.txt".into())
        );
    }

    #[test]
    fn upload_without_folder_field_goes_home() {
        let fx = fixture(free_10g);
        let resp = post(fx.server.local_port(), &part("home.txt", b"x"));
        assert!(status_line(&resp).contains("200"), "{resp}");
        assert!(fx.books.join("home.txt").is_file());
    }

    #[test]
    fn upload_to_a_missing_or_unsafe_folder_is_refused() {
        let fx = fixture(free_10g);
        for folder in ["Nope", "../etc", "/abs"] {
            let resp = post(fx.server.local_port(), &with_folder(folder, "x.txt", b"x"));
            assert!(status_line(&resp).contains("400"), "{folder}: {resp}");
        }
        assert!(is_empty(&fx.books));
        assert!(no_received(&fx.server));
    }

    #[test]
    fn upload_into_a_folder_book_is_refused() {
        let fx = fixture(free_10g);
        fs::create_dir_all(fx.books.join("Exploded")).unwrap();
        fs::write(fx.books.join("Exploded/book.md"), b"# T").unwrap();
        let resp = post(
            fx.server.local_port(),
            &with_folder("Exploded", "x.txt", b"x"),
        );
        assert!(status_line(&resp).contains("400"), "{resp}");
        assert!(!fx.books.join("Exploded/x.txt").exists());
    }
}
