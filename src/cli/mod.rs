mod discovery;
mod input;
mod presenter;
mod search;

use std::process::ExitCode;

use discovery::discover_dictionaries;
use input::QueryInput;
use presenter::{display_results, print_candidates, print_search_miss, resolve_selection};
use sdb::config::ConfigData;
use sdb::spell::SpellChecker;
use sdb::stardict::REGEX_MATCH_LIMIT;
use search::{SearchOutcome, search_word};

pub fn run() -> ExitCode {
    let cfg = ConfigData::parse_args();
    let dicts = discover_dictionaries(&cfg);

    if cfg.list_only {
        for d in &dicts {
            println!("{}\t(words: {})", d.bookname, d.idx.word_count);
        }
        return ExitCode::SUCCESS;
    }

    let is_interactive = cfg.is_tty && cfg.is_stdin_tty;
    let mut input = QueryInput::new(&cfg.patterns, is_interactive);
    let mut spell_checker: Option<SpellChecker> = None;
    let mut state = SessionState::default();

    while let Some(w) = input.next_query() {
        let (results, all_same) = match search_word(&w, &dicts, &cfg, &mut spell_checker) {
            Ok(SearchOutcome {
                results,
                all_same,
                miss_suggestions,
                truncated,
            }) => {
                if truncated {
                    eprintln!("Regex results truncated to {REGEX_MATCH_LIMIT} matches per index.");
                }
                if cfg.is_tty
                    && let Some(suggestions) = miss_suggestions
                {
                    print_search_miss(&w, suggestions);
                }
                (results, all_same)
            }
            Err(err) => {
                eprintln!("Invalid regex: {err}");
                state.record_error();
                continue;
            }
        };

        if results.is_empty() {
            continue;
        }

        let output = if all_same || results.len() < 2 || !is_interactive {
            display_results(results.iter(), &dicts, &cfg).map(|printed| (printed, None))
        } else {
            print_candidates(&results, &dicts);
            let Some(choice) = input.read_selection() else {
                continue;
            };
            resolve_selection(&results, &dicts, &cfg, choice)
        };
        match output {
            Ok((printed, next)) => {
                state.has_match |= printed;
                if let Some(next) = next {
                    input.queue_query(next);
                }
            }
            Err(err) => {
                eprintln!("Cannot display definition: {err}");
                state.record_error();
            }
        }
    }

    state.exit_code()
}

#[derive(Default)]
struct SessionState {
    has_match: bool,
    has_error: bool,
}

impl SessionState {
    fn record_error(&mut self) {
        self.has_error = true;
    }

    fn exit_code(self) -> ExitCode {
        if self.has_error {
            ExitCode::from(2)
        } else if self.has_match {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        }
    }
}
