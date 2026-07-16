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
    let mut w = word.to_string();
    if !accurate_accent {
        w = fold_latin1(&w);
    }
    if unicode_lower {
        w = w.to_lowercase();
    }
    w
}
