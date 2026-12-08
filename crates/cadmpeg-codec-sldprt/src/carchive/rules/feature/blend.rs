// SPDX-License-Identifier: Apache-2.0
//! The loft options block of a `moBlend_c` object.

use super::{bodyhead, feature, objat, units, PMARK};
use crate::carchive::reader::{bad, Reader, Res, V};
use crate::layout::blend_options_block as options;

/// The cross-section class of a loft: a `moGeneralCurveRef_w` that holds a `moCompProfile_c`.
const CROSS_SECTION: &[&str] = &["moGeneralCurveRef_w"];

/// `moBlend_c`: a loft. The feature, the body head and the mark record are those of an extrusion.
/// A u32 and a u16 that hold the same cross-section count, the cross-sections, u32 `0` and the
/// options block follow. A body head with several bodies is refused.
pub(super) fn read(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moBlend_c")?;
    let head = bodyhead(reader, "moBlend_c")?;
    if head.get("g").as_int() != Some(0) {
        return Err(bad("moBlend_c head bodies"));
    }
    if head.get("x").as_int() == Some(1) {
        units(reader)?;
    }
    reader.ptr(Some(PMARK))?;
    let total = reader.u32()?;
    let sections = reader.u16()?;
    if total != u32::from(sections) {
        return Err(bad("loft cross-section count"));
    }
    for _ in 0..sections {
        reader.ptr(Some(CROSS_SECTION))?;
    }
    reader.expect_zeros(4, "loft u32 0")?;
    read_options(reader)?;
    Ok(V::map([("n", count), ("sections", V::from(sections))]))
}

/// Reads the fixed-length options block that follows the cross-sections of a loft. The block is
/// refused unless each of its fixed fields holds the stated value. The block's other bytes are
/// skipped: their meaning is open (DR-1191).
fn read_options(reader: &mut Reader<'_>) -> Res<()> {
    let start = reader.p;
    if start
        .checked_add(options::LEN)
        .is_none_or(|end| end > reader.len())
    {
        return Err(bad("loft options block: short"));
    }
    let fixed_words = reader.pu32(start + options::ONE)? == options::ONE_VALUE
        && reader.pu32(start + options::ZERO)? == options::ZERO_VALUE;
    let fixed_bytes = reader.eq(start + options::ZERO_F64, &options::ZERO_F64_VALUE)
        && reader.eq(start + options::ZERO_RUN, &options::ZERO_RUN_VALUE)
        && reader.eq(start + options::ZERO_GAP, &options::ZERO_GAP_VALUE)
        && reader.eq(start + options::FLAGS_LEAD, &options::FLAGS_LEAD_VALUE)
        && reader.eq(start + options::FLAGS_TAIL, &options::FLAGS_TAIL_VALUE);
    let unit_slots = [
        (options::UNIT_FIRST, options::UNIT_FIRST_VALUE),
        (options::UNIT_SECOND, options::UNIT_SECOND_VALUE),
        (options::UNIT_THIRD, options::UNIT_THIRD_VALUE),
    ];
    let mut fixed_units = true;
    for (offset, value) in unit_slots {
        fixed_units &= reader.pf64(start + offset)?.to_bits() == value.to_bits();
    }
    if !(fixed_words && fixed_bytes && fixed_units) {
        return Err(bad("loft options block"));
    }
    reader.skip(options::LEN);
    if reader.p < reader.len() && !objat(reader, reader.p) {
        return Err(bad("loft options block: bytes after"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
