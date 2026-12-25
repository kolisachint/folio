//! The book server as the Add books screen sees it. The screen knows only
//! these traits; the server itself lives in `receive` and is connected in
//! [`server`], and nowhere else.

use std::cell::RefCell;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::rc::Rc;

/// Port the phone opens.
pub const PORT: u16 = 8080;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Data folder; books go under `root/books`.
    pub root: PathBuf,
    pub addr: Ipv4Addr,
    pub port: u16,
    /// Export: the one file this server gives out, instead of taking books.
    pub out: Option<OutFile>,
}

pub use crate::receive::OutFile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    NoWifi,
    Busy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A phone loaded the page.
    Active,
    Progress {
        id: u64,
        name: String,
        percent: u8,
    },
    /// The whole book is in `books/<rel>`.
    Arrived {
        id: u64,
        rel: String,
        shelf: Option<String>,
    },
    Refused {
        id: u64,
        name: String,
        reason: String,
    },
    /// The phone has the whole file of [`Config::out`].
    Sent,
    /// The server stopped by itself.
    Closed {
        reason: String,
    },
}

/// A running server. Dropping it stops it and removes a partial file.
pub trait Session {
    /// The QR code's text: `http://<address>:<port>/?k=<key>`. The key
    /// trades for the cookie the phone then sends; it never appears in
    /// a later address (the page clears it).
    fn url(&self) -> String;
    /// `<address>:<port>`, to type by hand.
    fn address(&self) -> String;
    fn code(&self) -> String;
    /// What happened since the last call. Never waits.
    fn poll(&mut self) -> Vec<Event>;
}

pub trait Receiver {
    fn wifi_address(&self) -> Option<Ipv4Addr>;
    fn start(&self, config: Config) -> Result<Box<dyn Session>, StartError>;
}

// ===================== CONNECT THE REAL SERVER HERE =====================
/// The server the app uses: the one in [`crate::receive`].
pub fn server() -> Box<dyn Receiver> {
    Box::new(Real)
}
// ========================================================================

struct Real;

impl Receiver for Real {
    fn wifi_address(&self) -> Option<Ipv4Addr> {
        // host_run.py: there is no Wi-Fi to find on a computer.
        #[cfg(debug_assertions)]
        if let Ok(a) = std::env::var("FOLIO_WIFI") {
            return a.parse().ok();
        }
        crate::receive::wifi_address()
    }
    fn start(&self, config: Config) -> Result<Box<dyn Session>, StartError> {
        let session = crate::receive::start(crate::receive::Config {
            root: config.root,
            addr: config.addr,
            port: config.port,
            out: config.out,
        })
        .map_err(|e| match e {
            crate::receive::StartError::NoWifi => StartError::NoWifi,
            crate::receive::StartError::Busy(why) => StartError::Busy(why),
        })?;
        #[cfg(debug_assertions)]
        if std::env::var_os("FOLIO_WIFI").is_some() {
            eprintln!(
                "folio-remarkable: {} code {}",
                session.url(),
                session.code()
            );
        }
        Ok(Box::new(RealSession(session)))
    }
}

struct RealSession(crate::receive::Session);

impl Session for RealSession {
    fn url(&self) -> String {
        self.0.url()
    }
    fn address(&self) -> String {
        self.0.address()
    }
    fn code(&self) -> String {
        self.0.code()
    }
    fn poll(&mut self) -> Vec<Event> {
        // The `receive::reason::*` words are already the ones the screen
        // shows, so they pass through unchanged. An arrived book is
        // matched to its library entry by `rel` (e.g. `Hindi/Stories/n.md`).
        self.0
            .poll()
            .into_iter()
            .map(|e| match e {
                crate::receive::Event::Active => Event::Active,
                crate::receive::Event::Progress { id, name, percent } => {
                    Event::Progress { id, name, percent }
                }
                crate::receive::Event::Arrived { id, rel, shelf } => {
                    Event::Arrived { id, rel, shelf }
                }
                crate::receive::Event::Refused { id, name, reason } => {
                    Event::Refused { id, name, reason }
                }
                crate::receive::Event::Sent => Event::Sent,
                crate::receive::Event::Closed { reason } => Event::Closed { reason },
            })
            .collect()
    }
}

/// A server that only does what it is told: for tests and `--screens-out`.
#[derive(Clone, Default)]
pub struct Script(Rc<RefCell<ScriptState>>);

#[derive(Default)]
struct ScriptState {
    no_wifi: bool,
    busy: Option<String>,
    events: Vec<Event>,
    started: Vec<Config>,
    running: usize,
}

impl Script {
    pub fn set_wifi(&self, on: bool) {
        self.0.borrow_mut().no_wifi = !on;
    }
    pub fn set_busy(&self, why: Option<&str>) {
        self.0.borrow_mut().busy = why.map(str::to_string);
    }
    /// The next `poll` returns this.
    pub fn send(&self, e: Event) {
        self.0.borrow_mut().events.push(e);
    }
    /// Sessions not dropped yet.
    pub fn running(&self) -> usize {
        self.0.borrow().running
    }
    /// Every start so far.
    pub fn started(&self) -> Vec<Config> {
        self.0.borrow().started.clone()
    }
}

impl Receiver for Script {
    fn wifi_address(&self) -> Option<Ipv4Addr> {
        (!self.0.borrow().no_wifi).then_some(Ipv4Addr::new(192, 0, 2, 24))
    }
    fn start(&self, config: Config) -> Result<Box<dyn Session>, StartError> {
        let mut s = self.0.borrow_mut();
        if let Some(why) = &s.busy {
            return Err(StartError::Busy(why.clone()));
        }
        s.events.clear();
        s.running += 1;
        let address = format!("{}:{}", config.addr, config.port);
        s.started.push(config);
        Ok(Box::new(ScriptSession {
            script: self.clone(),
            address,
        }))
    }
}

struct ScriptSession {
    script: Script,
    address: String,
}

impl Session for ScriptSession {
    fn url(&self) -> String {
        format!("http://{}/#4821", self.address)
    }
    fn address(&self) -> String {
        self.address.clone()
    }
    fn code(&self) -> String {
        "4821".to_string()
    }
    fn poll(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.script.0.borrow_mut().events)
    }
}

impl Drop for ScriptSession {
    fn drop(&mut self) {
        self.script.0.borrow_mut().running -= 1;
    }
}
