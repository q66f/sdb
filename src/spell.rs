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
            if let Some((aff_path, dic_path)) = Self::find_dict_paths(lang, &search_dirs)
                && let (Ok(aff), Ok(dic)) =
                    (fs::read_to_string(&aff_path), fs::read_to_string(&dic_path))
                && let Ok(dict) = spellbook::Dictionary::new(&aff, &dic)
            {
                dicts.push(dict);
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

        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| env::var(name).ok())
            .find(|value| !value.is_empty());
        if let Some(base) = locale
            .as_deref()
            .and_then(|value| value.split(['.', '@']).next())
            && !matches!(base, "" | "C" | "POSIX")
        {
            langs.push(base.to_string());
        }

        if !langs.iter().any(|lang| lang == "en_US") {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_dict(words: &[&str]) -> spellbook::Dictionary {
        let aff = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz'\n";
        let mut dic = format!("{}\n", words.len());
        for w in words {
            dic.push_str(w);
            dic.push('\n');
        }
        spellbook::Dictionary::new(aff, &dic).unwrap()
    }

    #[test]
    fn test_suggest_exact_order_and_cross_dict_dedup() {
        let d1 = make_dict(&["apple", "apply"]);
        let d2 = make_dict(&["apply", "ample"]);

        let checker = SpellChecker {
            dicts: vec![d1, d2],
        };

        let res = checker.suggest("appl");
        assert_eq!(res, vec!["apple", "apply", "ample"]);
    }

    #[test]
    fn test_suggest_typo_correction() {
        let checker = SpellChecker {
            dicts: vec![make_dict(&["apple", "banana"])],
        };
        let suggestions = checker.suggest("aplpe");
        assert_eq!(suggestions.first().map(String::as_str), Some("apple"));
    }

    #[test]
    fn test_find_dict_paths_fallback_logic() {
        let dirs = vec![PathBuf::from("/dummy/path")];
        assert_eq!(
            SpellChecker::find_dict_paths("non_existent_LANG", &dirs),
            None
        );
    }
}
