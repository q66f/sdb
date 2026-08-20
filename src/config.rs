use std::env;
use std::fmt;
use std::io::{IsTerminal, stdin, stdout};
use std::path::PathBuf;

use crate::utils::split_shell_words;

pub const USAGE: &str = "usage: sdb [-c dir] [-d dict] [-alrsuHS] [--] [pattern]\n\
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

pub fn print_usage(code: u8) {
    if code == 0 {
        println!("{USAGE}");
    } else {
        eprintln!("{USAGE}");
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Help,
    EmptyOption,
    OptionRequiresArg(char),
    UnknownOption(char),
}

impl ParseError {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Help => 0,
            Self::EmptyOption | Self::OptionRequiresArg(_) | Self::UnknownOption(_) => 2,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Help => write!(f, "{USAGE}"),
            Self::EmptyOption => write!(f, "{USAGE}"),
            Self::OptionRequiresArg(c) => {
                write!(f, "sdb: option requires an argument -- '{c}'\n{USAGE}")
            }
            Self::UnknownOption(c) => {
                write!(f, "sdb: unknown option -- '{c}'\n{USAGE}")
            }
        }
    }
}

impl std::error::Error for ParseError {}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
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

impl ConfigData {
    pub fn parse_from<I, S>(args: I) -> Result<Self, ParseError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut cfg = Self::default();
        let mut iter = args.into_iter().map(Into::into);

        while let Some(arg) = iter.next() {
            if arg == "--help" {
                return Err(ParseError::Help);
            }
            if arg == "--" {
                cfg.patterns.extend(iter);
                break;
            }
            if let Some(opts) = arg.strip_prefix('-') {
                if opts.is_empty() {
                    return Err(ParseError::EmptyOption);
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
                            let rest = chars.as_str();
                            let val = if !rest.is_empty() {
                                rest.to_string()
                            } else if let Some(next_arg) = iter.next() {
                                next_arg
                            } else {
                                return Err(ParseError::OptionRequiresArg(c));
                            };

                            if c == 'c' {
                                cfg.base_dir = Some(PathBuf::from(val));
                            } else {
                                cfg.filter_dicts.push(val);
                            }
                            break;
                        }
                        'h' => return Err(ParseError::Help),
                        _ => return Err(ParseError::UnknownOption(c)),
                    }
                }
            } else {
                cfg.patterns.push(arg);
            }
        }

        Ok(cfg)
    }

    pub fn parse_args() -> Self {
        let opts = env::var("SDB_OPTS").unwrap_or_default();
        let args = split_shell_words(&opts)
            .into_iter()
            .chain(env::args().skip(1));

        let mut cfg = match Self::parse_from(args) {
            Ok(cfg) => cfg,
            Err(err) => {
                let code = err.exit_code();
                if code == 0 {
                    println!("{err}");
                } else {
                    eprintln!("{err}");
                }
                std::process::exit(code as i32);
            }
        };

        cfg.is_tty = stdout().is_terminal();
        cfg.is_stdin_tty = stdin().is_terminal();
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_empty_args() {
        let cfg = ConfigData::parse_from(Vec::<&str>::new()).unwrap();
        assert_eq!(cfg, ConfigData::default());
        assert!(cfg.patterns.is_empty());
    }

    #[test]
    fn test_parse_all_boolean_flags() {
        let args = ["-a", "-l", "-r", "-s", "-u", "-H", "-S"];
        let cfg = ConfigData::parse_from(args).unwrap();
        assert!(cfg.accurate_accent);
        assert!(cfg.list_only);
        assert!(cfg.use_regex);
        assert!(cfg.strict_case);
        assert!(cfg.unicode_lower);
        assert!(cfg.disable_html);
        assert!(cfg.disable_spell);
    }

    #[test]
    fn test_parse_combined_flags_and_options() {
        let args = ["-alruHSs", "-ac/opt/stardict", "-ad", "dict1", "query"];
        let cfg = ConfigData::parse_from(args).unwrap();
        assert!(cfg.accurate_accent);
        assert!(cfg.list_only);
        assert!(cfg.use_regex);
        assert!(cfg.unicode_lower);
        assert!(cfg.disable_html);
        assert!(cfg.disable_spell);
        assert!(cfg.strict_case);
        assert_eq!(cfg.base_dir, Some(PathBuf::from("/opt/stardict")));
        assert_eq!(cfg.filter_dicts, vec!["dict1"]);
        assert_eq!(cfg.patterns, vec!["query"]);
    }

    #[test]
    fn test_parse_interleaved_positional_and_flags() {
        let args = ["word1", "-a", "word2", "-s", "word3"];
        let cfg = ConfigData::parse_from(args).unwrap();
        assert!(cfg.accurate_accent);
        assert!(cfg.strict_case);
        assert_eq!(cfg.patterns, vec!["word1", "word2", "word3"]);
    }

    #[test]
    fn test_parse_dash_dash_semantics() {
        let args = ["--", "-a", "--help", "-c", "word"];
        let cfg = ConfigData::parse_from(args).unwrap();
        assert!(!cfg.accurate_accent);
        assert_eq!(cfg.patterns, vec!["-a", "--help", "-c", "word"]);
    }

    #[test]
    fn test_parse_help_flag() {
        assert_eq!(
            ConfigData::parse_from(["-h"]).unwrap_err(),
            ParseError::Help
        );
        assert_eq!(
            ConfigData::parse_from(["--help"]).unwrap_err(),
            ParseError::Help
        );
        assert_eq!(
            ConfigData::parse_from(["-ah"]).unwrap_err(),
            ParseError::Help
        );
    }

    #[test]
    fn test_parse_empty_option_dash() {
        let err = ConfigData::parse_from(["-"]).unwrap_err();
        assert_eq!(err, ParseError::EmptyOption);
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn test_parse_missing_argument_variants() {
        let err_c = ConfigData::parse_from(["-c"]).unwrap_err();
        assert_eq!(err_c, ParseError::OptionRequiresArg('c'));
        assert_eq!(err_c.exit_code(), 2);

        let err_d = ConfigData::parse_from(["-a", "-d"]).unwrap_err();
        assert_eq!(err_d, ParseError::OptionRequiresArg('d'));
        assert_eq!(err_d.exit_code(), 2);

        let err_combo = ConfigData::parse_from(["-ac"]).unwrap_err();
        assert_eq!(err_combo, ParseError::OptionRequiresArg('c'));
        assert_eq!(err_combo.exit_code(), 2);
    }

    #[test]
    fn test_parse_unknown_option() {
        let err = ConfigData::parse_from(["-az"]).unwrap_err();
        assert_eq!(err, ParseError::UnknownOption('z'));
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn test_parse_error_display() {
        assert_eq!(format!("{}", ParseError::Help), USAGE);
        assert_eq!(format!("{}", ParseError::EmptyOption), USAGE);
        assert_eq!(
            format!("{}", ParseError::OptionRequiresArg('c')),
            format!("sdb: option requires an argument -- 'c'\n{USAGE}")
        );
        assert_eq!(
            format!("{}", ParseError::UnknownOption('x')),
            format!("sdb: unknown option -- 'x'\n{USAGE}")
        );
    }
}
