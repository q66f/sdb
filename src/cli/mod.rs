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
            }) => {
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

        state.record_match();

        if all_same || results.len() < 2 || !is_interactive {
            display_results(results.iter(), &dicts, &cfg);
        } else {
            print_candidates(&results, &dicts);
            if let Some(choice) = input.read_selection()
                && let Some(next) = resolve_selection(&results, &dicts, &cfg, choice)
            {
                input.queue_query(next);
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
    fn record_match(&mut self) {
        self.has_match = true;
    }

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
