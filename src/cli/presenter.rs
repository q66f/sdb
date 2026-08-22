use std::env;
use std::io::{self, Write, stdout};
use std::process::{Command, Stdio};

use sdb::config::ConfigData;
use sdb::stardict::{Dictionary, SearchResult};
use sdb::utils::split_shell_words;

pub enum SelectionAction {
    Selected,
    FollowUp(String),
    Skipped,
}

pub fn write_candidates(
    out: &mut dyn Write,
    results: &[SearchResult],
    dicts: &[Dictionary],
) -> io::Result<()> {
    for (i, res) in results.iter().enumerate() {
        let display = if res.matched_word == res.real_word {
            &res.matched_word
        } else {
            &format!("{} -> {}", res.matched_word, res.real_word)
        };
        writeln!(out, "{:2}: {display} [{}]", i, dicts[res.dict_idx].bookname)?;
    }
    Ok(())
}

pub fn print_candidates(results: &[SearchResult], dicts: &[Dictionary]) {
    let mut out = stdout().lock();
    let _ = write_candidates(&mut out, results, dicts);
}

pub fn parse_selection(input: &str, max: usize) -> Vec<usize> {
    if max == 0 {
        return Vec::new();
    }
    let mut sel = Vec::new();
    let limit = max - 1;

    for part in input
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
    {
        if let Some((s_str, e_str)) = part.split_once('-') {
            if s_str.is_empty() && e_str.is_empty() {
                continue;
            }
            let s = if s_str.is_empty() {
                0
            } else {
                match s_str.parse::<usize>() {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            };
            let e = if e_str.is_empty() {
                limit
            } else {
                match e_str.parse::<usize>() {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            };
            if s < max && s <= e {
                for i in s..=e.min(limit) {
                    sel.push(i);
                }
            }
        } else if let Ok(n) = part.parse::<usize>()
            && n < max
        {
            sel.push(n);
        }
    }
    sel.sort_unstable();
    sel.dedup();
    sel
}

pub fn resolve_selection(
    results: &[SearchResult],
    dicts: &[Dictionary],
    cfg: &ConfigData,
    choice: &str,
) -> SelectionAction {
    if choice == "*" {
        display_results(results.iter(), dicts, cfg);
        SelectionAction::Selected
    } else if choice.is_empty() {
        SelectionAction::Skipped
    } else {
        let sel = parse_selection(choice, results.len());
        if !sel.is_empty() {
            display_results(sel.into_iter().map(|i| &results[i]), dicts, cfg);
            SelectionAction::Selected
        } else {
            SelectionAction::FollowUp(choice.to_string())
        }
    }
}

pub fn display_results<'a, I>(results: I, dicts: &[Dictionary], cfg: &ConfigData)
where
    I: Iterator<Item = &'a SearchResult>,
{
    let mut pager = if cfg.is_tty {
        let pager_cmd = env::var("SDB_PAGER")
            .or_else(|_| env::var("PAGER"))
            .unwrap_or_else(|_| "less -R -F -X".to_string());
        let mut parts = split_shell_words(&pager_cmd).into_iter();
        if let Some(cmd) = parts.next() {
            Command::new(cmd)
                .args(parts)
                .stdin(Stdio::piped())
                .spawn()
                .ok()
        } else {
            None
        }
    } else {
        None
    };

    {
        let mut out: Box<dyn Write> = match pager.as_mut() {
            Some(child) => Box::new(child.stdin.take().unwrap()),
            None => Box::new(stdout().lock()),
        };
        for res in results {
            dicts[res.dict_idx].print(res, cfg, &mut *out);
        }
        let _ = out.flush();
    }

    if let Some(mut child) = pager {
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_selection_discrete_and_ranges() {
        let total = 8;
        assert_eq!(parse_selection("1 3", total), vec![1, 3]);
        assert_eq!(parse_selection("0-5", total), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(parse_selection("1, 3, 5-7", total), vec![1, 3, 5, 6, 7]);
        assert_eq!(parse_selection("6-", total), vec![6, 7]);
        assert_eq!(parse_selection("-2", total), vec![0, 1, 2]);
    }

    #[test]
    fn test_parse_selection_out_of_bounds_and_invalid() {
        let total = 8;
        assert_eq!(parse_selection("10 12", total), Vec::<usize>::new());
        assert_eq!(parse_selection("8-10", total), Vec::<usize>::new());
        assert_eq!(parse_selection("apple", total), Vec::<usize>::new());
        assert_eq!(parse_selection("", total), Vec::<usize>::new());
        assert_eq!(parse_selection("*", total), Vec::<usize>::new());
        assert_eq!(parse_selection("-", total), Vec::<usize>::new());
    }

    #[test]
    fn test_write_candidates_format() {
        let dicts = vec![
            Dictionary {
                bookname: "DictA".to_string(),
                ..Default::default()
            },
            Dictionary {
                bookname: "DictB".to_string(),
                ..Default::default()
            },
        ];

        let results = vec![
            SearchResult {
                dict_idx: 0,
                matched_word: "APE".to_string(),
                real_word: "APE".to_string(),
                offset: 0,
                size: 0,
            },
            SearchResult {
                dict_idx: 1,
                matched_word: "ape".to_string(),
                real_word: "ape".to_string(),
                offset: 10,
                size: 0,
            },
            SearchResult {
                dict_idx: 0,
                matched_word: "apples".to_string(),
                real_word: "apple".to_string(),
                offset: 20,
                size: 0,
            },
        ];

        let mut buf = Vec::new();
        write_candidates(&mut buf, &results, &dicts).unwrap();
        let output = String::from_utf8(buf).unwrap();
        let expected = " 0: APE [DictA]\n 1: ape [DictB]\n 2: apples -> apple [DictA]\n";
        assert_eq!(output, expected);
    }
}
