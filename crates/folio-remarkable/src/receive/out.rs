//! `/out`: the page that gives the exported PDF to a phone, and the PDF
//! itself. A session with an [`OutFile`] answers this, the code form and
//! nothing else: no book can be sent to it, and no other file leaves the
//! tablet. The key, the code, the cookie and the limits are those of the
//! upload pages.

use std::fs::File;
use std::net::TcpStream;
use std::path::PathBuf;

use super::{code, http, page, same, Event, Shared, CHUNK, TEXT};

/// Where the page is.
pub const PATH: &str = "/out";
/// Where the file is.
const FILE: &str = "/out/file";

const PAGE: &str = include_str!("../../assets/out.html");

/// The exported file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutFile {
    pub path: PathBuf,
    /// "Maths Worksheet 4, answered".
    pub title: String,
    pub pages: usize,
}

pub(super) fn answer(
    s: &TcpStream,
    sh: &Shared,
    file: &OutFile,
    req: &http::Request,
    body: &mut http::Body,
    (known, own): (bool, bool),
) {
    let no = |status| http::reply(s, status, TEXT, "", "");
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/" | PATH) => {
            let by_key = matches!(req.param("k"), Ok(Some(k)) if same(&k, &sh.secrets.key));
            if known || by_key {
                sh.active();
            }
            page(s, sh, &filled(file), known || by_key, by_key);
        }
        ("POST", "/api/code") if own => code(s, sh, req, body),
        ("GET" | "HEAD", FILE) if known && own => give(s, sh, file, req),
        (_, "/" | PATH | FILE | "/api/code") => {
            let refused = !own || (req.path == FILE && !known);
            no(if refused { 403 } else { 405 });
            body.drain(CHUNK as u64);
        }
        _ => {
            no(404);
            body.drain(CHUNK as u64);
        }
    }
}

fn give(s: &TcpStream, sh: &Shared, file: &OutFile, req: &http::Request) {
    sh.active();
    let open = File::open(&file.path).and_then(|f| {
        let size = f.metadata()?.len();
        Ok((f, size))
    });
    let Ok((f, size)) = open else {
        return http::reply(s, 404, TEXT, "", "");
    };
    let how = match req.param("save") {
        Ok(Some(_)) => "attachment",
        _ => "inline",
    };
    let lines = format!("Content-Disposition: {how}; {}\r\n", file_names(file));
    let head_only = req.method == "HEAD";
    let more = || {
        sh.active();
        !sh.stopped()
    };
    if http::send_file(s, "application/pdf", &lines, &f, size, head_only, &more) {
        sh.send(Event::Sent);
    }
}

/// The file's name for the header: in full (RFC 8187), and in plain letters
/// for programs that do not read that.
fn file_names(file: &OutFile) -> String {
    let name = file
        .path
        .file_name()
        .map_or("Folio.pdf".into(), |n| n.to_string_lossy());
    let ascii: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " .,-_()".contains(*c))
        .collect();
    let stem = ascii.trim_end_matches(".pdf").trim_matches([' ', ',', '.']);
    let plain = match stem.chars().any(|c| c.is_ascii_alphanumeric()) && name.is_ascii() {
        true => format!("{stem}.pdf"),
        false => "Folio.pdf".to_string(),
    };
    let full: String = name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect();
    format!("filename=\"{plain}\"; filename*=UTF-8''{full}")
}

/// The page, with what it is about.
fn filled(file: &OutFile) -> String {
    let title = file
        .title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let pages = match file.pages {
        1 => "1 page".to_string(),
        n => format!("{n} pages"),
    };
    // The title last: what is in it is not a mark any more.
    PAGE.replace("{pages}", &pages).replace("{title}", &title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> String {
        file_names(&OutFile {
            path: PathBuf::from("/x/exported").join(name),
            title: String::new(),
            pages: 1,
        })
    }

    #[test]
    fn names_go_out_whole_and_in_plain_letters() {
        assert_eq!(
            named("Maths 4, answered.pdf"),
            "filename=\"Maths 4, answered.pdf\"; filename*=UTF-8''Maths%204%2C%20answered.pdf"
        );
        let hindi = named("गणित, answered.pdf");
        assert!(hindi.starts_with("filename=\"Folio.pdf\"; filename*=UTF-8''%E0%A4%97"));
        assert!(hindi.ends_with("%2C%20answered.pdf") && hindi.is_ascii());
        // Nothing in a name can end the header or the quotes.
        let bad = named("a\"\r\nSet-Cookie: x.pdf");
        assert!(
            !bad.contains(['\r', '\n']) && bad.matches('"').count() == 2,
            "{bad}"
        );
    }

    #[test]
    fn a_title_cannot_become_markup() {
        let html = filled(&OutFile {
            path: PathBuf::new(),
            title: "<script>&{pages}".into(),
            pages: 1,
        });
        assert!(html.contains("&lt;script&gt;&amp;{pages}") && html.contains("PDF, 1 page"));
    }
}
