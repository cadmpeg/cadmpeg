// SPDX-License-Identifier: Apache-2.0
//! Fixed headers in a Hole Wizard catalogue record.

use crate::carchive::reader::{bad, Reader, Res, V};
use crate::layout::{hole_wizard_catalog_tail as tail, hole_wizard_data_header as header};

const CATALOG_CELL_OFFSET: usize = tail::SENTINEL + std::mem::size_of::<u32>();
const CATALOG_CELL_LEN: usize = tail::LEN - CATALOG_CELL_OFFSET;

#[derive(Debug, PartialEq)]
pub(super) struct Header {
    pub(super) native: [u8; header::DIAMETER],
    pub(super) diameter: f64,
}

pub(super) fn read_header(reader: &mut Reader<'_>) -> Res<Header> {
    let start = reader.p;
    let diameter = reader.pf64(start + header::DIAMETER)?;
    if reader.pu32(start + header::ONE)? != header::ONE_VALUE {
        return Err(bad("hole data header"));
    }
    let mut native = [0; header::DIAMETER];
    for (index, byte) in native.iter_mut().enumerate() {
        *byte = reader.byte(start + index)?;
    }
    reader.skip(header::LEN);
    Ok(Header { native, diameter })
}

pub(super) fn read_catalog_tail(reader: &mut Reader<'_>) -> Res<[u8; CATALOG_CELL_LEN]> {
    let start = reader.p;
    let first = reader.pu32(start + tail::FIRST_ONE)?;
    let second = reader.pu32(start + tail::SECOND_ONE)?;
    if !(first == 0 || first == tail::FIRST_ONE_VALUE)
        || !(second == 0 || second == tail::SECOND_ONE_VALUE)
        || reader.pu32(start + tail::SENTINEL)? != tail::SENTINEL_VALUE
    {
        return Err(bad("hole catalogue tail"));
    }
    let mut native = [0; CATALOG_CELL_LEN];
    for (index, byte) in native.iter_mut().enumerate() {
        *byte = reader.byte(start + CATALOG_CELL_OFFSET + index)?;
    }
    reader.skip(tail::LEN);
    Ok(native)
}

pub(super) fn finish(reader: &mut Reader<'_>) -> Res<()> {
    while reader.p < reader.len() && !super::objat(reader, reader.p) {
        if reader.byte(reader.p)? != 0 {
            return Err(bad("hole suffix"));
        }
        reader.skip(1);
    }
    Ok(())
}

/// The words that open a Hole Wizard's instance list: `0`, or `2` for the
/// flagged list.
const LIST_WORDS: [u32; 2] = [0, LIST_FLAGGED];
/// The word of the flagged instance list.
const LIST_FLAGGED: u32 = 2;
/// The most instances a Hole Wizard lists.
const LIST_MAX: u32 = 4096;
/// The zero bytes after a Hole Wizard's instance list.
const LIST_ZEROS: usize = 52;
/// The most zero bytes before a Hole Wizard's thread pitch.
const PITCH_LEAD: usize = 8;
/// A thread pitch is less than this many metres.
const PITCH_MAX_M: f64 = 1.0;

/// A Hole Wizard's instance list: a u32 word (`0`, or `2` for the flagged
/// list), a u32 count, that many u32 keys each with an f64, and 52 zero
/// bytes, which hold u32 `1` at +4 in the flagged list.
pub(super) fn read_instances(reader: &mut Reader<'_>) -> Res<Vec<V>> {
    let listed = reader.u32()?;
    if !LIST_WORDS.contains(&listed) {
        return Err(bad(format!("hole list word {listed}")));
    }
    let count = reader.u32()?;
    if count > LIST_MAX {
        return Err(bad("hole instance count"));
    }
    let mut instances = Vec::new();
    for _ in 0..count {
        let key = reader.u32()?;
        let value = reader.f64()?;
        instances.push(V::List(vec![V::from(key), V::from(value)]));
    }
    if listed == LIST_FLAGGED && reader.zeros(reader.p, 4) && reader.eq(reader.p + 4, &[1, 0, 0, 0])
    {
        reader.skip(8);
        reader.expect_zeros(LIST_ZEROS - 8, "hole 52 zero after the flag")?;
    } else {
        reader.expect_zeros(LIST_ZEROS, "hole 52 zero")?;
    }
    Ok(instances)
}

/// Skips the thread pitch that can close a Hole Wizard record: up to eight
/// zero bytes, the pitch in metres and a u32 `0` or `1`.
pub(super) fn skip_pitch(reader: &mut Reader<'_>) -> Res<()> {
    if let Some(lead) = (0..=PITCH_LEAD).step_by(4).find(|&lead| {
        reader.zeros(reader.p, lead)
            && reader
                .pf64(reader.p + lead)
                .is_ok_and(|value| value > 0.0 && value < PITCH_MAX_M)
            && reader.pu32(reader.p + lead + 8).is_ok_and(|word| word <= 1)
    }) {
        reader.skip(lead);
        reader.f64()?;
        reader.u32()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

pub(super) fn read_body_scope(reader: &mut Reader<'_>) -> Res<super::V> {
    use super::{isclass, ptrs, u32s, V};

    let word = reader.pu16(reader.p)?;
    let bodies = if 0 < word && word < 64 && isclass(reader, reader.p + 2, &["moCompSolidBody_c"])?
    {
        let count = reader.u16()?;
        Some(ptrs(reader, usize::from(count))?)
    } else {
        None
    };
    let count = if bodies.is_some() {
        Some(reader.u32()?)
    } else {
        let count = super::hole_body_ids_at(reader);
        if count.is_some() {
            reader.skip(4);
        }
        count
    };
    let Some(count) = count else {
        return Ok(V::None);
    };
    if count > super::HOLE_BODY_IDS {
        return Err(bad("hole body ids"));
    }
    let ids = u32s(reader, count)?;
    let words = u32s(reader, 4)?;
    Ok(V::map([
        (
            "bodies",
            bodies.map_or(V::None, |bodies| {
                V::List(bodies.into_iter().map(V::from).collect())
            }),
        ),
        ("ids", V::List(ids)),
        ("words", V::List(words)),
    ]))
}
