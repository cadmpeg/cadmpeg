// SPDX-License-Identifier: Apache-2.0
//! Fixed headers in a Hole Wizard catalogue record.

use crate::carchive::reader::{bad, Reader, Res};
use crate::layout::{hole_wizard_catalog_tail as tail, hole_wizard_data_header as header};

const CATALOG_CELL_OFFSET: usize = tail::SENTINEL + std::mem::size_of::<u32>();
const CATALOG_CELL_LEN: usize = tail::LEN - CATALOG_CELL_OFFSET;

/// Checks the data header and steps past it; the design reader reads its
/// fields (§2).
pub(super) fn read_header(reader: &mut Reader<'_>) -> Res<()> {
    if reader.pu32(reader.p + header::ONE)? != header::ONE_VALUE {
        return Err(bad("hole data header"));
    }
    reader.skip(header::LEN);
    Ok(())
}

/// Reads the control words before the catalogue tail: a little-endian u32 flag, `0` or `1`, and
/// two little-endian u32 words of any value.
pub(super) fn read_controls(reader: &mut Reader<'_>) -> Res<()> {
    if reader.u32()? > 1 {
        return Err(bad(format!("hole flag at +{}", reader.p)));
    }
    reader.u32()?;
    reader.u32()?;
    Ok(())
}

pub(super) fn read_catalog_tail(reader: &mut Reader<'_>) -> Res<[u8; CATALOG_CELL_LEN]> {
    let start = reader.p;
    if reader.pu32(start + tail::FIRST_ONE)? != tail::FIRST_ONE_VALUE
        || reader.pu32(start + tail::SECOND_ONE)? != tail::SECOND_ONE_VALUE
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

/// The bytes of a short record end: little-endian u32 `1` and eight zero bytes.
pub(super) const SHORT_END_LEN: usize = 12;

/// Whether a short record end stands at `at`, with the next declared or class-tagged object or
/// the end of the stream right after it.
pub(super) fn short_end_at(reader: &Reader<'_>, at: usize) -> bool {
    let end = at + SHORT_END_LEN;
    reader.pu32(at).is_ok_and(|word| word == 1)
        && reader.zeros(at + 4, SHORT_END_LEN - 4)
        && (end == reader.len() || super::objat(reader, end))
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

#[cfg(test)]
mod tests;
