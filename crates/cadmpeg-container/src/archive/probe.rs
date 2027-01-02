// SPDX-License-Identifier: Apache-2.0
//! Seekable directory evidence without acquiring archive payloads.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::locate::{
    self, candidates, frame_directory, sole, Candidate, Sole, ZipBytes, FOOTER_WINDOW,
};
use super::records::{CentralHeader, LocalHeader};
use super::{central_header_at, index, preflight_central_directory, ZipCompression};
use crate::compression::PROBE_BYTES;
use crate::layout::{end_record, local_header, zip64_end, zip64_locator};
use cadmpeg_core::{
    decode::{u64_from_index, DecodeContext},
    CodecError, ReadSeek,
};
use std::borrow::Cow;
use std::io::SeekFrom;

pub(super) struct SeekBytes<'source, 'ctx, 'a> {
    pub(super) ctx: &'ctx DecodeContext<'a>,
    pub(super) source: &'source mut dyn ReadSeek,
}

impl ZipBytes for SeekBytes<'_, '_, '_> {
    type Error = CodecError;

    fn read(&mut self, start: u64, length: usize) -> Result<Cow<'_, [u8]>, CodecError> {
        let mut bytes = self
            .ctx
            .alloc_filled(length, 0_u8, "ZIP detection metadata bytes")?;
        if read_up_to(self.source, start, &mut bytes)? < length {
            return Err(CodecError::malformed(
                "ZIP source ends before its last record",
            ));
        }
        Ok(Cow::Owned(bytes))
    }
}

pub(super) struct Directory {
    /// The directory records with offsets rebased to the image.
    pub(super) image: Vec<u8>,
    /// Source offset of the first byte of the archive, which the local-header
    /// offsets of the directory count from.
    archive_offset: Option<u64>,
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
) -> Result<Option<Directory>, CodecError> {
    at_same_position(source, |source| read_inner(ctx, source))
}

fn at_same_position<T>(
    source: &mut dyn ReadSeek,
    read: impl FnOnce(&mut dyn ReadSeek) -> Result<T, CodecError>,
) -> Result<T, CodecError> {
    let position = source.stream_position()?;
    let result = read(source);
    source.seek(SeekFrom::Start(position))?;
    result
}

pub(super) fn has_member(
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
    mut matches: impl FnMut(&str, Option<&[u8]>) -> bool,
) -> Result<bool, CodecError> {
    at_same_position(source, |source| {
        let Some(Directory {
            image,
            archive_offset: Some(archive_offset),
        }) = read_inner(ctx, source)?
        else {
            return Ok(false);
        };
        let mut central = 0;
        while let Some((header, next)) = central_header_at(&image, central) {
            let (name, _) = index::declaration_name(&image, central, next)?;
            let extra = locate::bytes_at(&image, central).get(header.extra());
            let start = member_start(
                ctx,
                source,
                &header,
                extra.unwrap_or_default(),
                archive_offset,
            )?;
            if matches(&name, start.as_deref()) {
                return Ok(true);
            }
            central = next;
        }
        Ok(false)
    })
}

fn member_start(
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
    central: &CentralHeader,
    extra: &[u8],
    archive_offset: u64,
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some((local, compressed)) = central
        .extent(extra)
        .ok()
        .filter(|_| !central.is_encrypted())
        .and_then(|extent| Some((extent.local.checked_add(archive_offset)?, extent.compressed)))
    else {
        return Ok(None);
    };
    let mut head = [0_u8; local_header::LEN];
    let length = read_up_to(source, local, &mut head)?;
    let Some(data) = head
        .get(..length)
        .and_then(LocalHeader::read)
        .and_then(|header| local.checked_add(u64_from_index(header.len())))
    else {
        return Ok(None);
    };
    let mut stored = [0_u8; PROBE_BYTES];
    let cap = usize::try_from(compressed).map_or(PROBE_BYTES, |size| size.min(PROBE_BYTES));
    let Some(stored_cap) = stored.get_mut(..cap) else {
        return Ok(None);
    };
    let length = read_up_to(source, data, stored_cap)?;
    let Some(stored_slice) = stored.get(..length) else {
        return Ok(None);
    };
    Ok(ZipCompression::of(central.method)
        .start(ctx, stored_slice, PROBE_BYTES)?
        .map(Cow::into_owned))
}

fn read_up_to(
    source: &mut dyn ReadSeek,
    start: u64,
    output: &mut [u8],
) -> Result<usize, CodecError> {
    source.seek(SeekFrom::Start(start))?;
    let mut filled = 0_usize;
    while let Some(buf) = output.get_mut(filled..) {
        if buf.is_empty() {
            break;
        }
        match source.read(buf) {
            Ok(0) => break,
            Ok(read) => {
                filled = filled
                    .checked_add(read)
                    .ok_or_else(|| CodecError::malformed("ZIP read length overflow"))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(filled)
}

fn read_inner(
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
) -> Result<Option<Directory>, CodecError> {
    let length = source.seek(SeekFrom::End(0))?;
    let mut bytes = SeekBytes { ctx, source };
    let Some((tail_start, tail_len)) = locate::tail_window(length, FOOTER_WINDOW) else {
        return Ok(None);
    };
    let (candidates, mut records) = candidates(&bytes.read(tail_start, tail_len)?, tail_start);
    let mut directory_of = |candidate: &Candidate| -> Result<Directory, CodecError> {
        let claim = candidate
            .claim(&mut bytes, &mut records)?
            .ok_or_else(|| CodecError::malformed("ZIP64 end record is absent"))?;
        let extent = frame_directory(&mut bytes, &claim, |_, _, _, _| Ok(()))?
            .ok_or_else(|| CodecError::malformed("ZIP directory is not framed"))?;
        let image = directory_image(&mut bytes, candidate, extent.start, claim.end)?;
        preflight_central_directory(ctx, &image)?;
        Ok(Directory {
            image,
            archive_offset: extent.archive_offset,
        })
    };
    let directory = sole(&candidates, |candidate| match directory_of(candidate) {
        Err(error) if error.is_fatal() => Err(error),
        directory => Ok(directory),
    })?;
    Ok(match directory {
        Sole::One(directory) => Some(directory),
        Sole::Absent(_) | Sole::Ambiguous => None,
    })
}

fn directory_image(
    bytes: &mut SeekBytes<'_, '_, '_>,
    candidate: &Candidate,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, CodecError> {
    let offset_in_image = |offset: u64| {
        offset
            .checked_sub(start)
            .and_then(|distance| usize::try_from(distance).ok())
            .ok_or_else(|| CodecError::malformed("ZIP probe offset does not fit memory"))
    };
    let end_record = offset_in_image(candidate.end)?;
    let image_len = end_record
        .checked_add(end_record::LEN)
        .ok_or_else(|| CodecError::malformed("ZIP probe image size overflows"))?;
    let mut image = bytes.read(start, image_len)?.into_owned();
    let mut put = |base: usize, field: usize, value: &[u8]| -> Result<(), CodecError> {
        let at = base
            .checked_add(field)
            .ok_or_else(|| CodecError::malformed("ZIP probe offset overflows"))?;
        cadmpeg_core::bytes::overwrite(&mut image, at, value)
            .map_err(|_| CodecError::malformed("ZIP probe field lies outside its directory image"))
    };
    put(
        end_record,
        end_record::DIRECTORY_POSITION,
        &0_u32.to_le_bytes(),
    )?;
    put(end_record, end_record::COMMENT_LENGTH, &0_u16.to_le_bytes())?;
    if let Some(locator) = candidate.locator() {
        let end_in_image = offset_in_image(end)?;
        put(
            end_in_image,
            zip64_end::DIRECTORY_POSITION,
            &0_u64.to_le_bytes(),
        )?;
        put(
            offset_in_image(locator)?,
            zip64_locator::END_RECORD_POSITION,
            &u64_from_index(end_in_image).to_le_bytes(),
        )?;
    }
    Ok(image)
}

#[cfg(test)]
mod tests;
