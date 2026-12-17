// SPDX-License-Identifier: Apache-2.0
//! Fixed headers in a Hole Wizard catalogue record.

use crate::carchive::reader::{bad, Reader, Res};
use crate::layout::{
    hole_instance_tail as instance_tail, hole_wizard_catalog_tail as tail,
    hole_wizard_catalog_tail_short as short_tail, hole_wizard_data_header as header,
    hole_wizard_face_form_lead as face_lead, hole_wizard_second_data_form as second,
};

const CATALOG_CELL_OFFSET: usize = short_tail::LEN;
const CATALOG_CELL_LEN: usize = tail::LEN - CATALOG_CELL_OFFSET;

/// The layout assumption a catalogue prefix that ends at its sentinel records.
pub(super) const SHORT_PREFIX_ASSUMED: &str =
    "hole catalogue: assume the eight native bytes are absent where no CString follows the sentinel";

/// The `swVersion` below which a catalogue prefix can end at its sentinel.
const SHORT_PREFIX_BELOW: u32 = 10000;

/// Reads the face form of a data record in place of the data header, when a little-endian u32
/// `0` or `1` and a `moSingleFaceRef_w` object stand at the reader: the u32, the face reference and
/// its in-context support, which is the first 36 bytes of the second data form (the face form of
/// the handle block, four f64 and u32 `0`), then the second form's two identifiers, f64 `0` and
/// u32 `1` (EV-150). Returns whether the form stood there.
pub(super) fn read_face_form(reader: &mut Reader<'_>) -> Res<bool> {
    if !matches!(reader.pu32(reader.p), Ok(0 | 1))
        || !super::isclass(reader, reader.p + face_lead::LEN, &["moSingleFaceRef_w"])?
    {
        return Ok(false);
    }
    reader.skip(face_lead::LEN);
    reader.ptr(Some(&["moSingleFaceRef_w"]))?;
    crate::carchive::rules::sketch::support(reader, 1)?;
    reader.skip(second::DEPTH - second::FIRST_IDENTIFIER);
    if reader.f64()? != second::DEPTH_VALUE || reader.u32()? != second::ONE_VALUE {
        return Err(bad(format!("hole face form tail at +{}", reader.p)));
    }
    Ok(true)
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

/// Steps past a catalogue prefix that ends at its sentinel, in a file below [`SHORT_PREFIX_BELOW`]:
/// the eight native bytes are absent when a declared or class-tagged object, or the end of the
/// stream, follows the sentinel and a Unicode `CString` does not stand eight bytes after it. The
/// form is decided from the bytes of the object that follows the sentinel, so the reader reports
/// it as a layout assumption ([`SHORT_PREFIX_ASSUMED`]). Returns whether the short prefix stood at
/// the reader.
pub(super) fn take_short_catalog_prefix(reader: &mut Reader<'_>) -> bool {
    let version = super::ver_or(reader, 0);
    let at = reader.p;
    let ends = version != 0
        && version < SHORT_PREFIX_BELOW
        && reader.pu32(at + short_tail::FIRST_ONE) == Ok(short_tail::FIRST_ONE_VALUE)
        && reader.pu32(at + short_tail::SECOND_ONE) == Ok(short_tail::SECOND_ONE_VALUE)
        && reader.pu32(at + short_tail::SENTINEL) == Ok(short_tail::SENTINEL_VALUE)
        && (at + short_tail::LEN == reader.len() || super::objat(reader, at + short_tail::LEN))
        && !reader.eq(at + tail::LEN, &[0xff, 0xfe, 0xff]);
    if ends {
        reader
            .layout_assumptions
            .push(SHORT_PREFIX_ASSUMED.to_owned());
        reader.skip(short_tail::LEN);
    }
    ends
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

/// Reads the zero bytes that end a Hole Wizard record, up to the next declared or class-tagged
/// object or the end of the stream.
pub(super) fn read_zero_suffix(reader: &mut Reader<'_>, what: &str) -> Res<()> {
    while reader.p < reader.len() && !super::objat(reader, reader.p) {
        if reader.byte(reader.p)? != 0 {
            return Err(bad(what));
        }
        reader.skip(1);
    }
    Ok(())
}

/// Reads the end of a record after its f64: [`RECORD_END`], then its zero-byte suffix.
pub(super) fn read_record_end(reader: &mut Reader<'_>) -> Res<()> {
    reader.expect_bytes(&RECORD_END, "hole record end")?;
    read_zero_suffix(reader, "hole suffix")
}

#[cfg(test)]
mod tests;
