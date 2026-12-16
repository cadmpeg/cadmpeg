// SPDX-License-Identifier: Apache-2.0
//! Fixed headers in a Hole Wizard catalogue record.

use crate::carchive::reader::{bad, Reader, Res};
use crate::layout::{
    hole_instance_tail as instance_tail, hole_wizard_catalog_tail as tail,
    hole_wizard_data_header as header,
};

const CATALOG_CELL_OFFSET: usize = tail::SENTINEL + std::mem::size_of::<u32>();
const CATALOG_CELL_LEN: usize = tail::LEN - CATALOG_CELL_OFFSET;

/// Whether the face form of a data record starts at the reader: a little-endian u32, `0` or `1`,
/// and a `moSingleFaceRef_w` object.
pub(super) fn face_form_at(reader: &Reader<'_>) -> Res<bool> {
    Ok(matches!(reader.pu32(reader.p), Ok(0 | 1))
        && super::isclass(reader, reader.p + FACE_FORM_LEAD, &["moSingleFaceRef_w"])?)
}

/// The bytes before the face reference of a data record's face form: a little-endian u32.
const FACE_FORM_LEAD: usize = 4;

/// Reads the face form in place of the data header: the u32, the face reference and its
/// in-context support (the face form of the handle block, four f64 and u32 `0`), two little-endian
/// u32 identifiers, and the data header's f64 `0` and u32 `1` (EV-150).
pub(super) fn read_face_form(reader: &mut Reader<'_>) -> Res<()> {
    reader.skip(FACE_FORM_LEAD);
    reader.ptr(Some(&["moSingleFaceRef_w"]))?;
    if !super::objat(reader, reader.p) {
        crate::carchive::rules::sketch::support(reader, 1)?;
    }
    reader.u32()?;
    reader.u32()?;
    reader.expect_zeros(header::ONE - header::DEPTH, "hole face form f64 0")?;
    if reader.u32()? != header::ONE_VALUE {
        return Err(bad("hole face form u32 1"));
    }
    Ok(())
}

/// Checks the data header and steps past it; the design reader reads its
/// fields (§2).
pub(super) fn read_header(reader: &mut Reader<'_>) -> Res<()> {
    if reader.pu32(reader.p + header::ONE)? != header::ONE_VALUE {
        return Err(bad("hole data header"));
    }
    reader.skip(header::LEN);
    Ok(())
}

/// Reads the bytes after the instance table: 48 zero bytes and a little-endian u32, `0` or `1`
/// (EV-150).
pub(super) fn read_instance_tail(reader: &mut Reader<'_>) -> Res<()> {
    reader.expect_zeros(instance_tail::FLAG, "hole instance tail zero bytes")?;
    if reader.u32()? > 1 {
        return Err(bad(format!("hole instance tail flag at +{}", reader.p)));
    }
    Ok(())
}

/// Reads the words before the catalogue tail: a little-endian u32 flag, `0` or `1`, and two
/// little-endian u32 words (EV-150).
pub(super) fn read_catalog_words(reader: &mut Reader<'_>) -> Res<()> {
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

/// The bytes that end a record after its f64: little-endian u32 `1` and eight zero bytes.
const RECORD_END: [u8; 12] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// Reads the end of a record after its f64: [`RECORD_END`], then zero bytes up to the next
/// declared or class-tagged object or the end of the stream.
pub(super) fn read_record_end(reader: &mut Reader<'_>) -> Res<()> {
    reader.expect_bytes(&RECORD_END, "hole record end")?;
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
