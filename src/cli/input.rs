use std::env;
use std::io::stdin;
use std::path::{Path, PathBuf};

use rustyline::error::ReadlineError;
use rustyline::history::DefaultHistory;
use rustyline::{Config, Editor};

pub(super) struct QueryInput<'a> {
    patterns: std::slice::Iter<'a, String>,
    read_stdin: bool,
    pending: Option<String>,
    editor: Option<Editor<(), DefaultHistory>>,
    hist_file: PathBuf,
}

impl<'a> QueryInput<'a> {
    pub(super) fn new(patterns: &'a [String], interactive: bool) -> Self {
        let hist_file = resolve_hist_file();
        Self {
            patterns: patterns.iter(),
            read_stdin: patterns.is_empty(),
            pending: None,
            editor: if interactive {
                init_editor(&hist_file)
            } else {
                None
            },
            hist_file,
        }
    }

    pub(super) fn queue_query(&mut self, word: String) {
        self.record_history(&word);
        self.pending = Some(word);
    }

    pub(super) fn next_query(&mut self) -> Option<String> {
        if let Some(query) = self.pending.take() {
            return Some(query);
        }

        if let Some(pattern) = self.patterns.next() {
            let query = pattern.trim();
            self.record_history(query);
            return Some(query.to_string());
        }

        if self.read_stdin {
            return self.read_query();
        }

        None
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
                    Err(_) => return None,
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

    pub(super) fn read_selection(&mut self) -> Option<String> {
        let line = if let Some(editor) = self.editor.as_mut() {
            editor
                .readline("Select (Enter: 0, 1 3, 4-, *) or type new word: ")
                .ok()?
        } else {
            let mut line = String::new();
            if stdin().read_line(&mut line).ok()? == 0 {
                return None;
            }
            line
        };
        let choice = line.trim();
        Some(if choice.is_empty() { "0" } else { choice }.to_string())
    }

    fn record_history(&mut self, entry: &str) {
        if let Some(editor) = self.editor.as_mut() {
            let _ = editor.add_history_entry(entry);
        }
    }
}

impl Drop for QueryInput<'_> {
    fn drop(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            let _ = std::fs::create_dir_all(self.hist_file.parent().unwrap_or(Path::new(".")));
            let _ = editor.append_history(&self.hist_file);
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
    let mut history_file = std::fs::OpenOptions::new();
    history_file.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        history_file.mode(0o600);
    }
    let _ = history_file.open(hist_file);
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
