pub mod discovery;
pub mod presenter;
pub mod search;

use std::env;
use std::io::stdin;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use discovery::discover_dictionaries;
use presenter::{SelectionAction, display_results, print_candidates, resolve_selection};
use rustyline::error::ReadlineError;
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

    let mut input = InputHandler::new(&cfg);
    let mut query_source = QuerySource::new(&cfg.patterns);
    let mut spell_checker: Option<SpellChecker> = None;
    let mut state = SessionState::default();

    while let Some(w) = query_source.next_query(&mut input) {
        let mut results = match search_word(&w, &dicts, &cfg, &mut spell_checker) {
            Some(res) => res,
            None => {
                state.record_error();
                continue;
            }
        };

        if results.is_empty() {
            continue;
        }

        state.record_match();
        let all_same = rank_and_dedup(&mut results, &w);

        if all_same || results.len() < 2 || !input.is_interactive {
            display_results(results.iter(), &dicts, &cfg);
        } else {
            print_candidates(&results, &dicts);
            let choice = input.read_selection().unwrap_or_default();
            match resolve_selection(&results, &dicts, &cfg, choice.trim()) {
                SelectionAction::Selected | SelectionAction::Skipped => {}
                SelectionAction::FollowUp(next) => {
                    input.record_history(&next);
                    query_source.queue_query(next);
                }
            }
        }
    }

    state.exit_code()
}

struct QuerySource<'a> {
    args_iter: std::slice::Iter<'a, String>,
    has_cli_patterns: bool,
    pending: Option<String>,
}

impl<'a> QuerySource<'a> {
    fn new(patterns: &'a [String]) -> Self {
        Self {
            args_iter: patterns.iter(),
            has_cli_patterns: !patterns.is_empty(),
            pending: None,
        }
    }

    fn queue_query(&mut self, word: String) {
        self.pending = Some(word);
    }

    fn next_query(&mut self, input: &mut InputHandler) -> Option<String> {
        if let Some(query) = self.pending.take() {
            return Some(query);
        }

        if let Some(p) = self.args_iter.next() {
            let trimmed = p.trim();
            input.record_history(trimmed);
            return Some(trimmed.to_string());
        }

        if self.has_cli_patterns {
            return None;
        }

        input.read_query()
    }
}

struct InputHandler {
    editor: Option<Editor<(), DefaultHistory>>,
    hist_file: PathBuf,
    pub is_interactive: bool,
}

impl InputHandler {
    fn new(cfg: &ConfigData) -> Self {
        let hist_file = resolve_hist_file();
        let is_interactive = cfg.is_stdin_tty && cfg.is_tty;
        let editor = if is_interactive {
            init_editor(&hist_file)
        } else {
            None
        };
        Self {
            editor,
            hist_file,
            is_interactive,
        }
    }

    fn read_query(&mut self) -> Option<String> {
        if let Some(editor) = self.editor.as_mut() {
            loop {
                match editor.readline("> ") {
                    Ok(line) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let _ = editor.add_history_entry(trimmed);
                        return Some(trimmed.to_string());
                    }
                    Err(ReadlineError::Interrupted) => continue,
                    Err(ReadlineError::Eof) | Err(_) => return None,
                }
            }
        } else {
            let mut input = String::new();
            while stdin().read_line(&mut input).unwrap_or(0) > 0 {
                let trimmed = input.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
                input.clear();
            }
            None
        }
    }

    fn read_selection(&mut self) -> Option<String> {
        if let Some(editor) = self.editor.as_mut() {
            match editor.readline("Select (1 3, 4-, *) or type new word: ") {
                Ok(line) => Some(line.trim().to_string()),
                Err(ReadlineError::Interrupted) => Some(String::new()),
                Err(ReadlineError::Eof) | Err(_) => None,
            }
        } else {
            let mut input = String::new();
            if stdin().read_line(&mut input).unwrap_or(0) == 0 {
                None
            } else {
                Some(input.trim().to_string())
            }
        }
    }

    fn record_history(&mut self, entry: &str) {
        if let Some(editor) = self.editor.as_mut() {
            let _ = editor.add_history_entry(entry);
        }
    }
}

impl Drop for InputHandler {
    fn drop(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            let _ = std::fs::create_dir_all(self.hist_file.parent().unwrap_or(Path::new(".")));
            let _ = editor.save_history(&self.hist_file);
        }
    }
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

fn init_editor(hist_file: &Path) -> Option<Editor<(), DefaultHistory>> {
    let hist_size = env::var("SDB_HISTSIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);

    let mut builder = Config::builder().auto_add_history(false);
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
