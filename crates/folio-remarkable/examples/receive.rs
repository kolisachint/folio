//! Runs an "Add books" session on this computer, with a temporary folder:
//! `cargo run -p folio-remarkable --example receive`. Ctrl-C ends it.

use std::net::Ipv4Addr;
use std::time::Duration;

use folio_remarkable::receive::{start, Config, Event};

fn main() {
    let dir = tempfile::tempdir().expect("temporary folder");
    for shelf in ["Hindi/Stories", "English"] {
        std::fs::create_dir_all(dir.path().join("books").join(shelf)).expect("shelf");
    }
    let mut session = start(Config {
        out: None,
        root: dir.path().to_path_buf(),
        addr: Ipv4Addr::LOCALHOST,
        port: 8080,
    })
    .expect("start");
    println!("folder  {}", dir.path().display());
    println!("scan    {}", session.url());
    println!(
        "open    http://{}  code {}",
        session.address(),
        session.code()
    );
    loop {
        for e in session.poll() {
            println!("{e:?}");
            if matches!(e, Event::Closed { .. }) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
