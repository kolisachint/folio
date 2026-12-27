//! `state/games.json`: for each game the level, the games won and played,
//! whether how to play was shown, and the game that waits. Written like
//! `state.json`. A file that is broken or of another version means a fresh
//! start; it is set aside.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::state::{read_or_set_aside, set_aside};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub level: u8,
    pub wins: u32,
    pub plays: u32,
    /// The best score, when the game has scores.
    pub best: u32,
    /// How to play was shown.
    pub seen: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save: Option<Value>,
}

#[derive(Serialize, Deserialize)]
struct File {
    v: u32,
    #[serde(default)]
    games: BTreeMap<String, Record>,
    /// The group shown on the Games page.
    #[serde(default)]
    tab: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Store {
    /// The group shown on the Games page: `games::Tab::index`.
    pub tab: u8,
    games: BTreeMap<String, Record>,
}

fn path(root: &Path) -> PathBuf {
    root.join("state").join("games.json")
}

impl Store {
    pub fn load(root: &Path) -> Store {
        let path = path(root);
        let Some(bytes) = read_or_set_aside(&path) else {
            return Store::default();
        };
        match serde_json::from_slice::<File>(&bytes) {
            Ok(f) if f.v == 1 => Store {
                tab: f.tab,
                games: f.games,
            },
            _ => {
                set_aside(&path);
                Store::default()
            }
        }
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        let dir = root.join("state");
        fs::create_dir_all(&dir)?;
        let file = File {
            v: 1,
            tab: self.tab,
            games: self.games.clone(),
        };
        let data =
            serde_json::to_vec(&file).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = dir.join(format!("games.json.tmp{}", std::process::id()));
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path(root))
    }

    pub fn record(&self, id: &str) -> Record {
        self.games.get(id).cloned().unwrap_or_default()
    }

    pub fn record_mut(&mut self, id: &str) -> &mut Record {
        self.games.entry(id.to_string()).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn what_is_saved_comes_back() {
        let d = tempdir().unwrap();
        assert_eq!(Store::load(d.path()), Store::default());
        let mut s = Store::default();
        let r = s.record_mut("four");
        (r.level, r.wins, r.plays, r.seen) = (2, 3, 5, true);
        r.save = Some(serde_json::json!({"cells": [0, 1]}));
        s.tab = 2;
        s.save(d.path()).unwrap();
        assert_eq!(Store::load(d.path()), s);
        assert_eq!(fs::read_dir(d.path().join("state")).unwrap().count(), 1);
    }

    #[test]
    fn a_broken_or_unknown_file_is_a_fresh_start() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("state")).unwrap();
        for bad in [
            "{ nonsense",
            "",
            "[1,2]",
            r#"{"v":9}"#,
            r#"{"v":1,"games":3}"#,
        ] {
            fs::write(path(d.path()), bad).unwrap();
            assert_eq!(Store::load(d.path()), Store::default(), "{bad}");
            assert!(!path(d.path()).exists(), "set aside");
        }
        let later = r#"{"v":1,"new":1,"games":{"four":{"wins":2,"stars":4},"chess":{}}}"#;
        fs::write(path(d.path()), later).unwrap();
        assert_eq!(Store::load(d.path()).record("four").wins, 2);
    }
}
