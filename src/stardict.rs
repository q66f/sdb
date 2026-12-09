use anyhow::Result;
use memchr::memchr;
use memmap2::Mmap;
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::fs;
use std::io::{self, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::config::ConfigData;
use crate::dictzip::Dictzip;
use crate::render::try_render_html_to;
use crate::utils::try_mmap_file;

mod index;
pub use index::Index;

pub const REGEX_MATCH_LIMIT: usize = 100;

#[derive(Clone)]
pub struct SearchResult {
    pub dict_idx: usize,
    pub matched_word: String,
    pub real_word: String,
    pub offset: u64,
    pub size: u32,
}

#[derive(Default)]
pub enum DictData {
    #[default]
    None,
    Raw(Mmap),
    Dz {
        compressed: Box<Dictzip>,
        raw_path: PathBuf,
        raw: OnceCell<Option<Mmap>>,
    },
}

#[derive(Default)]
pub enum DictSource {
    #[default]
    None,
    Path(PathBuf),
    Ready(DictData),
}

#[derive(Default)]
pub struct Dictionary {
    pub bookname: String,
    pub idx: Index,
    pub syn: Index,
    pub source: RefCell<DictSource>,
    pub sametypesequence: String,
}

impl Dictionary {
    pub fn load(path: &Path, cfg: &ConfigData) -> Result<Option<Self>> {
        let mut bookname = String::new();
        let (mut wc, mut swc, mut is_64) = (0, 0, false);
        let mut sametype = String::new();
        let mut index_size = None;

        let content = fs::read_to_string(path)?;
        for line in content.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "bookname" => bookname = v.trim().to_string(),
                    "wordcount" => wc = v.trim().parse().unwrap_or(0),
                    "synwordcount" => swc = v.trim().parse().unwrap_or(0),
                    "idxfilesize" => index_size = v.trim().parse().ok(),
                    "idxoffsetbits" => is_64 = v.trim() == "64",
                    "sametypesequence" => sametype = v.trim().to_string(),
                    _ => {}
                }
            }
        }

        if !cfg.filter_dicts.is_empty() && !cfg.filter_dicts.contains(&bookname) {
            return Ok(None);
        }

        let base = path.with_extension("");
        let mut d = Dictionary {
            bookname,
            idx: Index::default(),
            syn: Index::default(),
            source: RefCell::new(DictSource::Path(base.clone())),
            sametypesequence: sametype,
        };

        if !cfg.list_only {
            d.idx
                .load_headwords(&path.with_extension("idx"), wc, is_64, index_size)?;
            if swc > 0 {
                d.syn.load_synonyms(&path.with_extension("syn"), swc)?;
            }
        } else {
            d.idx.word_count = wc;
        }

        Ok(Some(d))
    }

    fn ensure_data(&self) {
        let mut src = self.source.borrow_mut();
        if let DictSource::Path(ref base) = *src {
            let compressed_path = append_suffix(base, ".dict.dz");
            let raw_path = append_suffix(base, ".dict");
            let data = match Dictzip::new(&compressed_path) {
                Ok(compressed) => DictData::Dz {
                    compressed: Box::new(compressed),
                    raw_path,
                    raw: OnceCell::new(),
                },
                Err(err)
                    if err
                        .downcast_ref::<io::Error>()
                        .is_some_and(|err| err.kind() == ErrorKind::NotFound) =>
                {
                    try_mmap_file(&raw_path).map_or(DictData::None, DictData::Raw)
                }
                Err(_) => DictData::None,
            };
            *src = DictSource::Ready(data);
        }
    }

    pub fn print(&self, res: &SearchResult, cfg: &ConfigData, out: &mut dyn Write) -> bool {
        self.try_print(res, cfg, out).unwrap_or(false)
    }

    pub fn try_print(
        &self,
        res: &SearchResult,
        cfg: &ConfigData,
        out: &mut dyn Write,
    ) -> io::Result<bool> {
        self.ensure_data();
        let mut src = self.source.borrow_mut();
        let data = match &mut *src {
            DictSource::Ready(d) => d,
            _ => return Ok(false),
        };

        let content = match data {
            DictData::Dz {
                compressed,
                raw_path,
                raw,
            } if compressed.contains_definition(res.offset, res.size) => compressed
                .read_definition(res.offset, res.size)
                .map(Cow::Owned)
                .or_else(|| {
                    raw_definition(
                        raw.get_or_init(|| {
                            try_mmap_file(raw_path)
                                .ok()
                                .filter(|candidate| compressed.matches_raw(candidate))
                        })
                        .as_deref()?,
                        res,
                    )
                    .map(Cow::Borrowed)
                }),
            DictData::Raw(raw) => raw_definition(raw, res).map(Cow::Borrowed),
            DictData::None | DictData::Dz { .. } => None,
        };
        let Some(content) = content else {
            return Ok(false);
        };

        let mut fields = Segments::new(&content, self.sametypesequence.as_bytes()).peekable();
        if fields.peek().is_none() {
            return Ok(false);
        }

        let mut writer = BufWriter::with_capacity(8192, out);

        let (cyan, reset) = if cfg.is_tty {
            ("\x1b[1;36m", "\x1b[0m")
        } else {
            ("", "")
        };

        if res.matched_word == res.real_word || res.real_word.is_empty() {
            writeln!(
                writer,
                "{cyan}--- {} [{}] ---{reset}",
                res.matched_word, self.bookname
            )?;
        } else {
            writeln!(
                writer,
                "{cyan}--- {} -> {} [{}] ---{reset}",
                res.matched_word, res.real_word, self.bookname
            )?;
        }

        for (typ, seg) in fields {
            if typ.is_ascii_lowercase() {
                if !cfg.disable_html && matches!(typ, b'h' | b'x') {
                    try_render_html_to(seg, cfg.is_tty, &mut writer)?;
                } else {
                    writer.write_all(seg)?;
                    if !seg.ends_with(b"\n") {
                        writer.write_all(b"\n")?;
                    }
                }
            } else {
                writeln!(
                    writer,
                    "[binary format: '{}', {} bytes]",
                    typ as char,
                    seg.len()
                )?;
            }
        }
        writeln!(writer)?;
        writer.flush()?;
        Ok(true)
    }
}

fn raw_definition<'a>(raw: &'a [u8], res: &SearchResult) -> Option<&'a [u8]> {
    let start = usize::try_from(res.offset).ok()?;
    raw.get(start..)?.get(..res.size as usize)
}

fn append_suffix(base: &Path, suffix: &str) -> PathBuf {
    let mut path = base.as_os_str().to_os_string();
    path.push(suffix);
    path.into()
}

struct Segments<'a> {
    data: &'a [u8],
    seq: &'a [u8],
    use_seq: bool,
}

impl<'a> Segments<'a> {
    fn new(data: &'a [u8], seq: &'a [u8]) -> Self {
        Self {
            data,
            seq,
            use_seq: !seq.is_empty(),
        }
    }
}

impl<'a> Iterator for Segments<'a> {
    type Item = (u8, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        if self.data.is_empty() {
            return None;
        }
        let (typ, is_last) = if self.use_seq {
            let (&t, rest) = self.seq.split_first()?;
            self.seq = rest;
            (t, rest.is_empty())
        } else {
            let (&t, rest) = self.data.split_first()?;
            self.data = rest;
            (t, false)
        };

        let (seg, next_data) = if typ.is_ascii_lowercase() {
            let pos = if is_last {
                self.data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1)
            } else {
                memchr(b'\0', self.data).unwrap_or(self.data.len())
            };
            (
                &self.data[..pos],
                self.data
                    .get(pos + if is_last { 0 } else { 1 }..)
                    .unwrap_or(&[]),
            )
        } else if typ.is_ascii_uppercase() && !is_last {
            let Some((size, bytes)) = self.data.split_first_chunk::<4>() else {
                self.data = &[];
                return None;
            };
            let size = (u32::from_be_bytes(*size) as usize).min(bytes.len());
            bytes.split_at(size)
        } else {
            (self.data, [].as_slice())
        };

        self.data = next_data;
        Some((typ, seg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_mock_dict(content: &[u8], sametype: &str) -> Dictionary {
        let mut mmap_mut = memmap2::MmapMut::map_anon(content.len().max(1)).unwrap();
        if !content.is_empty() {
            mmap_mut[..content.len()].copy_from_slice(content);
        }
        let mmap = mmap_mut.make_read_only().unwrap();

        Dictionary {
            bookname: "MockDict".to_string(),
            source: RefCell::new(DictSource::Ready(DictData::Raw(mmap))),
            sametypesequence: sametype.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn test_dictionary_print_non_tty_plain_text() {
        let content = b"mfirst definition\0";
        let dict = create_mock_dict(content, "");
        let cfg = ConfigData {
            is_tty: false,
            ..Default::default()
        };

        let res = SearchResult {
            dict_idx: 0,
            matched_word: "apple".to_string(),
            real_word: "apple".to_string(),
            offset: 0,
            size: content.len() as u32,
        };

        let mut out = Vec::new();
        dict.print(&res, &cfg, &mut out);

        let output = String::from_utf8(out).unwrap();
        assert_eq!(output, "--- apple [MockDict] ---\nfirst definition\n\n");
    }

    #[test]
    fn test_dictionary_print_tty_ansi() {
        let content = b"mfirst definition\0";
        let dict = create_mock_dict(content, "");
        let cfg = ConfigData {
            is_tty: true,
            ..Default::default()
        };

        let res = SearchResult {
            dict_idx: 0,
            matched_word: "apple".to_string(),
            real_word: "apple".to_string(),
            offset: 0,
            size: content.len() as u32,
        };

        let mut out = Vec::new();
        dict.print(&res, &cfg, &mut out);

        let output = String::from_utf8(out).unwrap();
        assert_eq!(
            output,
            "\x1b[1;36m--- apple [MockDict] ---\x1b[0m\nfirst definition\n\n"
        );
    }

    #[test]
    fn test_dictionary_print_tty_html_ansi() {
        let content = b"h<b>bold</b>\0";
        let dict = create_mock_dict(content, "");
        let cfg = ConfigData {
            is_tty: true,
            disable_html: false,
            ..Default::default()
        };

        let res = SearchResult {
            dict_idx: 0,
            matched_word: "test".to_string(),
            real_word: "test".to_string(),
            offset: 0,
            size: content.len() as u32,
        };

        let mut out = Vec::new();
        dict.print(&res, &cfg, &mut out);

        let output = String::from_utf8(out).unwrap();
        assert_eq!(
            output,
            "\x1b[1;36m--- test [MockDict] ---\x1b[0m\n\x1b[1mbold\x1b[22m\n\x1b[0m\n"
        );
    }

    #[test]
    fn test_dictionary_print_synonym_mapping() {
        let content = b"mdefinition\0";
        let dict = create_mock_dict(content, "");
        let cfg = ConfigData {
            is_tty: false,
            ..Default::default()
        };

        let res = SearchResult {
            dict_idx: 0,
            matched_word: "apples".to_string(),
            real_word: "apple".to_string(),
            offset: 0,
            size: content.len() as u32,
        };

        let mut out = Vec::new();
        dict.print(&res, &cfg, &mut out);

        let output = String::from_utf8(out).unwrap();
        assert_eq!(output, "--- apples -> apple [MockDict] ---\ndefinition\n\n");
    }

    #[test]
    fn test_segments_reads_last_binary_field_without_length() {
        let fields: Vec<_> = Segments::new(b"meaning\0\x01\x02", b"mW").collect();
        assert_eq!(
            fields,
            vec![(b'm', b"meaning".as_slice()), (b'W', b"\x01\x02")]
        );
    }

    #[test]
    fn test_segments_stops_at_truncated_binary_size() {
        let fields: Vec<_> = Segments::new(b"mmeaning\0W\x01\x02", b"").collect();
        assert_eq!(fields, vec![(b'm', b"meaning".as_slice())]);
    }

    #[test]
    fn test_dictionary_print_sametypesequence() {
        let content = b"raw text without type prefix\0";
        let dict = create_mock_dict(content, "m");
        let cfg = ConfigData {
            is_tty: false,
            ..Default::default()
        };

        let res = SearchResult {
            dict_idx: 0,
            matched_word: "apple".to_string(),
            real_word: "apple".to_string(),
            offset: 0,
            size: content.len() as u32,
        };

        let mut out = Vec::new();
        dict.print(&res, &cfg, &mut out);

        let output = String::from_utf8(out).unwrap();
        assert_eq!(
            output,
            "--- apple [MockDict] ---\nraw text without type prefix\n\n"
        );
    }
}
