pub mod discovery;
pub mod presenter;
pub mod search;

use std::env;
use std::io::stdin;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use discovery::discover_dictionaries;
use presenter::{display_results, parse_selection, print_candidates};
use rustyline::history::DefaultHistory;
use rustyline::{Config, Editor};
use sdb::config::ConfigData;
use sdb::spell::SpellChecker;
use search::{rank_and_dedup, search_word};

pub fn run() -> ExitCode {
    let cfg = ConfigData::parse_args();
    let dicts = discover_dictionaries(&cfg);

    if cfg.list_only {
        for d in &dicts {
            println!("{}\t(words: {})", d.bookname, d.idx.word_count);
        }
        return ExitCode::SUCCESS;
    }

    let hist_file = resolve_hist_file();
    let mut rl = init_editor(&cfg, &hist_file);
    let mut spell_checker: Option<SpellChecker> = None;
    let mut pattern_iter = cfg.patterns.iter();
    let mut next_query: Option<String> = None;

    let mut has_match = false;
    let mut has_error = false;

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

        let mut results = match search_word(&w, &dicts, &cfg, &mut spell_checker) {
            Some(res) => res,
            None => {
                has_error = true;
                continue;
            }
        };

        if results.is_empty() {
            continue;
        }

        has_match = true;
        let all_same = rank_and_dedup(&mut results, &w);

        if all_same || results.len() < 2 {
            display_results(results.iter(), &dicts, &cfg);
        } else if cfg.is_stdin_tty && cfg.is_tty {
            print_candidates(&results, &dicts);

            let choice_input = if let Some(editor) = rl.as_mut() {
                editor
                    .readline("Select (1 3, 4-, *) or type new word: ")
                    .unwrap_or_default()
            } else {
                let mut ci = String::new();
                let _ = stdin().read_line(&mut ci);
                ci
            };

            let s = choice_input.trim();
            if s == "*" {
                display_results(results.iter(), &dicts, &cfg);
            } else if s.is_empty() {
                continue;
            } else {
                let sel = parse_selection(s, results.len());
                if !sel.is_empty() {
                    display_results(sel.into_iter().map(|i| &results[i]), &dicts, &cfg);
                } else {
                    if let Some(editor) = rl.as_mut() {
                        let _ = editor.add_history_entry(s);
                        let _ = editor.append_history(&hist_file);
                    }
                    next_query = Some(s.to_string());
                }
            }
        } else {
            display_results(results.iter(), &dicts, &cfg);
        }
    }

    if let Some(editor) = rl.as_mut() {
        let _ = std::fs::create_dir_all(hist_file.parent().unwrap_or(Path::new(".")));
        let _ = editor.save_history(&hist_file);
    }

    if has_error {
        ExitCode::from(2)
    } else if has_match {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn init_editor(cfg: &ConfigData, hist_file: &Path) -> Option<Editor<(), DefaultHistory>> {
    if !cfg.is_stdin_tty || !cfg.is_tty {
        return None;
    }

    let hist_size = env::var("SDB_HISTSIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);

    let mut builder = Config::builder().auto_add_history(true);
    if let Ok(b) = builder.clone().max_history_size(hist_size) {
        builder = b;
    }

    let mut editor = Editor::<(), DefaultHistory>::with_config(builder.build()).ok()?;
    if let Some(parent) = hist_file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if !hist_file.exists() {
        let _ = std::fs::File::create(hist_file);
    }
    let _ = editor.load_history(hist_file);
    Some(editor)
}

fn resolve_hist_file() -> PathBuf {
    env::var_os("SDB_HISTFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let state_home = env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".local/state")
                });
            state_home.join("sdb").join("history")
        })
}
