use std::env;
use std::io::{Write, stdout};
use std::process::{Command, Stdio};

use sdb::config::ConfigData;
use sdb::stardict::{Dictionary, SearchResult};
use sdb::utils::split_shell_words;

pub fn print_candidates(results: &[SearchResult], dicts: &[Dictionary]) {
    for (i, res) in results.iter().enumerate() {
        let display = if res.matched_word == res.real_word {
            res.matched_word.clone()
        } else {
            format!("{} -> {}", res.matched_word, res.real_word)
        };
        println!("{:2}: {display} [{}]", i, dicts[res.dict_idx].bookname);
    }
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
