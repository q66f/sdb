use anyhow::Result;
use std::env;
use std::fs;
use std::path::PathBuf;

pub struct SpellChecker {
    dicts: Vec<spellbook::Dictionary>,
}

impl SpellChecker {
    pub fn new() -> Result<Self> {
        let langs = Self::get_target_langs();
        let mut dicts = Vec::new();

        for lang in &langs {
            if let Some((aff_path, dic_path)) = Self::find_dict_paths(lang) {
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
        let mut all_suggestions = Vec::new();
        for dict in &self.dicts {
            let mut sugs = Vec::new();
            dict.suggest(word, &mut sugs);
            all_suggestions.extend(sugs);
        }

        let mut unique = Vec::new();
        for s in all_suggestions {
            if !unique.contains(&s) {
                unique.push(s);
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

    fn find_dict_paths(lang: &str) -> Option<(PathBuf, PathBuf)> {
        let search_dirs = vec![
            env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/share")
                })
                .join("hunspell"),
            PathBuf::from("/usr/share/hunspell"),
        ];

        for dir in &search_dirs {
            let aff = dir.join(format!("{}.aff", lang));
            let dic = dir.join(format!("{}.dic", lang));
            if aff.exists() && dic.exists() {
                return Some((aff, dic));
            }

            if lang.contains('_') {
                let base = lang.split('_').next().unwrap();
                let aff_b = dir.join(format!("{}.aff", base));
                let dic_b = dir.join(format!("{}.dic", base));
                if aff_b.exists() && dic_b.exists() {
                    return Some((aff_b, dic_b));
                }
            }
        }
        None
    }
}
