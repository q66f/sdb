Sdb - StarDict Browser

It's quite good to use now, thanks to spell check acting as a failsafe.

Supports most of the same features as sdcv:

- .idx.gz: Gzip-compressed word indexes, used when the plain .idx is absent
- .syn: Synonym index file support
- .oft: Cache for .idx and .syn offsets
- DictZip: Compressed dictionary files
- SameTypeSequence: Detailed field formatting sequences
- Case-insensitive search
- Regular expressions

Sdb also supports:

- Spell check: Uses the same Hunspell dictionary as Firefox.
- Latin-1 accent-insensitive search and Unicode case folding search.
- HTML rendering to ANSI escape sequences.

## Relatives

This good dictionary is the main reason I am developing Sdb.
[reader-dict](https://github.com/reader-dict/monolingual)

## License

Sdb is dedicated to the public domain. See the UNLICENSE file for details.
Sdb also depends on several permissively licensed libraries.
For further details, please see `Cargo.toml`, or the `cargo-license` summary below:

```text
0BSD OR Apache-2.0 OR MIT (1): adler2
Apache-2.0 OR MIT (19): anyhow, bitflags, cfg-if, crc32fast, flate2, hashbrown, home, libc, log, memmap2, regex, regex-automata, regex-syntax, smallvec, unicode-segmentation, unicode-width, utf8parse, windows-link, windows-sys
Apache-2.0 OR MIT OR Zlib (1): miniz_oxide
BSL-1.0 (2): clipboard-win, error-code
MIT (7): cfg_aliases, endian-type, nibble_vec, nix, radix_trie, rustyline, simd-adler32
MIT OR Unlicense (2): aho-corasick, memchr
MPL-2.0 (1): spellbook
Unlicense (1): sdb
Zlib (2): foldhash, zlib-rs
```
