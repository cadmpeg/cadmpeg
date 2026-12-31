// SPDX-License-Identifier: Apache-2.0
//! Writing a raw-DEFLATE stream to an output archive as a member, without
//! expanding and compressing it again.
//!
//! `zip` copies a compressed member only from an archive it reads, so the
//! stream is framed as the one member of a ZIP image in memory and copied
//! from there.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::io::{Cursor, Read, Seek, Write};

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::CodecError;
use zip::{ZipArchive, ZipWriter};

const MADE_BY: u16 = 0x0314;
/// `version needed to extract` a DEFLATE member.
const NEEDED: u16 = 20;
const DEFLATE: u16 = 8;
const DOS_DATE: u16 = (1 << 5) | 1;
const EXTERNAL_ATTRIBUTES: u32 = 0o100_644 << 16;
const UTF8_NAME: u16 = 1 << 11;

pub(super) fn copy<W: Write + Seek>(
    archive: &mut ZipWriter<W>,
    name: &str,
    stream: &[u8],
    crc32: u32,
    byte_len: u64,
) -> Result<bool, CodecError> {
    let (Ok(compressed), Ok(expanded), Ok(name_len)) = (
        u32::try_from(stream.len()),
        u32::try_from(byte_len),
        u16::try_from(name.len()),
    ) else {
        return Ok(false);
    };
    if compressed == u32::MAX || expanded == u32::MAX {
        return Ok(false);
    }
    let flags = if name.is_ascii() { 0 } else { UTF8_NAME };
    let local_cap = 30_usize
        .checked_add(name.len())
        .ok_or_else(|| std::io::Error::other("member header capacity overflows"))?;
    let mut local = Vec::with_capacity(local_cap);
    local.extend_from_slice(&ArchiveSnapshot::MEMBER_SIGNATURE);
    for field in [NEEDED, flags, DEFLATE, 0, DOS_DATE] {
        put16(&mut local, field);
    }
    for field in [crc32, compressed, expanded] {
        put32(&mut local, field);
    }
    put16(&mut local, name_len);
    put16(&mut local, 0);
    local.extend_from_slice(name.as_bytes());
    let Some(central_start) = local
        .len()
        .checked_add(stream.len())
        .and_then(|len| u32::try_from(len).ok())
    else {
        return Ok(false);
    };
    let central_cap = 46_usize
        .checked_add(name.len())
        .and_then(|len| len.checked_add(22))
        .ok_or_else(|| std::io::Error::other("central directory capacity overflows"))?;
    let mut central = Vec::with_capacity(central_cap);
    put32(&mut central, 0x0201_4b50);
    for field in [MADE_BY, NEEDED, flags, DEFLATE, 0, DOS_DATE] {
        put16(&mut central, field);
    }
    for field in [crc32, compressed, expanded] {
        put32(&mut central, field);
    }
    for field in [name_len, 0, 0, 0, 0] {
        put16(&mut central, field);
    }
    put32(&mut central, EXTERNAL_ATTRIBUTES);
    put32(&mut central, 0);
    central.extend_from_slice(name.as_bytes());
    let Ok(central_len) = u32::try_from(central.len()) else {
        return Ok(false);
    };
    central.extend_from_slice(&ArchiveSnapshot::END_SIGNATURE);
    for field in [0, 0, 1, 1] {
        put16(&mut central, field);
    }
    put32(&mut central, central_len);
    put32(&mut central, central_start);
    put16(&mut central, 0);
    let image = Image::new([&local, stream, &central]);
    let malformed = |error: zip::result::ZipError| {
        CodecError::malformed(format_args!("cannot copy {name}: {error}"))
    };
    let mut source = ZipArchive::new(image).map_err(malformed)?;
    let member = source.by_index_raw(0).map_err(malformed)?;
    archive
        .raw_copy_file_rename(member, name)
        .map_err(|error| std::io::Error::other(format!("cannot write {name}: {error}")))?;
    Ok(true)
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

struct Image<'a> {
    parts: [&'a [u8]; 3],
    len: u64,
    position: u64,
}

impl<'a> Image<'a> {
    fn new(parts: [&'a [u8]; 3]) -> Self {
        let len = parts
            .iter()
            .map(|part| cadmpeg_core::decode::u64_from_index(part.len()))
            .sum();
        Self {
            parts,
            len,
            position: 0,
        }
    }
}

impl Read for Image<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let mut start = 0_u64;
        for part in self.parts {
            let end = start
                .checked_add(cadmpeg_core::decode::u64_from_index(part.len()))
                .ok_or_else(|| std::io::Error::other("image length overflows u64"))?;
            if self.position < end {
                let offset = self
                    .position
                    .checked_sub(start)
                    .and_then(|delta| usize::try_from(delta).ok())
                    .ok_or_else(|| std::io::Error::other("image offset does not fit memory"))?;
                let slice = part
                    .get(offset..)
                    .ok_or_else(|| std::io::Error::other("image offset out of range"))?;
                let read = Cursor::new(slice).read(buffer)?;
                self.position = self
                    .position
                    .checked_add(cadmpeg_core::decode::u64_from_index(read))
                    .ok_or_else(|| std::io::Error::other("image position overflows u64"))?;
                return Ok(read);
            }
            start = end;
        }
        Ok(0)
    }
}

impl Seek for Image<'_> {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        let target = match position {
            std::io::SeekFrom::Start(offset) => Some(offset),
            std::io::SeekFrom::End(delta) => self.len.checked_add_signed(delta),
            std::io::SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        };
        self.position =
            target.ok_or_else(|| std::io::Error::other("seek before the image start"))?;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::copy;

    #[test]
    fn a_copied_stream_reads_back_as_its_bytes() {
        let bytes = (0..=255_u8).cycle().take(70_000).collect::<Vec<_>>();
        let stream = crate::test_support::deflate(&bytes);
        let crc32 = crc32fast::hash(&bytes);
        let mut output = Cursor::new(Vec::new());
        {
            let mut archive = zip::ZipWriter::new(&mut output);
            for name in ["Shape.brp", "Ünïcode.brp"] {
                assert!(copy(&mut archive, name, &stream, crc32, 70_000).unwrap());
            }
            archive.finish().unwrap();
        }
        let mut archive = zip::ZipArchive::new(Cursor::new(output.into_inner())).unwrap();
        for name in ["Shape.brp", "Ünïcode.brp"] {
            let mut member = archive.by_name(name).unwrap();
            assert_eq!(member.compression(), zip::CompressionMethod::Deflated);
            assert_eq!(
                member.compressed_size(),
                u64::try_from(stream.len()).unwrap()
            );
            assert_eq!(member.unix_mode(), Some(0o100_644));
            let mut read = Vec::new();
            member.read_to_end(&mut read).unwrap();
            assert_eq!(read, bytes);
        }
    }
}
