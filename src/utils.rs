use memmap2::Mmap;
use std::{cmp::Ordering, fs::File, path::Path};

pub const LATIN1_FOLD: &[u8; 64] =
    b"AAAAAAACEEEEIIIIDNOOOOO\0OUUUUY\0\0aaaaaaaceeeeiiiidnooooo\0ouuuuy\0y";

pub fn try_mmap_file(path: &Path) -> Result<Mmap, std::io::Error> {
    unsafe { Mmap::map(&File::open(path)?) }
}

pub fn compare(a: &[u8], b: &[u8], strict: bool) -> Ordering {
    if strict {
        return a.cmp(b);
    }
    for (&ca, &cb) in a.iter().zip(b) {
        let la = ca.to_ascii_lowercase();
        let lb = cb.to_ascii_lowercase();
        if la != lb {
            return la.cmp(&lb);
        }
    }
    a.len().cmp(&b.len())
}

pub fn fold_latin1(word: &str) -> String {
    word.chars()
        .map(|c| {
            if (0xc0..=0xff).contains(&(c as u32)) {
                let f = LATIN1_FOLD[(c as u32 - 0xc0) as usize];
                if f != 0 {
                    return f as char;
                }
            }
            c
        })
        .collect()
}

pub fn normalize_word(word: &str, accurate_accent: bool, unicode_lower: bool) -> String {
    let word = if accurate_accent {
        word.to_string()
    } else {
        fold_latin1(word)
    };
    if unicode_lower {
        word.to_lowercase()
    } else {
        word
    }
}

pub fn split_shell_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '\\' if !in_single => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }

    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_shell_words_edge_cases() {
        assert_eq!(split_shell_words(""), Vec::<String>::new());
        assert_eq!(split_shell_words("   "), Vec::<String>::new());

        let input = "  -c  '/dir/a b'   -d \"dict \\\"name\\\"\"  -a\\ b  ";
        let words = split_shell_words(input);
        assert_eq!(words, vec!["-c", "/dir/a b", "-d", "dict \"name\"", "-a b"]);
    }
}
