// SPDX-License-Identifier: Apache-2.0
//! An admitted namespace keeps opaque comment bytes outside dependency selection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::central_header_at;
use super::locate::bytes_at;
use crate::layout::end_record;
use cadmpeg_core::CodecError;
use std::io::{Cursor, Read, Seek, SeekFrom};

pub(super) struct NamespaceReader<'bytes> {
    bytes: Cursor<&'bytes [u8]>,
    comment_length: [u64; 2],
}

impl<'bytes> NamespaceReader<'bytes> {
    pub(super) fn new(bytes: &'bytes [u8], end: usize) -> Option<Self> {
        let slice_end = end.checked_add(end_record::LEN)?;
        let comment_lo = end.checked_add(end_record::COMMENT_LENGTH)?;
        let comment_hi = comment_lo.checked_add(1)?;
        Some(Self {
            bytes: Cursor::new(bytes.get(..slice_end)?),
            comment_length: [
                cadmpeg_core::decode::u64_from_index(comment_lo),
                cadmpeg_core::decode::u64_from_index(comment_hi),
            ],
        })
    }
}

impl Read for NamespaceReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        let start = self.bytes.position();
        let length = self.bytes.read(output)?;
        for field in self.comment_length {
            if let Some(index) = field
                .checked_sub(start)
                .and_then(|n| usize::try_from(n).ok())
            {
                if let Some(byte) = output.get_mut(..length).and_then(|s| s.get_mut(index)) {
                    *byte = 0;
                }
            }
        }
        Ok(length)
    }
}

impl Seek for NamespaceReader<'_> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.bytes.seek(position)
    }
}

pub(super) fn declaration_name(
    bytes: &[u8],
    central: u64,
    entries_end: u64,
) -> Result<(String, Option<&'static str>), CodecError> {
    let (header, end) = central_header_at(bytes, central)
        .ok_or_else(|| CodecError::malformed("truncated ZIP central record"))?;
    if end > entries_end {
        return Err(CodecError::malformed(
            "ZIP central record exceeds admitted directory",
        ));
    }
    let length = header.len();
    let record = bytes_at(bytes, central)
        .get(..length)
        .ok_or_else(|| CodecError::malformed("truncated ZIP central record"))?;
    let size = u32::try_from(length)
        .map_err(|_| CodecError::malformed("ZIP central record size exceeds u32"))?;
    let mut footer_vec = Vec::new();
    footer_vec
        .try_reserve_exact(end_record::LEN)
        .map_err(|_| CodecError::malformed("ZIP end record buffer allocation failed"))?;
    super::write::push_end_of_central_directory(&mut footer_vec, 1, size, 0);
    let footer: [u8; end_record::LEN] = footer_vec
        .try_into()
        .map_err(|_| CodecError::malformed("ZIP end record length mismatch"))?;
    let reader = DeclarationReader {
        record,
        footer,
        position: 0,
        optional_extra: None,
    };
    match read_name(reader.clone()) {
        Ok(name) => Ok((name, None)),
        Err(zip::result::ZipError::InvalidArchive(_) | zip::result::ZipError::Io(_)) => {
            let reader = DeclarationReader {
                optional_extra: Some(header.extra()),
                ..reader
            };
            let name = read_name(reader).map_err(|error| {
                CodecError::malformed(format_args!("not a readable ZIP: {error}"))
            })?;
            Ok((name, Some("invalid ZIP optional metadata")))
        }
        Err(error) => Err(CodecError::malformed(format_args!(
            "not a readable ZIP: {error}"
        ))),
    }
}

fn read_name(reader: DeclarationReader<'_>) -> zip::result::ZipResult<String> {
    let config = zip::read::Config {
        archive_offset: zip::read::ArchiveOffset::Known(0),
    };
    let archive = zip::ZipArchive::with_config(config, reader)?;
    archive
        .name_for_index(0)
        .ok_or(zip::result::ZipError::InvalidArchive(
            "ZIP indexed name is absent".into(),
        ))?
        .map(std::borrow::Cow::into_owned)
}

#[derive(Clone)]
struct DeclarationReader<'a> {
    record: &'a [u8],
    footer: [u8; end_record::LEN],
    position: u64,
    optional_extra: Option<std::ops::Range<usize>>,
}

impl Read for DeclarationReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        let Ok(start) = usize::try_from(self.position) else {
            return Ok(0);
        };
        let source = if start < self.record.len() {
            self.record.get(start..).unwrap_or_default()
        } else {
            start
                .checked_sub(self.record.len())
                .and_then(|at| self.footer.get(at..))
                .unwrap_or_default()
        };
        let length = output.len().min(source.len());
        if let (Some(dst), Some(src)) = (output.get_mut(..length), source.get(..length)) {
            dst.copy_from_slice(src);
        }
        if let Some(extra) = &self.optional_extra {
            let mut at = extra.start;
            while let Some(header_end) = at.checked_add(4) {
                if header_end > extra.end {
                    break;
                }
                let tag = cadmpeg_core::decode::View::u16_le_at(self.record, at);
                let Some(size_at) = at.checked_add(2) else {
                    break;
                };
                let Some(size) = cadmpeg_core::decode::View::u16_le_at(self.record, size_at) else {
                    break;
                };
                let Some(next) = header_end.checked_add(usize::from(size)) else {
                    break;
                };
                if next > extra.end {
                    break;
                }
                if matches!(tag, Some(0x000a | 0x5455 | 0x6375 | 0xa11e | 0xd935)) {
                    let Some(tag_end) = at.checked_add(1) else {
                        break;
                    };
                    for field in [at, tag_end] {
                        if let Some(byte) = field
                            .checked_sub(start)
                            .and_then(|i| output.get_mut(..length).and_then(|s| s.get_mut(i)))
                        {
                            *byte = 0xff;
                        }
                    }
                }
                at = next;
            }
        }
        self.position = self
            .position
            .checked_add(cadmpeg_core::decode::u64_from_index(length))
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "ZIP declaration offset overflow",
                )
            })?;
        Ok(length)
    }
}

impl Seek for DeclarationReader<'_> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        let next = match position {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            SeekFrom::End(offset) => cadmpeg_core::decode::u64_from_index(self.record.len())
                .checked_add(cadmpeg_core::decode::u64_from_index(self.footer.len()))
                .and_then(|len| len.checked_add_signed(offset)),
        };
        self.position = next.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid ZIP declaration seek",
            )
        })?;
        Ok(self.position)
    }
}
