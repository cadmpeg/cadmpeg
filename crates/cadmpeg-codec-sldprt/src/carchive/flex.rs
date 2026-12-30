// SPDX-License-Identifier: Apache-2.0
//! The block of a flex (`moBendingData_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::reader::Reader;
use crate::layout::{flex_data as data, flex_tail as tail};

const DATA_CLASS: &str = "moBendingData_c";
const BODY_CLASS: &str = "moCompSolidBody_c";
/// The number of an object that has none.
const UNNUMBERED: u32 = u32::MAX;
/// The zero bytes between the identifiers of the last body and the block: eight, and a u16.
const LEAD: usize = 10;
/// How far the two distances to the trim planes can lie from the length between them, in metres.
const EPS_FLEX_LENGTH_M: f64 = 1.0e-9;

/// The values that the object of a flex holds, in metres and radians.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WalkedFlex {
    pub(crate) at: usize,
    pub(crate) origin_m: [f64; 3],
    /// The nine values of the three axes, as stored.
    pub(crate) axes: [[f64; 3]; 3],
    pub(crate) angle: f64,
    /// The length between the trim planes along the neutral plane.
    pub(crate) length_m: f64,
    pub(crate) kind: u32,
    /// How far each trim plane stands inside the extent of the bodies. A plane outside has a
    /// distance below zero.
    pub(crate) trims_m: Option<[f64; 2]>,
}

/// The flexes that the walk of `reader` read, in stream order.
pub(super) fn flexes(reader: &Reader<'_>) -> Vec<WalkedFlex> {
    let blocks = 0..reader.trace.len();
    let blocks = blocks.filter(|index| {
        let object = reader.trace.get(*index);
        object.is_some_and(|object| &*object.class == DATA_CLASS)
    });
    blocks.filter_map(|index| flex(reader, index)).collect()
}

/// The flex whose data is the object `index` of the trace.
fn flex(reader: &Reader<'_>, index: usize) -> Option<WalkedFlex> {
    let object = reader.trace.get(index)?;
    let after = reader.trace.get(index.checked_add(1)?..)?;
    let numbered = |at: &usize| {
        let number = reader.feature_numbers.get(at);
        number.is_some_and(|number| *number != UNNUMBERED)
    };
    let next = after.iter().find(|object| numbered(&object.at));
    let next = next.map_or(reader.len(), |object| object.at);
    let bodies = after.iter().take_while(|object| object.at < next);
    let body = bodies.filter(|object| &*object.class == BODY_CLASS).last();
    let ids = *reader.ends.get(&body?.at)?;
    let count = usize::try_from(reader.pu32(ids).ok()?).ok()?;
    let mark = count.checked_mul(4)?.checked_add(ids.checked_add(4)?)?;
    let lead = mark.checked_add(4)?;
    if mark >= next || !reader.ffs(mark, 4) || !reader.zeros(lead, LEAD) {
        return None;
    }
    let block = lead.checked_add(LEAD)?;
    let value = |offset: usize| {
        let value = reader.pf64(block.checked_add(offset)?).ok()?;
        value.is_finite().then_some(value)
    };
    let triple = |offset: usize| {
        Some([
            value(offset)?,
            value(offset.checked_add(8_usize)?)?,
            value(offset.checked_add(16_usize)?)?,
        ])
    };
    let length_m = value(data::LENGTH)?;
    let planes = value(data::BELOW)? + value(data::ABOVE)?;
    let fits = (planes - length_m).abs() <= EPS_FLEX_LENGTH_M;
    if !fits || reader.pu32(block.checked_add(data::WORD)?).ok()? != data::WORD_VALUE {
        return None;
    }
    Some(WalkedFlex {
        at: object.at,
        origin_m: triple(data::ORIGIN)?,
        axes: [
            triple(data::AXES)?,
            triple(data::AXES.checked_add(24_usize)?)?,
            triple(data::AXES.checked_add(48_usize)?)?,
        ],
        angle: value(data::ANGLE)?,
        length_m,
        kind: reader.pu32(block.checked_add(data::KIND)?).ok()?,
        trims_m: trims(reader, block.checked_add(data::LEN)?, next),
    })
}

/// The trims at the end of the flex, which stands between `from` and `end`.
fn trims(reader: &Reader<'_>, from: usize, end: usize) -> Option<[f64; 2]> {
    let at = end.checked_sub(tail::LEN).filter(|at| *at >= from)?;
    let word = |offset: usize| reader.pu32(at.checked_add(offset)?).ok();
    let framed = word(tail::WORD)? == tail::WORD_VALUE
        && word(tail::LAST)? == tail::LAST_VALUE
        && reader.eq(at.checked_add(tail::ZERO)?, &tail::ZERO_VALUE);
    let value = |offset: usize| {
        let value = reader
            .pf64(at.checked_add(tail::TRIMS)?.checked_add(offset)?)
            .ok()?;
        value.is_finite().then_some(value)
    };
    framed.then_some([value(0)?, value(8)?])
}

#[cfg(test)]
mod tests {
    use super::{data, flexes, tail, WalkedFlex, LEAD};
    use crate::carchive::reader::Trace;
    use crate::test_support::carchive::read_with;

    /// The start of the block after a body that has two identifiers.
    const BLOCK: usize = 20 + 4 + 8 + 4 + LEAD;
    const END: usize = BLOCK + data::LEN + 40 + tail::LEN;

    fn walk(edit: impl FnOnce(&mut Vec<u8>)) -> Vec<WalkedFlex> {
        let mut bytes = vec![0; END + 10];
        let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
        put(20, &2_u32.to_le_bytes());
        put(32, &[0xff; 4]);
        for (offset, value) in [
            (data::ORIGIN + 8, -0.09),
            (data::AXES + 16, 1.0),
            (data::AXES + 32, 1.0),
            (data::AXES + 48, 1.0),
            (data::ANGLE, 3.0),
            (data::LENGTH, 0.06),
            (data::BELOW, 0.05),
            (data::ABOVE, 0.01),
        ] {
            put(BLOCK + offset, &f64::to_le_bytes(value));
        }
        put(BLOCK + data::KIND, &20200_u32.to_le_bytes());
        put(BLOCK + data::WORD, &1_u32.to_le_bytes());
        let last = END - tail::LEN;
        put(last, &1_u32.to_le_bytes());
        put(last + tail::TRIMS, &(-0.03_f64).to_le_bytes());
        put(last + tail::TRIMS + 8, &0.012_f64.to_le_bytes());
        put(last + tail::LAST, &3_u32.to_le_bytes());
        edit(&mut bytes);
        read_with(&bytes, None, |reader| {
            for (class, at) in [
                ("moBending_c", 0),
                ("moBendingData_c", 8),
                ("moCompSolidBody_c", 10),
                ("moAngleParameter_c", BLOCK + data::LEN + 4),
                ("moCut_c", END),
            ] {
                reader.trace.push(Trace {
                    class: class.into(),
                    body: at + 2,
                    at,
                });
            }
            reader.ends.insert(10, 20);
            reader
                .feature_numbers
                .insert(BLOCK + data::LEN + 4, u32::MAX);
            reader.feature_numbers.insert(END, 12);
            flexes(reader)
        })
    }

    #[test]
    fn a_flex_holds_its_axes_its_bend_and_its_signed_trims() {
        let read = walk(|_| {});
        let expected = WalkedFlex {
            at: 8,
            origin_m: [0.0, -0.09, 0.0],
            axes: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            angle: 3.0,
            length_m: 0.06,
            kind: 20200,
            trims_m: Some([-0.03, 0.012]),
        };
        assert_eq!(read, [expected]);
    }

    #[test]
    fn a_flex_whose_values_do_not_fit_is_unread() {
        let word = |at: usize| walk(|bytes| bytes[at] = 2);
        for at in [32, 36, BLOCK - 1, BLOCK + data::WORD] {
            assert!(word(at).is_empty(), "{at}");
        }
        let length = 0.07_f64.to_le_bytes();
        let longer = walk(|bytes| {
            bytes[BLOCK + data::LENGTH..][..8].copy_from_slice(&length);
        });
        assert!(longer.is_empty());
        for at in [END - 26, END - 6, END - 1] {
            assert_eq!(word(at)[0].trims_m, None, "{at}");
        }
    }
}
