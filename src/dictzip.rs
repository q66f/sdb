use anyhow::{Context, Result, bail, ensure};
use flate2::{Crc, Decompress, FlushDecompress};
use memchr::memchr;
use memmap2::Mmap;
use std::path::Path;

use crate::utils::try_mmap_file;

#[derive(Default, Clone)]
struct Cache {
    last_used: u64,
    chunk_idx: Option<u32>,
    data: Vec<u8>,
}

pub struct Dictzip {
    file_map: Mmap,
    chunk_length: u32,
    uncompressed_size: u32,
    chunk_offsets: Vec<usize>,
    cache: [Cache; 4],
    access_counter: u64,
    z_stream: Decompress,
}

impl Dictzip {
    pub fn new(path: &Path) -> Result<Self> {
        let map = try_mmap_file(path)?;
        ensure!(
            map.len() >= 20 && map.starts_with(b"\x1f\x8b\x08") && map[3] & 0x04 != 0,
            "Invalid dictzip"
        );
        let data_end = map.len() - 8;
        let extra_len = usize::from(u16::from_le_bytes([map[10], map[11]]));
        let mut pos = 12 + extra_len;
        let extra = map[..data_end]
            .get(12..pos)
            .context("Truncated gzip extra field")?;
        let (chunk_length, chunk_sizes) = chunk_table(extra)?;

        for flag in [0x08, 0x10] {
            if map[3] & flag != 0 {
                let length = memchr(b'\0', &map[pos..data_end])
                    .context("Unterminated gzip header string")?;
                pos += length + 1;
            }
        }
        if map[3] & 0x02 != 0 {
            pos += 2;
        }
        ensure!(pos < data_end, "Missing dictzip data");

        let mut chunk_offsets = Vec::with_capacity(chunk_sizes.len() + 1);
        chunk_offsets.push(pos);
        for &size in chunk_sizes {
            let size = usize::from(u16::from_le_bytes(size));
            pos += size;
            ensure!(size > 0 && pos <= data_end, "Invalid dictzip chunk length");
            chunk_offsets.push(pos);
        }

        let uncompressed_size = u32::from_le_bytes(*map.last_chunk::<4>().unwrap());
        ensure!(
            u64::from(uncompressed_size) <= u64::from(chunk_length) * chunk_sizes.len() as u64,
            "Invalid dictzip uncompressed size"
        );
        Ok(Self {
            file_map: map,
            chunk_length,
            uncompressed_size,
            chunk_offsets,
            cache: Default::default(),
            access_counter: 0,
            z_stream: Decompress::new(false),
        })
    }

    pub(crate) fn matches_raw(&self, raw: &[u8]) -> bool {
        if raw.len() != self.uncompressed_size as usize {
            return false;
        }

        let trailer = self.file_map.last_chunk::<8>().unwrap();
        let expected_crc = u32::from_le_bytes(*trailer.first_chunk::<4>().unwrap());
        let mut crc = Crc::new();
        crc.update(raw);
        crc.sum() == expected_crc
    }

    pub(crate) fn contains_definition(&self, offset: u64, size: u32) -> bool {
        offset
            .checked_add(u64::from(size))
            .is_some_and(|end| end <= u64::from(self.uncompressed_size))
    }

    pub(crate) fn read_definition(&mut self, offset: u64, size: u32) -> Option<Vec<u8>> {
        if !self.contains_definition(offset, size) {
            return None;
        }

        let size = size as usize;
        let mut bytes = vec![0; size];
        (self.read(&mut bytes, offset) == size).then_some(bytes)
    }

    pub fn read(&mut self, mut buf: &mut [u8], mut seek: u64) -> usize {
        let remaining = u64::from(self.uncompressed_size).saturating_sub(seek) as usize;
        let length = buf.len().min(remaining);
        buf = &mut buf[..length];
        let mut read = 0;
        while !buf.is_empty() {
            let idx = (seek / u64::from(self.chunk_length)) as u32;
            let off = (seek % self.chunk_length as u64) as usize;
            let Some(&[start, end]) = self
                .chunk_offsets
                .get(idx as usize..)
                .and_then(<[usize]>::first_chunk::<2>)
            else {
                break;
            };

            let data = if let Some(i) = self.cache.iter().position(|c| c.chunk_idx == Some(idx)) {
                self.access_counter += 1;
                self.cache[i].last_used = self.access_counter;
                &self.cache[i].data
            } else {
                let lru = self
                    .cache
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, c)| c.chunk_idx.map_or(0, |_| c.last_used))
                    .map(|(i, _)| i)
                    .unwrap();
                self.z_stream.reset(false);
                let entry = &mut self.cache[lru];
                entry.chunk_idx = None;
                let remaining = self.uncompressed_size - idx * self.chunk_length;
                let expected = remaining.min(self.chunk_length) as usize;
                // Detect oversized output instead of accepting a full buffer as success.
                entry.data.resize(expected + 1, 0);

                if self
                    .z_stream
                    .decompress(
                        &self.file_map[start..end],
                        &mut entry.data,
                        FlushDecompress::Sync,
                    )
                    .is_err()
                {
                    break;
                }

                let decoded = self.z_stream.total_out() as usize;
                if decoded != expected || self.z_stream.total_in() != (end - start) as u64 {
                    break;
                }
                entry.data.truncate(decoded);
                entry.chunk_idx = Some(idx);
                self.access_counter += 1;
                entry.last_used = self.access_counter;
                &entry.data
            };

            let copy = buf.len().min(data.len().saturating_sub(off));
            if copy == 0 {
                break;
            }

            buf[..copy].copy_from_slice(&data[off..off + copy]);
            buf = &mut buf[copy..];
            read += copy;
            seek += copy as u64;
        }
        read
    }
}

fn chunk_table(mut extra: &[u8]) -> Result<(u32, &[[u8; 2]])> {
    while let Some((&[a, b, lo, hi], rest)) = extra.split_first_chunk::<4>() {
        let size = usize::from(u16::from_le_bytes([lo, hi]));
        let (field, remaining) = rest
            .split_at_checked(size)
            .context("Truncated gzip subfield")?;
        extra = remaining;
        if [a, b] != *b"RA" {
            continue;
        }

        let (&[v0, v1, l0, l1, n0, n1], sizes) = field
            .split_first_chunk::<6>()
            .context("Truncated dictzip header")?;
        let version = u16::from_le_bytes([v0, v1]);
        let length = u16::from_le_bytes([l0, l1]);
        let count = usize::from(u16::from_le_bytes([n0, n1]));
        let (sizes, remainder) = sizes.as_chunks::<2>();
        ensure!(version == 1 && length != 0, "Invalid dictzip header");
        ensure!(
            count != 0 && sizes.len() == count && remainder.is_empty(),
            "Invalid dictzip chunk table"
        );
        return Ok((u32::from(length), sizes));
    }
    bail!("Missing dictzip chunks")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_decompressed_chunk_is_not_returned_or_cached() {
        // Raw DEFLATE for "abcdefgh", ending at a full-flush boundary.
        let chunk = b"\x4a\x4c\x4a\x4e\x49\x4d\x4b\xcf\x00\x00\x00\x00\xff\xff";
        let mut map = memmap2::MmapMut::map_anon(chunk.len()).unwrap();
        map.copy_from_slice(chunk);
        let mut dict = Dictzip {
            file_map: map.make_read_only().unwrap(),
            chunk_length: 4,
            uncompressed_size: 4,
            chunk_offsets: vec![0, chunk.len()],
            cache: Default::default(),
            access_counter: 0,
            z_stream: Decompress::new(false),
        };
        assert_eq!(dict.read(&mut [0; 4], 0), 0);
        assert!(dict.cache.iter().all(|entry| entry.chunk_idx.is_none()));
    }

    #[test]
    fn dictzip_rejects_invalid_random_access_tables() {
        assert!(chunk_table(b"RA\x08\0\x01\0\0\0\x01\0\x02\0").is_err());
        assert!(chunk_table(b"RA\x08\0\x01\0\x20\0\x02\0\x02\0").is_err());
        let (length, chunks) = chunk_table(b"XX\x01\0!RA\x08\0\x01\0\x20\0\x01\0\x02\0").unwrap();
        assert_eq!(length, 32);
        assert_eq!(chunks, &[[2, 0]]);
    }
}
