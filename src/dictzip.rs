use anyhow::{Context, Result, bail, ensure};
use flate2::{Decompress, FlushDecompress};
use memchr::memchr;
use memmap2::Mmap;
use std::path::Path;

use crate::utils::try_mmap_file;

#[derive(Default, Clone)]
struct Cache {
    last_used: u64,
    chunk_idx: u32,
    data: Vec<u8>,
    d_len: usize,
    valid: bool,
}

pub struct Dictzip {
    file_map: Mmap,
    chunk_length: u32,
    chunk_count: u32,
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

        let chunk_count = chunk_sizes.len() as u32;
        Ok(Self {
            file_map: map,
            chunk_length,
            chunk_count,
            chunk_offsets,
            cache: Default::default(),
            access_counter: 0,
            z_stream: Decompress::new(false),
        })
    }

    pub fn read(&mut self, mut buf: &mut [u8], mut seek: u64) -> usize {
        let mut read = 0;
        while !buf.is_empty() {
            let idx = (seek / self.chunk_length as u64) as u32;
            let off = (seek % self.chunk_length as u64) as usize;
            if idx >= self.chunk_count {
                break;
            }

            let (data, d_len) = if let Some(i) = self
                .cache
                .iter()
                .position(|c| c.valid && c.chunk_idx == idx)
            {
                self.access_counter += 1;
                self.cache[i].last_used = self.access_counter;
                (&self.cache[i].data, self.cache[i].d_len)
            } else {
                let lru = self
                    .cache
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, c)| if c.valid { c.last_used } else { 0 })
                    .map(|(i, _)| i)
                    .unwrap();
                self.z_stream.reset(false);
                let entry = &mut self.cache[lru];
                entry.data.resize(self.chunk_length as usize, 0);

                let range = self.chunk_offsets[idx as usize]
                    ..self
                        .chunk_offsets
                        .get(idx as usize + 1)
                        .copied()
                        .unwrap_or(self.file_map.len());

                let _ = self.z_stream.decompress(
                    self.file_map.get(range).unwrap_or(&[]),
                    &mut entry.data,
                    FlushDecompress::Sync,
                );

                entry.d_len = self.z_stream.total_out() as usize;
                entry.valid = true;
                entry.chunk_idx = idx;
                self.access_counter += 1;
                entry.last_used = self.access_counter;
                (&entry.data, entry.d_len)
            };

            let copy = buf.len().min(d_len.saturating_sub(off));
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
    fn dictzip_rejects_invalid_random_access_tables() {
        assert!(chunk_table(b"RA\x08\0\x01\0\0\0\x01\0\x02\0").is_err());
        assert!(chunk_table(b"RA\x08\0\x01\0\x20\0\x02\0\x02\0").is_err());
        let (length, chunks) = chunk_table(b"XX\x01\0!RA\x08\0\x01\0\x20\0\x01\0\x02\0").unwrap();
        assert_eq!(length, 32);
        assert_eq!(chunks, &[[2, 0]]);
    }
}
