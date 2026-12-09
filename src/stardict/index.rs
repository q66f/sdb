use anyhow::{Context, Result, anyhow, ensure};
use flate2::read::MultiGzDecoder;
use memchr::memchr;
use memmap2::Mmap;
use regex::bytes::Regex;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::env;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};

use super::{Dictionary, REGEX_MATCH_LIMIT, SearchResult};
use crate::config::ConfigData;
use crate::utils::{compare, try_mmap_file};

const ENTR_PER_PAGE: u32 = 32;
const OFT_HEADER_STR: &[u8; 30] = b"StarDict's Cache, Version: 0.3";
const OFT_MAGIC: u32 = 0x51a4d1c1;
const OFT_HEADER_SIZE: usize = 36;

#[derive(Clone, Copy)]
struct IndexEntry<'a> {
    word: &'a [u8],
    ptr: usize,
}

enum PageOffsets {
    Mapped(Mmap),
    Owned(Vec<u32>),
}

impl Default for PageOffsets {
    fn default() -> Self {
        Self::Owned(Vec::new())
    }
}

impl PageOffsets {
    fn mapped_offsets(cache: &Mmap) -> &[u32] {
        // OFT v0.3 places native-endian u32 values at an aligned offset.
        // SAFETY: the mapping starts on a page boundary, and all u32 bit patterns are valid.
        let (prefix, offsets, suffix) = unsafe { cache[OFT_HEADER_SIZE..].align_to::<u32>() };
        debug_assert!(prefix.is_empty() && suffix.is_empty());
        offsets
    }

    fn as_slice(&self) -> &[u32] {
        match self {
            Self::Mapped(cache) => {
                let offsets = Self::mapped_offsets(cache);
                &offsets[..offsets.len() - 1]
            }
            Self::Owned(offsets) => offsets,
        }
    }
}

enum IndexData {
    Mapped(Mmap),
    Inflated(Vec<u8>),
}

impl Deref for IndexData {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Mapped(data) => data,
            Self::Inflated(data) => data,
        }
    }
}

struct BuiltPageOffsets {
    offsets: Vec<u32>,
    end_offset: u32,
    record_count: u32,
}

#[derive(Default)]
pub struct Index {
    data: Option<IndexData>,
    page_offsets: PageOffsets,
    pub word_count: u32,
    trailer_size: u8,
}

impl Index {
    pub(super) fn load_headwords(
        &mut self,
        path: &Path,
        count: u32,
        wide_offsets: bool,
        index_size: Option<u64>,
    ) -> Result<()> {
        self.word_count = count;
        self.trailer_size = if wide_offsets { 12 } else { 8 };
        if count == 0 {
            return Ok(());
        }

        match try_mmap_file(path) {
            Ok(mapping) => self.load_mapped(path, mapping),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                self.load_gzip(&path.with_extension("idx.gz"), index_size)
            }
            Err(err) => Err(err.into()),
        }
    }

    pub(super) fn load_synonyms(&mut self, path: &Path, count: u32) -> Result<()> {
        self.word_count = count;
        self.trailer_size = 4;
        self.load_mapped(path, try_mmap_file(path)?)
    }

    fn load_mapped(&mut self, path: &Path, mapping: Mmap) -> Result<()> {
        self.data = Some(IndexData::Mapped(mapping));

        let mut oft_file_name = path.file_name().unwrap_or_default().to_os_string();
        oft_file_name.push(".oft");
        let oft = path.with_file_name(oft_file_name);

        if let Ok(offsets) = self.try_load_oft(&oft, path) {
            self.page_offsets = offsets;
            return Ok(());
        }

        let cache_oft = self.cache_dir_oft_path(path)?;
        if let Ok(offsets) = self.try_load_oft(&cache_oft, path) {
            self.page_offsets = offsets;
            return Ok(());
        }

        let BuiltPageOffsets {
            offsets: page_offsets,
            end_offset,
            ..
        } = self.build_page_offsets();
        let saved = if self.write_oft(&oft, &page_offsets, end_offset).is_ok() {
            Some(&oft)
        } else if self
            .write_oft(&cache_oft, &page_offsets, end_offset)
            .is_ok()
        {
            Some(&cache_oft)
        } else {
            None
        };
        self.page_offsets = saved
            .and_then(|path_saved| self.try_load_oft(path_saved, path).ok())
            .unwrap_or(PageOffsets::Owned(page_offsets));
        Ok(())
    }

    fn load_gzip(&mut self, path: &Path, expected_size: Option<u64>) -> Result<()> {
        let expected =
            expected_size.context("Missing or invalid idxfilesize for compressed index")?;
        let max_size = u64::from(u32::MAX).min(isize::MAX as u64 - 1);
        ensure!(
            expected <= max_size,
            "Compressed StarDict index is too large"
        );

        let file = File::open(path)?;
        let mut data = Vec::new();
        // Read one byte past idxfilesize to detect extra output without inflating the rest.
        let actual = MultiGzDecoder::new(file)
            .take(expected + 1)
            .read_to_end(&mut data)
            .with_context(|| format!("Cannot decompress {}", path.display()))?
            as u64;
        ensure!(
            actual == expected,
            "Invalid decompressed index size for {}",
            path.display()
        );

        self.data = Some(IndexData::Inflated(data));
        let built = self.build_page_offsets();
        ensure!(
            built.record_count == self.word_count && u64::from(built.end_offset) == actual,
            "Invalid compressed StarDict index records"
        );
        self.page_offsets = PageOffsets::Owned(built.offsets);
        Ok(())
    }

    fn entries_per_page(&self) -> u32 {
        // sdcv v0.3 stores one offset per synonym and one per headword page.
        if self.trailer_size == 4 {
            1
        } else {
            ENTR_PER_PAGE
        }
    }

    fn try_load_oft(&self, oft_path: &Path, idx_path: &Path) -> Result<PageOffsets> {
        let n = self.word_count.div_ceil(self.entries_per_page()) as usize + 1;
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
            && o.get(32..OFT_HEADER_SIZE)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_ne_bytes)
                == Some(OFT_MAGIC)
        {
            let offsets = PageOffsets::mapped_offsets(&o);
            ensure!(
                offsets.first() == Some(&0)
                    && offsets.last().map(|&offset| offset as usize)
                        == self.data.as_deref().map(<[u8]>::len)
                    && offsets.windows(2).all(|pair| pair[0] < pair[1]),
                "Invalid oft page offsets"
            );
            return Ok(PageOffsets::Mapped(o));
        }
        Err(anyhow!("Invalid oft header"))
    }

    fn build_page_offsets(&self) -> BuiltPageOffsets {
        let mut pages = Vec::new();
        let mut offset = 0;
        let mut count = 0;
        for (n, entry) in self
            .entries_at(0)
            .take(self.word_count as usize)
            .enumerate()
        {
            if n % self.entries_per_page() as usize == 0 {
                pages.push(offset as u32);
            }
            offset = entry.ptr + usize::from(self.trailer_size);
            count += 1;
        }
        BuiltPageOffsets {
            offsets: pages,
            end_offset: offset as u32,
            record_count: count,
        }
    }

    fn write_oft(&self, oft_path: &Path, page_offsets: &[u32], end_offset: u32) -> Result<()> {
        if let Some(parent) = oft_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let temp = oft_path.with_extension(format!("oft.{}.tmp", std::process::id()));
        let file = File::create_new(&temp)?;
        let result = (|| {
            let mut f = BufWriter::with_capacity(64 * 1024, file);
            f.write_all(OFT_HEADER_STR)?;
            f.write_all(&[0; 2])?;
            f.write_all(&OFT_MAGIC.to_ne_bytes())?;
            for &offset in page_offsets {
                f.write_all(&offset.to_ne_bytes())?;
            }
            f.write_all(&end_offset.to_ne_bytes())?;
            f.flush()?;
            drop(f);
            fs::rename(&temp, oft_path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn collect_matches<T>(
        &self,
        target: &str,
        re: Option<&Regex>,
        strict_case: bool,
        results: &mut Vec<T>,
        mut resolve: impl FnMut(IndexEntry<'_>) -> Option<T>,
    ) -> bool {
        if let Some(regex) = re {
            let mut matches = self
                .entries_at(0)
                .filter(|e| regex.is_match(e.word))
                .filter_map(resolve);
            results.extend(matches.by_ref().take(REGEX_MATCH_LIMIT));
            return matches.next().is_some();
        }
        let tb = target.as_bytes();
        // StarDict sorts case-insensitively, even when a lookup requires exact case.
        // Start before the first equal page header because matches can span pages.
        let page = self.page_offsets.as_slice().partition_point(|&off| {
            let w = self
                .data
                .as_deref()
                .and_then(|m| m.get(off as usize..))
                .unwrap_or(&[]);
            compare(tb, &w[..memchr(b'\0', w).unwrap_or(0)], false) == Ordering::Greater
        });

        let Some(&offset) = self.page_offsets.as_slice().get(page.saturating_sub(1)) else {
            return false;
        };

        for e in self.entries_at(offset as usize) {
            match compare(tb, e.word, false) {
                Ordering::Equal if !strict_case || tb == e.word => results.extend(resolve(e)),
                Ordering::Less => break,
                _ => {}
            }
        }
        false
    }

    fn entries_at(&self, mut offset: usize) -> impl Iterator<Item = IndexEntry<'_>> {
        let map = self.data.as_deref().unwrap_or(&[]);
        let trailer_size = usize::from(self.trailer_size);
        std::iter::from_fn(move || {
            let slice = map.get(offset..)?;
            let len = memchr(b'\0', slice)?;
            let ptr = offset + len + 1;
            offset = ptr + trailer_size;
            (offset <= map.len()).then_some(IndexEntry {
                word: &slice[..len],
                ptr,
            })
        })
    }

    fn entry_by_number(&self, n: u32) -> Option<IndexEntry<'_>> {
        if n >= self.word_count {
            return None;
        }
        let entries_per_page = self.entries_per_page();
        let offset = *self
            .page_offsets
            .as_slice()
            .get((n / entries_per_page) as usize)?;
        self.entries_at(offset as usize)
            .nth((n % entries_per_page) as usize)
    }

    fn read_data_ptr(&self, ptr: usize) -> (u64, u32) {
        let map = self.data.as_deref().unwrap_or(&[]);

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
        self.data
            .as_deref()
            .and_then(|m| m.get(ptr..ptr + 4))
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
    }

    fn cache_dir_oft_path(&self, idx_path: &Path) -> Result<PathBuf> {
        let base = env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".cache")
            });
        let key = if idx_path.is_absolute() {
            idx_path.to_path_buf()
        } else {
            env::current_dir()?.join(idx_path)
        };
        let digest = Sha256::digest(key.as_os_str().as_encoded_bytes());
        let mut name = String::from("path-");
        for byte in digest {
            write!(name, "{byte:02x}").unwrap();
        }
        name.push_str(".oft");
        Ok(base.join("sdb").join(name))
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
        self.lookup_with_truncation(target, re, dict_idx, cfg).0
    }

    pub fn lookup_with_truncation(
        &self,
        target: &str,
        re: Option<&Regex>,
        dict_idx: usize,
        cfg: &ConfigData,
    ) -> (Vec<SearchResult>, bool) {
        let mut results = Vec::new();
        let mut truncated =
            self.idx
                .collect_matches(target, re, cfg.strict_case, &mut results, |entry| {
                    Some(self.idx.search_result(entry.word, entry, dict_idx))
                });
        if self.syn.word_count > 0 {
            truncated |=
                self.syn
                    .collect_matches(target, re, cfg.strict_case, &mut results, |entry| {
                        let number = self.syn.synonym_target(entry.ptr)?;
                        let headword = self.idx.entry_by_number(number)?;
                        Some(self.idx.search_result(entry.word, headword, dict_idx))
                    });
        }
        (results, truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_index(data: &[u8], word_count: u32, trailer_size: u8) -> Index {
        let mut mapping = memmap2::MmapMut::map_anon(data.len()).unwrap();
        mapping.copy_from_slice(data);
        let mut index = Index {
            data: Some(IndexData::Mapped(mapping.make_read_only().unwrap())),
            word_count,
            trailer_size,
            ..Index::default()
        };
        index.page_offsets = PageOffsets::Owned(index.build_page_offsets().offsets);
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
        index.collect_matches("same", None, false, &mut offsets, |entry| {
            Some(index.read_data_ptr(entry.ptr).0)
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
        index.collect_matches("Bee", None, true, &mut matches, |entry| {
            Some(entry.word.to_vec())
        });
        assert_eq!(matches, [b"Bee"]);
    }

    #[test]
    fn invalid_synonyms_do_not_use_the_regex_limit() {
        let mut synonyms = Vec::new();
        for n in 0..=REGEX_MATCH_LIMIT {
            synonyms.extend_from_slice(format!("alias{n:03}\0").as_bytes());
            let target = u32::from(n < REGEX_MATCH_LIMIT);
            synonyms.extend_from_slice(&target.to_be_bytes());
        }
        let dict = Dictionary {
            idx: mock_index(b"head\0\0\0\0\0\0\0\0\x01", 1, 8),
            syn: mock_index(&synonyms, REGEX_MATCH_LIMIT as u32 + 1, 4),
            ..Dictionary::default()
        };
        let regex = Regex::new("^alias").unwrap();
        let (results, truncated) =
            dict.lookup_with_truncation("", Some(&regex), 0, &ConfigData::default());
        assert!(!truncated);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].real_word, "head");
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
