// SPDX-License-Identifier: Apache-2.0
//! Expansion of a legacy ASCII file whose body is stored as Unix `compress`
//! streams
//! ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

use crate::container::{SectionExpansionLoss, UNIX_COMPRESS_MAGIC};

/// Section name of a monolithic body whose stream does not expand.
const UNEXPANDED_BODY: &str = "compressed_body";

/// One section of the legacy section directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirectoryRow {
    pub(crate) raw_name: String,
    pub(crate) offset: usize,
    pub(crate) length: usize,
    /// The compressed region that the section replaces, or `None` for a
    /// section that holds the bytes of the file.
    pub(crate) stored: Option<StoredRegion>,
}

/// Bytes of the stored file that one expanded section replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoredRegion {
    pub(crate) offset: usize,
    pub(crate) length: usize,
}

/// A legacy file in which each compressed region is replaced by its
/// expansion. The bytes before the first section are the bytes of the file.
pub(crate) struct ExpandedFile {
    pub(crate) bytes: Vec<u8>,
    /// Sections of `bytes` in file order. A monolithic body has none.
    pub(crate) rows: Vec<DirectoryRow>,
    /// Regions that do not expand. Their stored bytes stay in `bytes`.
    pub(crate) losses: Vec<SectionExpansionLoss>,
}

/// Expands the body after the banner line that starts at `banner_offset`.
///
/// `rows` is the section directory. `None` means that the file stores no
/// compressed region.
pub(crate) fn expand(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    banner_offset: usize,
    mut rows: Vec<DirectoryRow>,
) -> Result<Option<ExpandedFile>, CodecError> {
    let Some((_, body_offset)) = super::line(data, banner_offset) else {
        return Ok(None);
    };
    if is_compressed(data, body_offset) {
        return expand_monolithic(ctx, data, body_offset).map(Some);
    }
    rows.retain(|row| {
        row.offset >= body_offset
            && row
                .offset
                .checked_add(row.length)
                .is_some_and(|end| end <= data.len())
    });
    rows.sort_by_key(|row| row.offset);
    rows.dedup_by_key(|row| row.offset);
    if !rows.iter().any(|row| is_compressed(data, row.offset)) {
        return Ok(None);
    }
    let mut file = ExpandedFile {
        bytes: Vec::new(),
        rows: Vec::new(),
        losses: Vec::new(),
    };
    let mut copied = 0;
    for DirectoryRow {
        raw_name,
        offset,
        length,
        ..
    } in rows
    {
        if offset < copied {
            continue;
        }
        file.bytes.extend_from_slice(&data[copied..offset]);
        copied = offset + length;
        let region = &data[offset..copied];
        let start = file.bytes.len();
        let mut stored = None;
        if is_compressed(region, 0) {
            match expand_region(ctx, region)? {
                Ok(expanded) if has_section_header(&expanded, &raw_name) => {
                    stored = Some(StoredRegion { offset, length });
                    file.bytes.extend_from_slice(&expanded);
                }
                outcome => {
                    let reason = outcome
                        .err()
                        .unwrap_or_else(|| "the expansion starts with another header".into());
                    file.losses
                        .push(unexpanded(&raw_name, start, region, &reason));
                    file.bytes.extend_from_slice(region);
                }
            }
        } else {
            file.bytes.extend_from_slice(region);
        }
        file.rows.push(DirectoryRow {
            raw_name,
            offset: start,
            length: file.bytes.len() - start,
            stored,
        });
    }
    file.bytes.extend_from_slice(&data[copied..]);
    Ok(Some(file))
}

fn expand_monolithic(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    body_offset: usize,
) -> Result<ExpandedFile, CodecError> {
    let (head, body) = data.split_at(body_offset);
    let mut file = ExpandedFile {
        bytes: head.to_vec(),
        rows: Vec::new(),
        losses: Vec::new(),
    };
    match expand_region(ctx, body)? {
        Ok(expanded) => file.bytes.extend_from_slice(&expanded),
        Err(reason) => {
            file.losses
                .push(unexpanded(UNEXPANDED_BODY, body_offset, body, &reason));
            file.bytes.extend_from_slice(body);
            file.rows.push(DirectoryRow {
                raw_name: UNEXPANDED_BODY.to_owned(),
                offset: body_offset,
                length: body.len(),
                stored: None,
            });
        }
    }
    Ok(file)
}

/// Whether a compressed stream starts at `offset`.
pub(crate) fn is_compressed(data: &[u8], offset: usize) -> bool {
    data.get(offset..)
        .is_some_and(|tail| tail.starts_with(UNIX_COMPRESS_MAGIC))
}

/// The expansion of one stream, or the reason why its framing does not expand.
fn expand_region(
    ctx: &DecodeContext<'_>,
    region: &[u8],
) -> Result<Result<Vec<u8>, String>, CodecError> {
    match crate::compress::decode(ctx, region, None) {
        Ok(Some(expanded)) => Ok(Ok(expanded)),
        Ok(None) => Ok(Err("invalid or incomplete LZW framing".into())),
        Err(CodecError::Malformed(reason)) => Ok(Err(reason)),
        Err(error) => Err(error),
    }
}

fn has_section_header(expanded: &[u8], raw_name: &str) -> bool {
    expanded
        .strip_prefix(b"#")
        .and_then(|rest| rest.strip_prefix(raw_name.as_bytes()))
        .is_some_and(|rest| rest.starts_with(b"\n"))
}

fn unexpanded(name: &str, offset: usize, region: &[u8], reason: &str) -> SectionExpansionLoss {
    SectionExpansionLoss {
        section_offset: offset,
        message: format!(
            "section `{name}` at offset {offset}, {} stored bytes: {reason}; expansion omitted; \
             source bytes retained",
            region.len()
        ),
        cause: Cause::Unreadable,
    }
}

#[cfg(test)]
mod tests;
