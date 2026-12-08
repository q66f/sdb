use regex::bytes::RegexBuilder;
use std::cmp::Reverse;
use std::collections::HashSet;

use sdb::config::ConfigData;
use sdb::spell::SpellChecker;
use sdb::stardict::{Dictionary, SearchResult};
use sdb::utils::normalize_word;

pub(super) struct SearchOutcome {
    pub results: Vec<SearchResult>,
    pub all_same: bool,
    pub miss_suggestions: Option<Vec<String>>,
    pub truncated: bool,
}

pub(super) fn search_word(
    word: &str,
    dicts: &[Dictionary],
    cfg: &ConfigData,
    spell_checker: &mut Option<SpellChecker>,
) -> Result<SearchOutcome, regex::Error> {
    let re = cfg
        .use_regex
        .then(|| {
            RegexBuilder::new(word)
                .case_insensitive(!cfg.strict_case)
                .build()
        })
        .transpose()?;

    let mut results = Vec::new();
    let truncated = lookup_into(word, dicts, cfg, re.as_ref(), &mut results);
    let missed = results.is_empty();
    let mut suggestions = Vec::new();

    if missed && !cfg.use_regex && !cfg.disable_spell {
        if spell_checker.is_none() {
            *spell_checker = SpellChecker::new().ok();
        }
        if let Some(checker) = spell_checker.as_ref() {
            for suggestion in checker.suggest(word).into_iter().take(15) {
                let before = results.len();
                lookup_into(&suggestion, dicts, cfg, None, &mut results);
                if results.len() > before {
                    suggestions.push(suggestion);
                }
            }
        }
    }

    let all_same = rank_and_dedup(&mut results, word);
    Ok(SearchOutcome {
        results,
        all_same,
        miss_suggestions: missed.then_some(suggestions),
        truncated,
    })
}

fn lookup_into(
    word: &str,
    dicts: &[Dictionary],
    cfg: &ConfigData,
    re: Option<&regex::bytes::Regex>,
    results: &mut Vec<SearchResult>,
) -> bool {
    let mut truncated = false;
    for target in build_search_targets(word, cfg) {
        for (idx, dict) in dicts.iter().enumerate() {
            let (matches, index_truncated) = dict.lookup_with_truncation(&target, re, idx, cfg);
            results.extend(matches);
            truncated |= index_truncated;
        }
    }
    truncated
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

fn rank_and_dedup(results: &mut Vec<SearchResult>, word: &str) -> bool {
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
    let mut seen = HashSet::new();
    items.retain(|item| {
        let result = &item.result;
        seen.insert((result.dict_idx, result.offset, result.size))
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
    fn dedup_keeps_distinct_ranges_at_the_same_offset() {
        let first = SearchResult {
            dict_idx: 0,
            matched_word: "alpha".into(),
            real_word: "alpha".into(),
            offset: 0,
            size: 3,
        };
        let mut results = vec![first.clone(), SearchResult { size: 6, ..first }];
        rank_and_dedup(&mut results, "alpha");
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn dedup_keeps_the_best_match_when_another_entry_sorts_between_duplicates() {
        let headword = SearchResult {
            dict_idx: 0,
            matched_word: "apple".to_string(),
            real_word: "apple".to_string(),
            offset: 50,
            size: 10,
        };
        let mut results = vec![
            SearchResult {
                matched_word: "fruit".to_string(),
                ..headword.clone()
            },
            SearchResult {
                dict_idx: 1,
                ..headword.clone()
            },
            headword,
        ];

        assert!(rank_and_dedup(&mut results, "apple"));
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].matched_word, "apple");
        assert_eq!(results[0].dict_idx, 0);
        assert_eq!(results[1].dict_idx, 1);
    }
}
