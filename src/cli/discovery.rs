use std::env;
use std::fs;
use std::path::PathBuf;

use sdb::config::ConfigData;
use sdb::stardict::Dictionary;

pub fn discover_dictionaries(cfg: &ConfigData) -> Vec<Dictionary> {
    let paths = cfg.base_dir.clone().map(|b| vec![b]).unwrap_or_else(|| {
        let mut p = Vec::new();
        if let Ok(dir) = env::var("STARDICT_DATA_DIR") {
            p.push(PathBuf::from(dir).join("dic"));
        } else if cfg!(unix) {
            if let Ok(xdg) = env::var("XDG_DATA_HOME") {
                let base = PathBuf::from(xdg);
                p.push(base.join("stardict/dic"));
            } else if let Ok(h) = env::var("HOME") {
                let base = PathBuf::from(h);
                p.push(base.join(".local/share/stardict/dic"));
            }
            if let Ok(dirs) = env::var("XDG_DATA_DIRS") {
                for d in dirs.split(':').filter(|s| !s.is_empty()) {
                    let base = PathBuf::from(d);
                    p.push(base.join("stardict/dic"));
                }
            } else {
                p.push(PathBuf::from("/usr/share/stardict/dic"));
            }
        }
        p
    });

    let mut dicts = Vec::new();
    let mut stack: Vec<_> = paths.into_iter().filter(|p| p.exists()).collect();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(e) = fs::read_dir(path) {
                stack.extend(e.flatten().map(|e| e.path()));
            }
        } else if path.extension().is_some_and(|e| e == "ifo") {
            if let Ok(Some(d)) = Dictionary::load(&path, cfg) {
                dicts.push(d);
            }
        }
    }

    dicts.sort_by_cached_key(|d| d.bookname.to_lowercase());
    dicts
}
