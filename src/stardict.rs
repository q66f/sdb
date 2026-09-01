use anyhow::{Result, anyhow};
use memchr::memchr;
use memmap2::Mmap;
use regex::bytes::Regex;
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::config::ConfigData;
use crate::dictzip::Dictzip;
use crate::render::render_html_to;
use crate::utils::{compare, try_mmap_file};

const ENTR_PER_PAGE: u32 = 32;
const OFT_HEADER_STR: &[u8; 30] = b"StarDict's Cache, Version: 0.2";
const OFT_MAGIC: u32 = 0x51a4d1c1;
const OFT_HEADER_SIZE: usize = 34;

#[derive(Clone, Copy)]
struct IndexEntry<'a> {
    word: &'a [u8],
    ptr: usize,
}

#[derive(Clone)]
pub struct SearchResult {
    pub dict_idx: usize,
    pub matched_word: String,
    pub real_word: String,
    pub offset: u64,
    pub size: u32,
}

#[derive(Default)]
pub struct Index {
    mapping: Option<Mmap>,
    page_offsets: Vec<u32>,
    pub word_count: u32,
    trailer_size: u8,
}

impl Index {
    fn load(&mut self, path: &Path, count: u32, trailer_size: u8) -> Result<()> {
        self.word_count = count;
        self.trailer_size = trailer_size;
        if count == 0 {
            return Ok(());
        }

        self.mapping = Some(try_mmap_file(path)?);

        let mut oft_file_name = path.file_name().unwrap_or_default().to_os_string();
        oft_file_name.push(".oft");
        let oft = path.with_file_name(oft_file_name);

        if let Ok(offsets) = self.try_load_oft(&oft, path) {
            self.page_offsets = offsets;
            return Ok(());
        }

        let cache_oft = self.cache_dir_oft_path(path);
        if let Ok(offsets) = self.try_load_oft(&cache_oft, path) {
            self.page_offsets = offsets;
            return Ok(());
        }

        let (page_offsets, end_offset) = self.build_page_offsets();
        if self.write_oft(&oft, &page_offsets, end_offset).is_err() {
            let _ = self.write_oft(&cache_oft, &page_offsets, end_offset);
        }
        self.page_offsets = page_offsets;
        Ok(())
    }

    fn try_load_oft(&self, oft_path: &Path, idx_path: &Path) -> Result<Vec<u32>> {
        if self.word_count == 0 {
            return Ok(Vec::new());
        }
        let n = (2 + (self.word_count - 1) / ENTR_PER_PAGE) as usize;
        let expected_size = (OFT_HEADER_SIZE + (n * 4)) as u64;

        let om = oft_path.metadata()?;
        let im = idx_path.metadata()?;
        let is_fresh = om
            .modified()
            .ok()
            .zip(im.modified().ok())
            .is_some_and(|(ot, it)| ot >= it);

        if om.len() != expected_size || !is_fresh {
            return Err(anyhow!("Stale or invalid oft size"));
        }

        let o = try_mmap_file(oft_path)?;
        if o.len() == expected_size as usize
            && o.starts_with(OFT_HEADER_STR)
            && o.get(30..34)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_ne_bytes)
                == Some(OFT_MAGIC)
        {
            let raw_offsets = &o[OFT_HEADER_SIZE..OFT_HEADER_SIZE + (n - 1) * 4];
            let offsets = raw_offsets
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| u32::from_ne_bytes(*chunk))
                .collect();
            return Ok(offsets);
        }
        Err(anyhow!("Invalid oft header"))
    }

    fn build_page_offsets(&self) -> (Vec<u32>, u32) {
        if self.word_count == 0 {
            return (Vec::new(), 0);
        }
        let map = self.mapping.as_deref().unwrap_or(&[]);
        let trailer = 1 + usize::from(self.trailer_size);
        let n = (2 + (self.word_count - 1) / ENTR_PER_PAGE) as usize;
        let mut page_offsets = Vec::with_capacity(n.saturating_sub(1));

        let mut curr = 0;
        for i in 0..self.word_count {
            if i % ENTR_PER_PAGE == 0 {
                page_offsets.push(curr as u32);
            }
            if curr >= map.len() {
                break;
            }
            let slice = &map[curr..];
            curr += memchr(b'\0', slice).unwrap_or(slice.len()) + trailer;
        }
        (page_offsets, curr as u32)
    }

    fn write_oft(&self, oft_path: &Path, page_offsets: &[u32], end_offset: u32) -> Result<()> {
        if let Some(parent) = oft_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut f = BufWriter::with_capacity(64 * 1024, File::create(oft_path)?);
        f.write_all(OFT_HEADER_STR)?;
        f.write_all(&OFT_MAGIC.to_ne_bytes())?;
        for &offset in page_offsets {
            f.write_all(&offset.to_ne_bytes())?;
        }
        f.write_all(&end_offset.to_ne_bytes())?;
        f.flush()?;
        Ok(())
    }

    fn entries(&self) -> impl Iterator<Item = IndexEntry<'_>> {
        let map = self.mapping.as_deref().unwrap_or(&[]);
        let trailer = 1 + usize::from(self.trailer_size);
        let mut curr = 0;
        std::iter::from_fn(move || {
            if curr >= map.len() {
                return None;
            }
            let slice = &map[curr..];
            let len = memchr(b'\0', slice).unwrap_or(slice.len());
            let entry = IndexEntry {
                word: &slice[..len],
                ptr: curr + len + 1,
            };
            curr += len + trailer;
            Some(entry)
        })
    }

    fn entries_from(&self, n: u32) -> impl Iterator<Item = IndexEntry<'_>> {
        let page_idx = (n / ENTR_PER_PAGE) as usize;
        let remaining = (n % ENTR_PER_PAGE) as usize;
        let map = self.mapping.as_deref().unwrap_or(&[]);
        let mut curr = self.page_offsets.get(page_idx).copied().unwrap_or(0) as usize;
        let trailer = 1 + usize::from(self.trailer_size);

        let mut it = std::iter::from_fn(move || {
            if curr >= map.len() {
                return None;
            }
            let slice = &map[curr..];
            let len = memchr(b'\0', slice).unwrap_or(slice.len());
            let entry = IndexEntry {
                word: &slice[..len],
                ptr: curr + len + 1,
            };
            curr += len + trailer;
            Some(entry)
        });
        if remaining > 0 {
            it.nth(remaining - 1);
        }
        it
    }

    fn read_data_ptr(&self, ptr: usize) -> (u64, u32) {
        let map = self.mapping.as_deref().unwrap_or(&[]);

        if self.trailer_size == 12 {
            let offset = map
                .get(ptr..ptr + 8)
                .and_then(|b| b.try_into().ok())
                .map(u64::from_be_bytes)
                .unwrap_or(0);
            let size = map
                .get(ptr + 8..ptr + 12)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_be_bytes)
                .unwrap_or(0);
            (offset, size)
        } else {
            let offset = map
                .get(ptr..ptr + 4)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_be_bytes)
                .unwrap_or(0);
            let size = map
                .get(ptr + 4..ptr + 8)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_be_bytes)
                .unwrap_or(0);
            (u64::from(offset), size)
        }
    }

    fn syn_offset(&self, ptr: usize) -> u64 {
        self.mapping
            .as_deref()
            .and_then(|m| m.get(ptr..ptr + 4))
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
            .map(u64::from)
            .unwrap_or(0)
    }

    fn cache_dir_oft_path(&self, idx_path: &Path) -> PathBuf {
        let base = env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".cache")
            });
        let name = idx_path.file_name().unwrap_or_default().to_string_lossy();
        base.join("sdb").join(format!("{name}.oft"))
    }
}

#[derive(Default)]
pub enum DictData {
    #[default]
    None,
    Raw(Mmap),
    Dz(Box<Dictzip>),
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

        let content = fs::read_to_string(path)?;
        for line in content.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "bookname" => bookname = v.trim().to_string(),
                    "wordcount" => wc = v.trim().parse().unwrap_or(0),
                    "synwordcount" => swc = v.trim().parse().unwrap_or(0),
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
                .load(&base.with_extension("idx"), wc, if is_64 { 12 } else { 8 })?;
            if swc > 0 {
                d.syn.load(&base.with_extension("syn"), swc, 4)?;
            }
        } else {
            d.idx.word_count = wc;
        }

        Ok(Some(d))
    }

    fn ensure_data(&self) {
        let mut src = self.source.borrow_mut();
        if let DictSource::Path(ref base) = *src {
            let data = if let Ok(dz) = Dictzip::new(&base.with_extension("dict.dz")) {
                DictData::Dz(Box::new(dz))
            } else if let Ok(raw) = try_mmap_file(&base.with_extension("dict")) {
                DictData::Raw(raw)
            } else {
                DictData::None
            };
            *src = DictSource::Ready(data);
        }
    }

    pub fn lookup(
        &self,
        target: &str,
        re: Option<&Regex>,
        dict_idx: usize,
        cfg: &ConfigData,
    ) -> Vec<SearchResult> {
        let mut res = self.search_in_index(target, re, false, dict_idx, cfg);
        if self.syn.word_count > 0 {
            res.extend(self.search_in_index(target, re, true, dict_idx, cfg));
        }
        res
    }

    fn search_in_index(
        &self,
        target: &str,
        re: Option<&Regex>,
        is_syn: bool,
        dict_idx: usize,
        cfg: &ConfigData,
    ) -> Vec<SearchResult> {
        let index = if is_syn { &self.syn } else { &self.idx };
        let mut results = Vec::new();

        if let Some(regex) = re {
            for e in index.entries().filter(|e| regex.is_match(e.word)).take(100) {
                self.push_entry(&mut results, e, index, is_syn, dict_idx);
            }
        } else {
            let tb = target.as_bytes();
            let it = index.page_offsets.partition_point(|&off| {
                let w = index
                    .mapping
                    .as_deref()
                    .and_then(|m| m.get(off as usize..))
                    .unwrap_or(&[]);
                compare(tb, &w[..memchr(b'\0', w).unwrap_or(0)], cfg.strict_case) != Ordering::Less
            });

            let start_idx = (it.saturating_sub(1) * ENTR_PER_PAGE as usize) as u32;

            for e in index.entries_from(start_idx) {
                let ord = compare(tb, e.word, cfg.strict_case);
                if ord == Ordering::Equal {
                    self.push_entry(&mut results, e, index, is_syn, dict_idx);
                } else if ord == Ordering::Less && e.word.cmp(tb) == Ordering::Greater {
                    break;
                }
            }
        }
        results
    }

    fn push_entry(
        &self,
        results: &mut Vec<SearchResult>,
        e: IndexEntry,
        index: &Index,
        is_syn: bool,
        dict_idx: usize,
    ) {
        let (matched, real_idx) = if is_syn {
            let off = index.syn_offset(e.ptr) as u32;
            let real = self.idx.entries_from(off).next();
            (e.word, real)
        } else {
            (e.word, Some(e))
        };

        if let Some(re) = real_idx {
            let (o, s) = self.idx.read_data_ptr(re.ptr);
            results.push(SearchResult {
                dict_idx,
                matched_word: String::from_utf8_lossy(matched).into_owned(),
                real_word: String::from_utf8_lossy(re.word).into_owned(),
                offset: o,
                size: s,
            });
        }
    }

    pub fn print(&self, res: &SearchResult, cfg: &ConfigData, out: &mut dyn Write) {
        self.ensure_data();
        let mut src = self.source.borrow_mut();
        let data = match &mut *src {
            DictSource::Ready(d) => d,
            _ => return,
        };

        let content = match data {
            DictData::Dz(dz) => {
                let mut buf = vec![0; res.size as usize];
                if dz.read(&mut buf, res.offset) == res.size as usize {
                    Cow::Owned(buf)
                } else {
                    return;
                }
            }
            DictData::Raw(r) => {
                let start = res.offset as usize;
                let end = start + res.size as usize;
                match r.get(start..end) {
                    Some(slice) => Cow::Borrowed(slice),
                    None => return,
                }
            }
            DictData::None => return,
        };

        let mut writer = BufWriter::with_capacity(8192, out);

        let (cyan, reset) = if cfg.is_tty {
            ("\x1b[1;36m", "\x1b[0m")
        } else {
            ("", "")
        };

        if res.matched_word == res.real_word || res.real_word.is_empty() {
            let _ = writeln!(
                writer,
                "{cyan}--- {} [{}] ---{reset}",
                res.matched_word, self.bookname
            );
        } else {
            let _ = writeln!(
                writer,
                "{cyan}--- {} -> {} [{}] ---{reset}",
                res.matched_word, res.real_word, self.bookname
            );
        }

        for (typ, seg) in Segments::new(&content, self.sametypesequence.as_bytes()) {
            if typ.is_ascii_lowercase() {
                if !cfg.disable_html && matches!(typ, b'h' | b'x') {
                    render_html_to(seg, cfg.is_tty, &mut writer);
                } else {
                    let _ = writer.write_all(seg);
                    if !seg.ends_with(b"\n") {
                        let _ = writer.write_all(b"\n");
                    }
                }
            } else {
                let _ = writeln!(
                    writer,
                    "[binary format: '{}', {} bytes]",
                    typ as char,
                    seg.len()
                );
            }
        }
        let _ = writeln!(writer);
        let _ = writer.flush();
    }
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
        } else if typ.is_ascii_uppercase() {
            let sz = self
                .data
                .get(..4)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_be_bytes)
                .unwrap_or(0) as usize;
            let sz = sz.min(self.data.len().saturating_sub(4));
            (
                &self.data[4..4 + sz],
                self.data.get(4 + sz..).unwrap_or(&[]),
            )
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
