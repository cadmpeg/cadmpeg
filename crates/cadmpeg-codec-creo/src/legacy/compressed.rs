// SPDX-License-Identifier: Apache-2.0
//! Expansion of a legacy ASCII file whose body is stored as Unix `compress`
//! streams
//! ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{splice, Splice};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;

use crate::compress::{expand_lzw_section, SectionExpansionLoss, UNIX_COMPRESS_MAGIC};

const UNEXPANDED_BODY: &str = "compressed_body";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirectoryRow {
    pub(crate) raw_name: String,
    pub(crate) offset: usize,
    pub(crate) length: usize,
    pub(crate) stored: Option<StoredRegion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoredRegion {
    pub(crate) offset: usize,
    pub(crate) length: usize,
}

pub(crate) struct ExpandedFile {
    pub(crate) bytes: Vec<u8>,
    pub(crate) rows: Vec<DirectoryRow>,
    pub(crate) losses: Vec<SectionExpansionLoss>,
}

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
    let mut edits = Vec::new();
    // Ends of the last row in the stored and in the expanded file.
    let (mut copied, mut written) = (0_usize, 0_usize);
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
        let Some(end) = offset.checked_add(length) else {
            return Ok(None);
        };
        let Some(region) = data.get(offset..end) else {
            return Ok(None);
        };
        let start = offset
            .checked_sub(copied)
            .and_then(|gap| written.checked_add(gap))
            .ok_or_else(|| CodecError::malformed("legacy expanded section offset overflow"))?;
        let mut stored = None;
        let mut expanded_length = length;
        if is_compressed(region, 0) {
            let expansion = expand_lzw_section(ctx, region, None)?.and_then(|expanded| {
                if has_section_header(&expanded, &raw_name) {
                    Ok(expanded)
                } else {
                    let reason = "the expansion starts with another header".to_owned();
                    Err((Cause::Unreadable, reason))
                }
            });
            match expansion {
                Ok(expanded) => {
                    stored = Some(StoredRegion { offset, length });
                    expanded_length = expanded.len();
                    edits.push(Splice {
                        range: offset..end,
                        with: expanded.into(),
                    });
                }
                Err(refusal) => file.losses.push(SectionExpansionLoss::omitted(
                    &raw_name, start, start, region, refusal,
                )),
            }
        }
        copied = end;
        written = start
            .checked_add(expanded_length)
            .ok_or_else(|| CodecError::malformed("legacy expanded section length overflow"))?;
        file.rows.push(DirectoryRow {
            raw_name,
            offset: start,
            length: expanded_length,
            stored,
        });
    }
    file.bytes = splice(data, &mut edits)
        .map_err(|error| CodecError::malformed(format_args!("legacy expansion: {error}")))?;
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
    match expand_lzw_section(ctx, body, None)? {
        Ok(expanded) => file.bytes.extend_from_slice(&expanded),
        Err(refusal) => {
            file.losses.push(SectionExpansionLoss::omitted(
                UNEXPANDED_BODY,
                body_offset,
                body_offset,
                body,
                refusal,
            ));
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

pub(crate) fn is_compressed(data: &[u8], offset: usize) -> bool {
    data.get(offset..)
        .is_some_and(|tail| tail.starts_with(UNIX_COMPRESS_MAGIC))
}

fn has_section_header(expanded: &[u8], raw_name: &str) -> bool {
    expanded
        .strip_prefix(b"#")
        .and_then(|rest| rest.strip_prefix(raw_name.as_bytes()))
        .is_some_and(|rest| rest.starts_with(b"\n"))
}

#[cfg(test)]
mod tests;
