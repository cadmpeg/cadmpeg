// SPDX-License-Identifier: Apache-2.0
//! Seekable directory evidence without acquiring archive payloads.

use super::locate::{
    self, before_signature, candidates, sole, Candidate, Sole, ZipBytes, FOOTER_WINDOW,
};
use super::records::{directory_signature_len, CentralHeader, LocalHeader};
use super::{central_header_at, index, preflight_central_directory, ZipCompression};
use crate::compression::PROBE_BYTES;
use crate::layout::{
    central_header, digital_signature, end_record, local_header, zip64_end, zip64_locator,
};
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
        .filter(|_| central.flags & 1 == 0)
        .and_then(|extent| Some((extent.local.checked_add(archive_offset)?, extent.compressed)))
    else {
        return Ok(None);
    };
    let mut head = [0_u8; local_header::LEN];
    let length = read_up_to(source, local, &mut head)?;
    let Some(data) = LocalHeader::read(&head[..length])
        .and_then(|header| local.checked_add(u64_from_index(header.len())))
    else {
        return Ok(None);
    };
    let mut stored = [0_u8; PROBE_BYTES];
    let cap = usize::try_from(compressed).map_or(PROBE_BYTES, |size| size.min(PROBE_BYTES));
    let length = read_up_to(source, data, &mut stored[..cap])?;
    Ok(ZipCompression::of(central.method)
        .start(ctx, &stored[..length], PROBE_BYTES)?
        .map(Cow::into_owned))
}

fn read_up_to(
    source: &mut dyn ReadSeek,
    start: u64,
    output: &mut [u8],
) -> Result<usize, CodecError> {
    source.seek(SeekFrom::Start(start))?;
    let mut filled = 0;
    while filled < output.len() {
        match source.read(&mut output[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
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
    let tail_len =
        usize::try_from(length).map_or(FOOTER_WINDOW, |length| length.min(FOOTER_WINDOW));
    let tail_start = length - u64_from_index(tail_len);
    let (candidates, mut records) = candidates(&bytes.read(tail_start, tail_len)?, tail_start);
    let mut directory_of = |candidate: &Candidate| -> Result<Directory, CodecError> {
        let claim = candidate
            .claim(&mut bytes, &mut records)?
            .ok_or_else(|| CodecError::malformed("ZIP64 end record is absent"))?;
        let start = directory_start(&mut bytes, claim.entries, claim.size, claim.end)?
            .ok_or_else(|| CodecError::malformed("ZIP directory is not framed"))?;
        let image = directory_image(&mut bytes, candidate, start, claim.end)?;
        preflight_central_directory(ctx, &image)?;
        Ok(Directory {
            image,
            archive_offset: start.checked_sub(claim.position),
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
        usize::try_from(offset - start)
            .map_err(|_| CodecError::malformed("ZIP probe offset does not fit memory"))
    };
    let end_record = offset_in_image(candidate.end)?;
    let mut image = bytes
        .read(start, end_record + end_record::LEN)?
        .into_owned();
    let mut put = |at: usize, value: &[u8]| {
        if let Some(field) = image.get_mut(at..at + value.len()) {
            field.copy_from_slice(value);
        }
    };
    put(
        end_record + end_record::DIRECTORY_POSITION,
        &0_u32.to_le_bytes(),
    );
    put(
        end_record + end_record::COMMENT_LENGTH,
        &0_u16.to_le_bytes(),
    );
    if let Some(locator) = candidate.locator() {
        put(
            offset_in_image(end)? + zip64_end::DIRECTORY_POSITION,
            &0_u64.to_le_bytes(),
        );
        put(
            offset_in_image(locator)? + zip64_locator::END_RECORD_POSITION,
            &(end - start).to_le_bytes(),
        );
    }
    Ok(image)
}

fn directory_start(
    source: &mut SeekBytes<'_, '_, '_>,
    count: u64,
    size: u64,
    end: u64,
) -> Result<Option<u64>, CodecError> {
    let Some(start) = end.checked_sub(size) else {
        return Ok(None);
    };
    if directory_is_framed(source, start, end, count)? {
        return Ok(Some(start));
    }
    for (start, entries_end) in before_signature(source, size, end)? {
        if directory_is_framed(source, start, entries_end, count)? {
            return Ok(Some(start));
        }
    }
    Ok(None)
}

fn directory_is_framed(
    source: &mut SeekBytes<'_, '_, '_>,
    mut position: u64,
    end: u64,
    count: u64,
) -> Result<bool, CodecError> {
    let prefix = u64_from_index(central_header::LEN);
    if count
        .checked_mul(prefix)
        .is_none_or(|size| size > end - position)
    {
        return Ok(false);
    }
    for _ in 0..count {
        if end - position < prefix {
            return Ok(false);
        }
        let Some(next) = CentralHeader::read(&source.read(position, central_header::LEN)?)
            .and_then(|header| position.checked_add(u64_from_index(header.len())))
            .filter(|next| *next <= end)
        else {
            return Ok(false);
        };
        position = next;
    }
    if position == end {
        return Ok(true);
    }
    if end - position < u64_from_index(digital_signature::LEN) {
        return Ok(false);
    }
    let length = directory_signature_len(&source.read(position, digital_signature::LEN)?);
    Ok(length.and_then(|length| position.checked_add(u64_from_index(length))) == Some(end))
}

#[cfg(test)]
mod tests;
