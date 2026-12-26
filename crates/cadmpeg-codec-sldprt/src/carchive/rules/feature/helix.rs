// SPDX-License-Identifier: Apache-2.0
//! The helix feature (`moHelix_c`).

use super::{displays, f64s, feature, isblob, len_v, list, ptrs, sketch, BLOB_MARK};
use crate::carchive::reader::{bad, HelixWords, Reader, Res, V};

/// The values of the u32 word that follows the block after a helix's u32 `6`.
pub(super) const HELIX_FLAG_WORDS: [u32; 2] = [0, 1];

/// The bytes that open the table of range records a helix can carry in front of its display objects: a byte `1` and
/// u32 `2`.
pub(super) const HELIX_TABLE_MARK: [u8; 5] = [1, 2, 0, 0, 0];

/// The head of a range record of that table: u32 `8`, u32 `16` and u32 `1`.
pub(super) const HELIX_RECORD_HEAD: [u8; 12] = [8, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0];

pub(super) const HELIX_ZERO_RUN: usize = 200;

pub(super) fn skip_helix_zeros(reader: &mut Reader<'_>) -> Res<()> {
    let mut zeros = 0;
    while reader.byte(reader.p + zeros)? == 0 && zeros < HELIX_ZERO_RUN {
        zeros += 1;
    }
    reader.skip(zeros);
    Ok(())
}

/// The table of range records in front of a helix's display objects: [`HELIX_TABLE_MARK`] and records. A record is
/// [`HELIX_RECORD_HEAD`], a u32 count of `1` or `2` and that many f64. Returns the number of records, `0` where the
/// table is absent.
pub(super) fn helix_table(reader: &mut Reader<'_>) -> Res<usize> {
    if !reader.eq(reader.p, &HELIX_TABLE_MARK)
        || !reader.eq(reader.p + HELIX_TABLE_MARK.len(), &HELIX_RECORD_HEAD)
    {
        return Ok(0);
    }
    reader.skip(HELIX_TABLE_MARK.len());
    let mut records = 0;
    while reader.eq(reader.p, &HELIX_RECORD_HEAD) {
        reader.skip(HELIX_RECORD_HEAD.len());
        let count = reader.u32()?;
        if !matches!(count, 1 | 2) {
            return Err(bad("helix table record"));
        }
        for _ in 0..count {
            reader.f64()?;
        }
        records += 1;
    }
    Ok(records)
}

pub(super) fn helix_flag(reader: &mut Reader<'_>) -> Res<u32> {
    let word = reader.u32()?;
    if HELIX_FLAG_WORDS.contains(&word) {
        Ok(word)
    } else {
        Err(bad("helix u32 0 or 1"))
    }
}

/// The bytes between a helix's u32 `6` and its two flag words: six zero
/// bytes and an f64.
const HELIX_FLAGS_LEAD: usize = 14;

pub(crate) fn helix(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moHelix_c")?;
    reader.expect_bytes(&[0, 0], "helix u16 0")?;
    let found = reader.u16()?;
    ptrs(reader, usize::from(found))?;
    let mut length = 142;
    for found in std::iter::once(142_usize).chain((136..160).step_by(2)) {
        if isblob(reader, reader.p + found)? && reader.eq(reader.p + found + 10, &BLOB_MARK) {
            length = found;
            break;
        }
    }
    reader.skip(length);
    sketch::blob(reader)?;
    reader.expect_bytes(&[6, 0, 0, 0], "helix u32 6")?;
    reader.skip(HELIX_FLAGS_LEAD);
    let first = reader.u32()?;
    let flag = helix_flag(reader)?;
    if flag == 0 && first > 1 {
        return Err(bad(format!("helix flags {first} {flag}")));
    }
    let pitch_m = reader.pf64(reader.p + size_of::<f64>())?;
    let value = f64s(reader, 5)?;
    let number = reader.open.last().map(|(_, at)| *at);
    let number = number.and_then(|at| reader.feature_numbers.get(&at).copied());
    if let (Some(feature), true) = (number, first <= 1) {
        reader.helices.push(HelixWords {
            feature,
            along_normal: first == 1,
            clockwise: flag == 1,
            pitch_m,
        });
    }
    skip_helix_zeros(reader)?;
    let records = helix_table(reader)?;
    if records != 0 {
        skip_helix_zeros(reader)?;
    }
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    reader.expect_bytes(&[0], "helix u8 0")?;
    Ok(V::map([
        ("n", count),
        ("values", list(value)),
        ("flag", V::from(flag)),
        ("table", len_v(records)?),
        ("dims", len_v(dims.len())?),
    ]))
}
