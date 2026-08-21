use regex::bytes::RegexBuilder;
use std::cmp::Reverse;

use sdb::config::ConfigData;
use sdb::spell::SpellChecker;
use sdb::stardict::{Dictionary, SearchResult};
use sdb::utils::normalize_word;

pub fn search_word(
    word: &str,
    dicts: &[Dictionary],
    cfg: &ConfigData,
    spell_checker: &mut Option<SpellChecker>,
) -> Option<Vec<SearchResult>> {
    let re = if cfg.use_regex {
        match RegexBuilder::new(word)
            .case_insensitive(!cfg.strict_case)
            .build()
        {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("Invalid regex: {e}");
                return None;
            }
        }
    } else {
        None
    };

    let search_targets = build_search_targets(word, cfg);
    let mut all_results = Vec::new();
    for target in &search_targets {
        for (idx, d) in dicts.iter().enumerate() {
            all_results.extend(d.lookup(target, re.as_ref(), idx, cfg));
        }
    }

    if all_results.is_empty() {
        if cfg.is_tty {
            println!("\x1b[1;31mNo matches found for '{word}'\x1b[0m");
        }

        if !cfg.use_regex && !cfg.disable_spell {
            if spell_checker.is_none() {
                *spell_checker = SpellChecker::new().ok();
            }
            if let Some(sp) = spell_checker.as_ref() {
                let suggestions = sp.suggest(word);
                let mut valid_sugs = Vec::new();

                for sug in suggestions.into_iter().take(15) {
                    let sug_targets = build_search_targets(&sug, cfg);
                    let mut found_in_dicts = false;

                    for target in &sug_targets {
                        for (idx, d) in dicts.iter().enumerate() {
                            let res = d.lookup(target, None, idx, cfg);
                            if !res.is_empty() {
                                all_results.extend(res);
                                found_in_dicts = true;
                            }
                        }
                    }

                    if found_in_dicts {
                        valid_sugs.push(sug);
                    }
                }

                if !valid_sugs.is_empty() && cfg.is_tty {
                    valid_sugs.sort_unstable_by_key(|a| a.to_lowercase());
                    valid_sugs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                    println!("\x1b[1;33mDid you mean: {}\x1b[0m", valid_sugs.join(", "));
                }
            }
        }
    }

    Some(all_results)
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct RankKey {
    is_norm_match: Reverse<bool>,
    real_lower: String,
    dict_idx: usize,
    offset: u64,
    is_exact_word: Reverse<bool>,
    is_exact_real: Reverse<bool>,
    matched_lower: String,
}

struct SearchSortItem {
    key: RankKey,
    result: SearchResult,
}

pub fn rank_and_dedup(results: &mut Vec<SearchResult>, word: &str) -> bool {
    if results.is_empty() {
        return false;
    }

    let w_eq = normalize_word(word, false, true);

    let mut items: Vec<SearchSortItem> = results
        .drain(..)
        .map(|r| {
            let is_norm_match = normalize_word(&r.matched_word, false, true) == w_eq;
            SearchSortItem {
                key: RankKey {
                    is_norm_match: Reverse(is_norm_match),
                    real_lower: r.real_word.to_lowercase(),
                    dict_idx: r.dict_idx,
                    offset: r.offset,
                    is_exact_word: Reverse(r.matched_word == word),
                    is_exact_real: Reverse(r.matched_word == r.real_word),
                    matched_lower: r.matched_word.to_lowercase(),
                },
                result: r,
            }
        })
        .collect();

    items.sort_unstable_by(|a, b| a.key.cmp(&b.key));
    items.dedup_by(|a, b| {
        a.result.dict_idx == b.result.dict_idx && a.result.offset == b.result.offset
    });

    let all_same = items.iter().all(|item| item.key.is_norm_match.0);
    *results = items.into_iter().map(|item| item.result).collect();
    all_same
}

fn build_search_targets(word: &str, cfg: &ConfigData) -> Vec<String> {
    if cfg.use_regex {
        return vec![word.to_string()];
    }
    let mut targets = Vec::with_capacity(2);
    let exact = normalize_word(word, true, cfg.unicode_lower);
    if !cfg.accurate_accent {
        let folded = normalize_word(word, false, cfg.unicode_lower);
        if folded != exact {
            targets.push(exact);
            targets.push(folded);
            return targets;
        }
    }
    targets.push(exact);
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rank_and_dedup_all_same_case_variants() {
        let mut results = vec![
            SearchResult {
                dict_idx: 0,
                matched_word: "src".to_string(),
                real_word: "src".to_string(),
                offset: 100,
                size: 10,
            },
            SearchResult {
                dict_idx: 0,
                matched_word: "SRC".to_string(),
                real_word: "SRC".to_string(),
                offset: 0,
                size: 10,
            },
        ];

        let all_same = rank_and_dedup(&mut results, "SRC");

        assert!(all_same);
        assert_eq!(results[0].matched_word, "SRC");
        assert_eq!(results[1].matched_word, "src");
    }

    #[test]
    fn test_rank_and_dedup_mixed_candidates_triggers_menu() {
        let mut results = vec![
            SearchResult {
                dict_idx: 1,
                matched_word: "apple".to_string(),
                real_word: "apple".to_string(),
                offset: 200,
                size: 10,
            },
            SearchResult {
                dict_idx: 0,
                matched_word: "APE".to_string(),
                real_word: "APE".to_string(),
                offset: 0,
                size: 10,
            },
            SearchResult {
                dict_idx: 0,
                matched_word: "appel".to_string(),
                real_word: "appel".to_string(),
                offset: 100,
                size: 10,
            },
        ];

        let all_same = rank_and_dedup(&mut results, "aplpe");

        assert!(!all_same);
        assert_eq!(results[0].matched_word, "APE");
        assert_eq!(results[1].matched_word, "appel");
        assert_eq!(results[2].matched_word, "apple");
    }

    #[test]
    fn test_rank_and_dedup_duplicate_removal() {
        let mut results = vec![
            SearchResult {
                dict_idx: 0,
                matched_word: "apple".to_string(),
                real_word: "apple".to_string(),
                offset: 50,
                size: 10,
            },
            SearchResult {
                dict_idx: 0,
                matched_word: "apple".to_string(),
                real_word: "apple".to_string(),
                offset: 50,
                size: 10,
            },
        ];

        let all_same = rank_and_dedup(&mut results, "apple");

        assert!(all_same);
        assert_eq!(results.len(), 1);
    }
}
