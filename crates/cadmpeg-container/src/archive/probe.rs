// SPDX-License-Identifier: Apache-2.0
//! Seekable directory evidence without acquiring archive payloads.

use super::locate::{before_signature, candidates, sole, Candidate, Sole, ZipBytes, FOOTER_WINDOW};
use super::preflight_central_directory;
use super::records::{directory_signature_len, CentralHeader};
use crate::layout::{central_header, digital_signature, end_record, zip64_end, zip64_locator};
use cadmpeg_core::{
    decode::{u64_from_index, DecodeContext},
    CodecError, ReadSeek,
};
use std::borrow::Cow;
use std::io::SeekFrom;

/// A seekable ZIP whose reads are charged as detection metadata.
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
        self.source.seek(SeekFrom::Start(start))?;
        self.source.read_exact(&mut bytes)?;
        Ok(Cow::Owned(bytes))
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
) -> Result<Option<Vec<u8>>, CodecError> {
    let position = source.stream_position()?;
    let result = read_inner(ctx, source);
    source.seek(SeekFrom::Start(position))?;
    result
}

fn read_inner(
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
) -> Result<Option<Vec<u8>>, CodecError> {
    let length = source.seek(SeekFrom::End(0))?;
    let mut bytes = SeekBytes { ctx, source };
    let tail_len =
        usize::try_from(length).map_or(FOOTER_WINDOW, |length| length.min(FOOTER_WINDOW));
    let tail_start = length - u64_from_index(tail_len);
    let (candidates, mut records) = candidates(&bytes.read(tail_start, tail_len)?, tail_start);
    let image = sole(&candidates, |candidate| {
        let Some(claim) = candidate.claim(&mut bytes, &mut records)? else {
            return Ok(Err(CodecError::malformed("ZIP64 end record is absent")));
        };
        let Some(start) = directory_start(&mut bytes, claim.entries, claim.size, claim.end)? else {
            return Ok(Err(CodecError::malformed("ZIP directory is not framed")));
        };
        let image = directory_image(&mut bytes, candidate, start, claim.end)?;
        match preflight_central_directory(ctx, &image) {
            Ok(_) => Ok(Ok(image)),
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Err(error) => Ok(Err(error)),
        }
    })?;
    Ok(match image {
        Sole::One(image) => Some(image),
        Sole::Absent(_) | Sole::Ambiguous => None,
    })
}

/// The bytes from `start`, the first entry, to the end record of `candidate`
/// without its comment, with each stated position made relative to `start`.
/// `end` is the offset of the first end record.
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
    // An opaque comment can contain signatures. It is not namespace
    // evidence and must not make the dependency select another footer.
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

/// The start of the `count` entries of `size` bytes that end at `end`, with or
/// without the directory signature in that size.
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
