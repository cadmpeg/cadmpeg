// SPDX-License-Identifier: Apache-2.0
//! Bound concatenated text streams and keep their reference tables disjoint.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::{is_ws, Record, Token};
use crate::kernel_header::KernelFamily;
use cadmpeg_core::CodecError;
use std::ops::Range;

pub(super) fn next_header(bytes: &[u8], start: usize, table_complete: bool) -> Option<usize> {
    let mut pos = start;
    while pos < bytes.len() {
        while bytes.get(pos).is_some_and(|byte| is_ws(*byte)) {
            pos = pos.checked_add(1)?;
        }

        let tail = bytes.get(pos..)?;
        if tail.is_empty() {
            return None;
        }
        if !table_complete && !tail.first().is_some_and(u8::is_ascii_digit) {
            return None;
        }
        let end = tail
            .iter()
            .position(|byte| *byte == b'\n')
            .unwrap_or(tail.len());
        let line = tail.get(..end)?;

        let mut words = line
            .split(|byte| is_ws(*byte))
            .filter(|word| !word.is_empty());
        let fields: [Option<&[u8]>; 4] = std::array::from_fn(|_| words.next());
        let [first_field, ..] = fields;
        if first_field.is_some_and(|word| {
            KernelFamily::BOTH
                .iter()
                .any(|family| word == family.end_record().as_bytes())
        }) {
            return None;
        }
        if first_field.is_some_and(|word| word.len() >= 3)
            && fields.iter().all(|field| {
                field.is_some_and(|word| {
                    !word.is_empty()
                        && word.iter().all(u8::is_ascii_digit)
                        && std::str::from_utf8(word)
                            .ok()
                            .and_then(|word| word.parse::<u64>().ok())
                            .is_some()
                })
            })
            && words.next().is_none()
        {
            return Some(pos);
        }
        if !table_complete
            || line
                .iter()
                .any(|byte| matches!(byte, b'#' | b'{' | b'}' | b'@'))
        {
            return None;
        }
        if end == tail.len() {
            return None;
        }
        pos = pos.checked_add(end)?.checked_add(1)?;
    }
    None
}

fn definition_count(records: &[Record]) -> usize {
    crate::nurbs::toks::definitions(records).count()
}

fn scoped_reference(value: i64, base: usize, len: usize, total: usize) -> Option<i64> {
    if value < 0 {
        return Some(value);
    }
    let Ok(local) = usize::try_from(value) else {
        return Some(value);
    };
    let target = if local < len {
        base.checked_add(local)?
    } else if local < total {
        total.checked_add(local)?
    } else {
        local
    };
    i64::try_from(target).ok()
}

pub(super) fn rebase(records: &mut [Record], segments: &[Range<usize>]) -> Result<(), CodecError> {
    if segments.len() <= 1 {
        return Ok(());
    }

    let total_records = records.len();
    let total_definitions = definition_count(records);
    let mut definition_base = 0_usize;
    for segment in segments {
        let definition_len = definition_count(
            records
                .get(segment.clone())
                .ok_or_else(|| CodecError::malformed("SAT segment range is out of bounds"))?,
        );
        let segment_records = records
            .get_mut(segment.clone())
            .ok_or_else(|| CodecError::malformed("SAT segment range is out of bounds"))?;
        for record in segment_records {
            record.tokens.with_mut(|tokens| -> Result<(), CodecError> {
                for index in 0..tokens.len() {
                    let next1 = index.checked_add(1);
                    let next2 = index.checked_add(2);
                    let tok1 = next1.and_then(|at| tokens.get(at));
                    let tok2 = next2.and_then(|at| tokens.get(at));
                    let reference = matches!(tokens.get(index), Some(Token::SubtypeOpen))
                        && (matches!(tok1, Some(Token::Ident(name) | Token::SubIdent(name)) if name == "ref")
                            || matches!((tok1, tok2), (Some(Token::Long(_)), Some(Token::SubtypeClose))));
                    if reference {
                        let value_index = if matches!(tok1, Some(Token::Long(_))) {
                            next1
                        } else {
                            next2
                        };
                        if let Some(Token::Long(value)) =
                            value_index.and_then(|at| tokens.get_mut(at))
                        {
                            *value = scoped_reference(
                                *value,
                                definition_base,
                                definition_len,
                                total_definitions,
                            )
                            .ok_or_else(|| {
                                CodecError::malformed(
                                    "SAT subtype reference index overflows the combined table",
                                )
                            })?;
                        }
                    }
                    if let Some(Token::Ref(value)) = tokens.get_mut(index) {
                        *value =
                            scoped_reference(*value, segment.start, segment.len(), total_records)
                                .ok_or_else(|| {
                                    CodecError::malformed(
                                        "SAT entity reference index overflows the combined table",
                                    )
                                })?;
                    }
                }
                Ok(())
            })?;
        }
        definition_base = definition_base
            .checked_add(definition_len)
            .ok_or_else(|| CodecError::malformed("SAT subtype definition count overflows usize"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
