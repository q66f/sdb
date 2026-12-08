use anyhow::{Result, anyhow};
use memchr::memchr;
use memmap2::Mmap;
use regex::bytes::Regex;
use std::cmp::Ordering;
use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use super::{Dictionary, SearchResult};
use crate::config::ConfigData;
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

#[derive(Default)]
pub struct Index {
    mapping: Option<Mmap>,
    page_offsets: Vec<u32>,
    pub word_count: u32,
    trailer_size: u8,
}

impl Index {
    pub(super) fn load(&mut self, path: &Path, count: u32, trailer_size: u8) -> Result<()> {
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

    fn for_each_match(
        &self,
        target: &str,
        re: Option<&Regex>,
        strict_case: bool,
        mut visit: impl FnMut(IndexEntry<'_>),
    ) {
        if let Some(regex) = re {
            for e in self
                .entries_at(0)
                .filter(|e| regex.is_match(e.word))
                .take(100)
            {
                visit(e);
            }
        } else {
            let tb = target.as_bytes();
            // StarDict sorts case-insensitively, even when a lookup requires exact case.
            // Start before the first equal page header because matches can span pages.
            let page = self.page_offsets.partition_point(|&off| {
                let w = self
                    .mapping
                    .as_deref()
                    .and_then(|m| m.get(off as usize..))
                    .unwrap_or(&[]);
                compare(tb, &w[..memchr(b'\0', w).unwrap_or(0)], false) == Ordering::Greater
            });

            let Some(&offset) = self.page_offsets.get(page.saturating_sub(1)) else {
                return;
            };

            for e in self.entries_at(offset as usize) {
                match compare(tb, e.word, false) {
                    Ordering::Equal if !strict_case || tb == e.word => visit(e),
                    Ordering::Less => break,
                    _ => {}
                }
            }
        }
    }

    fn entries_at(&self, mut curr: usize) -> impl Iterator<Item = IndexEntry<'_>> {
        let map = self.mapping.as_deref().unwrap_or(&[]);
        let trailer = 1 + usize::from(self.trailer_size);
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

    fn entry_by_number(&self, n: u32) -> Option<IndexEntry<'_>> {
        if n >= self.word_count {
            return None;
        }
        let offset = *self.page_offsets.get((n / ENTR_PER_PAGE) as usize)?;
        self.entries_at(offset as usize)
            .nth((n % ENTR_PER_PAGE) as usize)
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

    fn search_result(
        &self,
        matched: &[u8],
        entry: IndexEntry<'_>,
        dict_idx: usize,
    ) -> SearchResult {
        let (offset, size) = self.read_data_ptr(entry.ptr);
        SearchResult {
            dict_idx,
            matched_word: String::from_utf8_lossy(matched).into_owned(),
            real_word: String::from_utf8_lossy(entry.word).into_owned(),
            offset,
            size,
        }
    }

    fn synonym_target(&self, ptr: usize) -> Option<u32> {
        self.mapping
            .as_deref()
            .and_then(|m| m.get(ptr..ptr + 4))
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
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

impl Dictionary {
    pub fn lookup(
        &self,
        target: &str,
        re: Option<&Regex>,
        dict_idx: usize,
        cfg: &ConfigData,
    ) -> Vec<SearchResult> {
        let mut results = Vec::new();
        self.idx
            .for_each_match(target, re, cfg.strict_case, |entry| {
                results.push(self.idx.search_result(entry.word, entry, dict_idx));
            });

        if self.syn.word_count > 0 {
            self.syn
                .for_each_match(target, re, cfg.strict_case, |entry| {
                    let Some(number) = self.syn.synonym_target(entry.ptr) else {
                        return;
                    };
                    if let Some(headword) = self.idx.entry_by_number(number) {
                        results.push(self.idx.search_result(entry.word, headword, dict_idx));
                    }
                });
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_index(data: &[u8], word_count: u32, trailer_size: u8) -> Index {
        let mut mapping = memmap2::MmapMut::map_anon(data.len()).unwrap();
        mapping.copy_from_slice(data);
        let mut index = Index {
            mapping: Some(mapping.make_read_only().unwrap()),
            word_count,
            trailer_size,
            ..Index::default()
        };
        index.page_offsets = index.build_page_offsets().0;
        index
    }

    #[test]
    fn exact_lookup_includes_matches_before_equal_page_headers() {
        let count = 2 * ENTR_PER_PAGE + 1;
        let mut data = Vec::new();
        for n in 0..count {
            data.extend_from_slice(b"same\0");
            data.extend_from_slice(&n.to_be_bytes());
            data.extend_from_slice(&1u32.to_be_bytes());
        }

        let index = mock_index(&data, count, 8);
        let mut offsets = Vec::new();
        index.for_each_match("same", None, false, |entry| {
            offsets.push(index.read_data_ptr(entry.ptr).0);
        });
        assert_eq!(offsets, (0..u64::from(count)).collect::<Vec<_>>());
    }

    #[test]
    fn strict_lookup_follows_case_insensitive_index_order() {
        let mut data = Vec::new();
        for word in [b"apple".as_slice(), b"Bee", b"bee", b"cat"] {
            data.extend_from_slice(word);
            data.extend_from_slice(&[0; 9]);
        }

        let index = mock_index(&data, 4, 8);
        let mut matches = Vec::new();
        index.for_each_match("Bee", None, true, |entry| matches.push(entry.word.to_vec()));
        assert_eq!(matches, [b"Bee"]);
    }

    #[test]
    fn synonym_lookup_ignores_truncated_and_out_of_range_targets() {
        let dict = Dictionary {
            idx: mock_index(b"headword\0\0\0\0\0\0\0\0\x01", 1, 8),
            syn: mock_index(b"invalid\0\0\0\0\x20valid\0\0\0\0\0ztruncated\0", 3, 4),
            ..Dictionary::default()
        };
        let cfg = ConfigData::default();
        assert!(dict.lookup("invalid", None, 0, &cfg).is_empty());
        assert!(dict.lookup("ztruncated", None, 0, &cfg).is_empty());
        let valid = dict.lookup("valid", None, 0, &cfg);
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].real_word, "headword");
    }
}
