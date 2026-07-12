use crate::ConfigData;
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
    a.iter()
        .zip(b)
        .find_map(|(ca, cb)| {
            let (la, lb) = (ca.to_ascii_lowercase(), cb.to_ascii_lowercase());
            (la != lb).then(|| la.cmp(&lb))
        })
        .unwrap_or_else(|| a.len().cmp(&b.len()))
}

pub fn normalize_word(word: &str, cfg: &ConfigData) -> String {
    if cfg.accurate_accent && !cfg.unicode_lower {
        return word.into();
    }
    let mut out = String::with_capacity(word.len());
    for mut c in word.chars() {
        if !cfg.accurate_accent && (0xc0..=0xff).contains(&(c as u32)) {
            let f = LATIN1_FOLD[(c as u32 - 0xc0) as usize];
            if f != 0 {
                c = f as char;
            }
        }
        if cfg.unicode_lower {
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}
