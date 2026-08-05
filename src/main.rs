mod dictzip;
mod render;
mod spell;
mod stardict;
mod utils;

use anyhow::Result;
use regex::bytes::RegexBuilder;
use rustyline::{Config, Editor, history::DefaultHistory};
use std::env;
use std::io::{IsTerminal, Write, stdin, stdout};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use crate::stardict::{Dictionary, SearchResult};
use crate::utils::normalize_word;

#[derive(Default)]
pub struct ConfigData {
    pub accurate_accent: bool,
    pub strict_case: bool,
    pub unicode_lower: bool,
    pub list_only: bool,
    pub use_regex: bool,
    pub disable_html: bool,
    pub disable_spell: bool,
    pub is_tty: bool,
    pub is_stdin_tty: bool,
    pub base_dir: Option<PathBuf>,
    pub filter_dicts: Vec<String>,
    pub patterns: Vec<String>,
}

fn usage(code: u8) -> ! {
    let msg = "usage: sdb [-c dir] [-d dict] [-alrsuHS] [--] [pattern]\n\
         \x20   -c dir  Use dictionaries in given dir.\n\
         \x20   -d dict Use the given dictionary.\n\
         \x20   -a      Accurate accent matching.\n\
         \x20   -l      List available dictionaries.\n\
         \x20   -r      Use regex matching.\n\
         \x20   -s      Strict case matching.\n\
         \x20   -u      Unicode case lowercasing.\n\
         \x20   -H      Disable HTML rendering.\n\
         \x20   -S      Disable spell checking.\n\
         \x20   -h      Show this help message.\n\
         \x20   --      Stop option parsing.";

    if code == 0 {
        println!("{msg}");
    } else {
        eprintln!("{msg}");
    }
    std::process::exit(code as i32);
}

fn parse_args() -> ConfigData {
    let mut cfg = ConfigData {
        is_tty: stdout().is_terminal(),
        is_stdin_tty: stdin().is_terminal(),
        ..Default::default()
    };

    let mut args_vec: Vec<String> = vec![env::args().next().unwrap_or_else(|| "sdb".to_string())];

    if let Ok(opts) = env::var("SDB_OPTS") {
        args_vec.extend(opts.split_whitespace().map(String::from));
    }
    args_vec.extend(env::args().skip(1));

    let mut args = args_vec.into_iter().skip(1);

    while let Some(arg) = args.next() {
        if arg == "--help" {
            usage(0);
        }
        if arg == "--" {
            cfg.patterns.extend(args);
            break;
        }
        if let Some(opts) = arg.strip_prefix('-') {
            if opts.is_empty() {
                usage(2);
            }
            let mut chars = opts.chars();
            while let Some(c) = chars.next() {
                match c {
                    'a' => cfg.accurate_accent = true,
                    'l' => cfg.list_only = true,
                    'r' => cfg.use_regex = true,
                    's' => cfg.strict_case = true,
                    'u' => cfg.unicode_lower = true,
                    'H' => cfg.disable_html = true,
                    'S' => cfg.disable_spell = true,
                    'c' | 'd' => {
                        let val = if !chars.as_str().is_empty() {
                            chars.as_str().to_string()
                        } else if let Some(next_arg) = args.next() {
                            next_arg
                        } else {
                            eprintln!("sdb: option requires an argument -- '{}'", c);
                            usage(2);
                        };

                        if c == 'c' {
                            cfg.base_dir = Some(PathBuf::from(val));
                        } else {
                            cfg.filter_dicts.push(val);
                        }
                        break;
                    }
                    'h' => usage(0),
                    _ => {
                        eprintln!("sdb: unknown option -- '{}'", c);
                        usage(2);
                    }
                }
            }
        } else {
            cfg.patterns.push(arg);
        }
    }
    cfg
}

fn parse_selection(input: &str, max: usize) -> Vec<usize> {
    let mut sel = Vec::new();
    for part in input.split(|c: char| c.is_whitespace() || c == ',') {
        if part.is_empty() {
            continue;
        }
        if let Some((s_str, e_str)) = part.split_once('-') {
            if let (Ok(s), Ok(e)) = (s_str.parse::<usize>(), e_str.parse::<usize>()) {
                for i in s..=e.min(max.saturating_sub(1)) {
                    sel.push(i);
                }
            }
        } else if let Ok(n) = part.parse::<usize>() {
            if n < max {
                sel.push(n);
            }
        }
    }
    sel
}

fn display_results<'a, I>(results: I, dicts: &[Dictionary], cfg: &ConfigData)
where
    I: Iterator<Item = &'a SearchResult>,
{
    let mut pager = if cfg.is_tty {
        let pager_cmd = env::var("SDB_PAGER")
            .or_else(|_| env::var("PAGER"))
            .unwrap_or_else(|_| "less -R -F -X".to_string());
        Command::new("sh")
            .arg("-c")
            .arg(&pager_cmd)
            .stdin(Stdio::piped())
            .spawn()
            .ok()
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

fn main() -> ExitCode {
    match run() {
        Ok(0) => ExitCode::SUCCESS,
        Ok(1) => ExitCode::from(1),
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("sdb error: {e}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<u8> {
    let cfg = parse_args();
    let paths = cfg.base_dir.clone().map(|b| vec![b]).unwrap_or_else(|| {
        let mut p = Vec::new();
        if let Ok(dir) = env::var("STARDICT_DATA_DIR") {
            p.push(PathBuf::from(dir).join("dic"));
        } else if cfg!(unix) {
            if let Ok(xdg) = env::var("XDG_DATA_HOME") {
                let base = PathBuf::from(xdg);
                p.push(base.join("stardict/dic"));
                p.push(base.join("sdb/dic"));
            } else if let Ok(h) = env::var("HOME") {
                let base = PathBuf::from(h);
                p.push(base.join(".local/share/stardict/dic"));
                p.push(base.join(".local/share/sdb/dic"));
            }
            if let Ok(dirs) = env::var("XDG_DATA_DIRS") {
                for d in dirs.split(':').filter(|s| !s.is_empty()) {
                    let base = PathBuf::from(d);
                    p.push(base.join("stardict/dic"));
                    p.push(base.join("sdb/dic"));
                }
            } else {
                p.extend([
                    PathBuf::from("/usr/share/stardict/dic"),
                    PathBuf::from("/usr/share/sdb/dic"),
                ]);
            }
        }
        p
    });

    let mut dicts = Vec::new();
    let mut stack: Vec<_> = paths.into_iter().filter(|p| p.exists()).collect();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            if let Ok(e) = std::fs::read_dir(path) {
                stack.extend(e.flatten().map(|e| e.path()));
            }
        } else if path.extension().is_some_and(|e| e == "ifo") {
            if let Ok(Some(d)) = Dictionary::load(&path, &cfg) {
                dicts.push(d);
            }
        }
    }

    dicts.sort_unstable_by(|a, b| a.bookname.to_lowercase().cmp(&b.bookname.to_lowercase()));

    if cfg.list_only {
        for d in &dicts {
            println!("{}\t(words: {})", d.bookname, d.idx.word_count);
        }
        return Ok(0);
    }

    let mut has_match = false;
    let mut has_error = false;

    let hist_size = env::var("SDB_HISTSIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);

    let hist_file = env::var_os("SDB_HISTFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let state_home = env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/state")
                });
            state_home.join("sdb").join("history")
        });

    let mut rl = if cfg.is_stdin_tty && cfg.is_tty {
        let mut builder = Config::builder().auto_add_history(true);
        if let Ok(b) = builder.clone().max_history_size(hist_size) {
            builder = b;
        }
        let rl_config = builder.build();

        let mut editor = Editor::<(), DefaultHistory>::with_config(rl_config).ok();
        if let Some(e) = editor.as_mut() {
            if let Some(parent) = hist_file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if !hist_file.exists() {
                let _ = std::fs::File::create(&hist_file);
            }
            let _ = e.load_history(&hist_file);
        }
        editor
    } else {
        None
    };

    let mut spell_checker: Option<spell::SpellChecker> = None;
    let mut pattern_iter = cfg.patterns.iter();

    let mut next_query: Option<String> = None;

    loop {
        let w = if let Some(query) = next_query.take() {
            query
        } else if let Some(p) = pattern_iter.next() {
            let p = p.trim();
            if let Some(editor) = rl.as_mut() {
                let _ = editor.add_history_entry(p);
                let _ = editor.append_history(&hist_file);
            }
            p.to_string()
        } else if cfg.patterns.is_empty() {
            if let Some(editor) = rl.as_mut() {
                match editor.readline("> ") {
                    Ok(line) => {
                        let t = line.trim();
                        if t.is_empty() {
                            continue;
                        }
                        let _ = editor.append_history(&hist_file);
                        t.to_string()
                    }
                    _ => break,
                }
            } else {
                let mut input = String::new();
                if stdin().read_line(&mut input).unwrap_or(0) == 0 {
                    break;
                }
                let t = input.trim();
                if t.is_empty() {
                    continue;
                }
                t.to_string()
            }
        } else {
            break;
        };

        let re = if cfg.use_regex {
            match RegexBuilder::new(&w)
                .case_insensitive(!cfg.strict_case)
                .build()
            {
                Ok(r) => Some(r),
                Err(e) => {
                    eprintln!("Invalid regex: {e}");
                    has_error = true;
                    continue;
                }
            }
        } else {
            None
        };

        let mut search_targets = Vec::new();
        if cfg.use_regex {
            search_targets.push(w.clone());
        } else {
            let exact = normalize_word(&w, true, cfg.unicode_lower);
            search_targets.push(exact.clone());
            if !cfg.accurate_accent {
                let folded = normalize_word(&w, false, cfg.unicode_lower);
                if folded != exact {
                    search_targets.push(folded);
                }
            }
        }

        let mut all_results = Vec::new();
        for target in &search_targets {
            for (idx, d) in dicts.iter().enumerate() {
                all_results.extend(d.lookup(target, re.as_ref(), idx, &cfg));
            }
        }

        if all_results.is_empty() {
            if cfg.is_tty {
                println!("\x1b[1;31mNo matches found for '{w}'\x1b[0m");
            }

            if !cfg.use_regex && !cfg.disable_spell {
                if spell_checker.is_none() {
                    spell_checker = spell::SpellChecker::new().ok();
                }
                if let Some(sp) = &spell_checker {
                    let suggestions = sp.suggest(&w);
                    let mut valid_sugs = Vec::new();

                    for sug in suggestions.into_iter().take(15) {
                        let sug_exact = normalize_word(&sug, true, cfg.unicode_lower);
                        let mut sug_targets = vec![sug_exact.clone()];
                        if !cfg.accurate_accent {
                            let sug_folded = normalize_word(&sug, false, cfg.unicode_lower);
                            if sug_folded != sug_exact {
                                sug_targets.push(sug_folded);
                            }
                        }

                        let mut found_in_dicts = false;
                        for target in &sug_targets {
                            for (idx, d) in dicts.iter().enumerate() {
                                let res = d.lookup(target, None, idx, &cfg);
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
                        valid_sugs.sort_unstable_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
                        valid_sugs.dedup();
                        println!("\x1b[1;33mDid you mean: {}\x1b[0m", valid_sugs.join(", "));
                    }
                }
            }
        }

        if all_results.is_empty() {
            continue;
        }

        has_match = true;

        let w_eq = normalize_word(&w, false, true);

        all_results.sort_unstable_by(|a, b| {
            let a_eq = normalize_word(&a.matched_word, false, true) == w_eq;
            let b_eq = normalize_word(&b.matched_word, false, true) == w_eq;

            b_eq.cmp(&a_eq)
                .then_with(|| a.real_word.to_lowercase().cmp(&b.real_word.to_lowercase()))
                .then_with(|| a.dict_idx.cmp(&b.dict_idx))
                .then_with(|| a.offset.cmp(&b.offset))
                .then_with(|| (b.matched_word == w).cmp(&(a.matched_word == w)))
                .then_with(|| (b.matched_word == b.real_word).cmp(&(a.matched_word == a.real_word)))
                .then_with(|| {
                    a.matched_word
                        .to_lowercase()
                        .cmp(&b.matched_word.to_lowercase())
                })
        });

        all_results.dedup_by(|a, b| a.dict_idx == b.dict_idx && a.offset == b.offset);

        let all_same = all_results
            .iter()
            .all(|r| normalize_word(&r.matched_word, false, true) == w_eq);

        if all_same || all_results.len() < 2 {
            display_results(all_results.iter(), &dicts, &cfg);
        } else if cfg.is_stdin_tty && cfg.is_tty {
            for (i, res) in all_results.iter().enumerate() {
                let display = if res.matched_word == res.real_word {
                    res.matched_word.clone()
                } else {
                    format!("{} -> {}", res.matched_word, res.real_word)
                };
                println!("{:2}: {display} [{}]", i, dicts[res.dict_idx].bookname);
            }

            let choice_input = if let Some(editor) = rl.as_mut() {
                editor
                    .readline("Select (1 3, 0-5, *) or type new word: ")
                    .unwrap_or_default()
            } else {
                let mut ci = String::new();
                let _ = stdin().read_line(&mut ci);
                ci
            };

            let s = choice_input.trim();
            if s == "*" {
                display_results(all_results.iter(), &dicts, &cfg);
            } else if s.is_empty() {
                continue;
            } else {
                let sel = parse_selection(s, all_results.len());
                if !sel.is_empty() {
                    display_results(sel.into_iter().map(|i| &all_results[i]), &dicts, &cfg);
                } else {
                    if let Some(editor) = rl.as_mut() {
                        let _ = editor.add_history_entry(s);
                        let _ = editor.append_history(&hist_file);
                    }
                    next_query = Some(s.to_string());
                }
            }
        } else {
            display_results(all_results.iter(), &dicts, &cfg);
        }
    }

    if let Some(editor) = rl.as_mut() {
        let _ = std::fs::create_dir_all(hist_file.parent().unwrap_or(Path::new(".")));
        let _ = editor.save_history(&hist_file);
    }

    if has_error {
        Ok(2)
    } else if has_match {
        Ok(0)
    } else {
        Ok(1)
    }
}
