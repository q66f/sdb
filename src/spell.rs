use anyhow::Result;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;

pub struct SpellChecker {
    dicts: Vec<spellbook::Dictionary>,
}

impl SpellChecker {
    pub fn new() -> Result<Self> {
        let langs = Self::get_target_langs();
        let search_dirs = Self::resolve_search_dirs();
        let mut dicts = Vec::new();

        for lang in &langs {
            if let Some((aff_path, dic_path)) = Self::find_dict_paths(lang, &search_dirs) {
                if let (Ok(aff), Ok(dic)) =
                    (fs::read_to_string(&aff_path), fs::read_to_string(&dic_path))
                {
                    if let Ok(dict) = spellbook::Dictionary::new(&aff, &dic) {
                        dicts.push(dict);
                    }
                }
            }
        }

        if dicts.is_empty() {
            anyhow::bail!(
                "No Hunspell dictionaries found. Tried: {:?}. Consider installing hunspell-en-us.",
                langs
            );
        }

        Ok(Self { dicts })
    }

    pub fn suggest(&self, word: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut unique = Vec::new();
        let mut sugs = Vec::new();

        for dict in &self.dicts {
            sugs.clear();
            dict.suggest(word, &mut sugs);
            for s in sugs.drain(..) {
                if !seen.contains(&s) {
                    seen.insert(s.clone());
                    unique.push(s);
                }
            }
        }

        unique
    }

    fn get_target_langs() -> Vec<String> {
        if let Ok(env_langs) = env::var("SDB_LANG") {
            return env_langs
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }

        let mut langs = Vec::new();

        for env_var in &["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = env::var(env_var) {
                if let Some(base) = val.split('.').next() {
                    if !base.is_empty() && base != "C" && base != "POSIX" {
                        langs.push(base.to_string());
                        break;
                    }
                }
            }
        }

        if !langs.contains(&"en_US".to_string()) {
            langs.push("en_US".to_string());
        }

        langs
    }

    fn resolve_search_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();

        if let Ok(dicpath) = env::var("DICPATH") {
            dirs.extend(
                dicpath
                    .split(':')
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from),
            );
        }

        let local_share = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/share")
            });
        dirs.push(local_share.join("hunspell"));
        dirs.push(local_share.join("myspell"));

        if let Ok(data_dirs) = env::var("XDG_DATA_DIRS") {
            for d in data_dirs.split(':').filter(|s| !s.is_empty()) {
                let base = PathBuf::from(d);
                dirs.push(base.join("hunspell"));
                dirs.push(base.join("myspell"));
            }
        }

        dirs.push(PathBuf::from("/usr/share/hunspell"));
        dirs.push(PathBuf::from("/usr/share/myspell"));
        dirs.push(PathBuf::from("/usr/share/myspell/dicts"));
        dirs.push(PathBuf::from("/Library/Spelling"));

        dirs.retain(|d| d.exists());
        dirs
    }

    fn find_dict_paths(lang: &str, search_dirs: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
        for dir in search_dirs {
            let aff = dir.join(format!("{lang}.aff"));
            let dic = dir.join(format!("{lang}.dic"));
            if aff.exists() && dic.exists() {
                return Some((aff, dic));
            }

            if let Some((base, _)) = lang.split_once('_').or_else(|| lang.split_once('-')) {
                let aff_b = dir.join(format!("{base}.aff"));
                let dic_b = dir.join(format!("{base}.dic"));
                if aff_b.exists() && dic_b.exists() {
                    return Some((aff_b, dic_b));
                }
            }
        }

        None
    }
}
