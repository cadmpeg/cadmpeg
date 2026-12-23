// SPDX-License-Identifier: Apache-2.0
//! Fixed headers in a Hole Wizard catalogue record.

use crate::carchive::reader::{bad, Reader, Res, V};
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

/// The layout assumption a catalogue record whose close its two `CString` values leave out.
pub(super) const CLOSE_ABSENT_ASSUMED: &str =
    "hole catalogue: assume the record ends after its two strings where an object opens after them";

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

/// A data header: the bytes before its f64, and the f64.
#[derive(Debug, PartialEq)]
pub(super) struct Header {
    pub(super) native: [u8; header::DEPTH],
    pub(super) depth: f64,
}

/// Reads the data header and steps past it (§2). Its leading f64 is the
/// diameter.
pub(super) fn read_header(reader: &mut Reader<'_>) -> Res<Header> {
    let start = reader.p;
    if reader.pu32(start + header::ONE)? != header::ONE_VALUE {
        return Err(bad(format!("hole data header at +{start}")));
    }
    let depth = reader.pf64(start + header::DEPTH)?;
    let mut native = [0; header::DEPTH];
    for (index, byte) in native.iter_mut().enumerate() {
        *byte = reader.byte(start + index)?;
    }
    reader.skip(header::LEN);
    Ok(Header { native, depth })
}

/// The layout assumption a flag word among the zero bytes after the instance table.
pub(super) const INSTANCE_TAIL_FLAG_ASSUMED: &str =
    "hole instance tail: assume the u32 after the first four zero bytes is a flag of 0 or 1";

/// Reads the bytes after the instance table: four zero bytes, a little-endian u32 flag, 40 zero
/// bytes and a further little-endian u32 flag, each `0` or `1` (EV-150).
pub(super) fn read_instance_tail(reader: &mut Reader<'_>) -> Res<()> {
    reader.expect_zeros(instance_tail::FIRST_FLAG, "hole instance tail zero bytes")?;
    let first_at = reader.p;
    let first = reader.u32()?;
    if first > 1 {
        return Err(bad(format!("hole instance tail first flag at +{first_at}")));
    }
    if first == 1 {
        reader
            .layout_assumptions
            .push(INSTANCE_TAIL_FLAG_ASSUMED.to_owned());
    }
    reader.expect_zeros(
        instance_tail::FLAG - instance_tail::ZEROS,
        "hole instance tail zero bytes",
    )?;
    let flag_at = reader.p;
    if reader.u32()? > 1 {
        return Err(bad(format!("hole instance tail flag at +{flag_at}")));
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
    let first = reader.pu32(start + tail::FIRST_ONE)?;
    let second = reader.pu32(start + tail::SECOND_ONE)?;
    if !(first == 0 || first == tail::FIRST_ONE_VALUE)
        || !(second == 0 || second == tail::SECOND_ONE_VALUE)
        || reader.pu32(start + tail::SENTINEL)? != tail::SENTINEL_VALUE
    {
        return Err(bad(format!("hole catalogue tail at +{start}")));
    }
    let mut native = [0; CATALOG_CELL_LEN];
    for (index, byte) in native.iter_mut().enumerate() {
        *byte = reader.byte(start + CATALOG_CELL_OFFSET + index)?;
    }
    reader.skip(tail::LEN);
    Ok(native)
}

/// Whether the twenty-byte catalogue form ends after its two `CString` values: a declared,
/// class-tagged or named object follows them at once, or the stream ends, so the record writes no
/// u32 `0`, f64, closing u32 `1` or zero-byte suffix. The object states the form, and the reader
/// reports it as a layout assumption ([`CLOSE_ABSENT_ASSUMED`]).
pub(super) fn ends_after_catalogue_names(reader: &mut Reader<'_>) -> bool {
    let at = reader.p;
    let ends = at == reader.len()
        || super::objat(reader, at)
        || matches!(
            super::named_object_start(reader, at + 4, false),
            Ok(Some(start)) if start == at
        );
    if ends {
        reader
            .layout_assumptions
            .push(CLOSE_ABSENT_ASSUMED.to_owned());
    }
    ends
}

/// The bytes that end a record after its f64: little-endian u32 `1` and eight zero bytes.
const RECORD_END: [u8; 12] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// Whether an object starts at `at`. A zero byte before a class tag can read as the low byte of
/// another class tag; the tag one byte later is the object where the bytes after the first tag
/// start no nested object.
fn object_starts(reader: &Reader<'_>, at: usize) -> bool {
    super::objat(reader, at)
        && !(reader.eq(at, &[0])
            && super::objat(reader, at + 1)
            && super::objat(reader, at + 3)
            && !super::objat(reader, at + 2))
}

/// Reads the zero bytes that end a Hole Wizard record, up to the next declared or class-tagged
/// object or the end of the stream.
pub(super) fn read_zero_suffix(reader: &mut Reader<'_>, what: &str) -> Res<()> {
    while reader.p < reader.len() && !object_starts(reader, reader.p) {
        if reader.byte(reader.p)? != 0 {
            return Err(bad(format!("{what} at +{}", reader.p)));
        }
        reader.skip(1);
    }
    Ok(())
}

/// The most bytes of `0` and `1` that end a record where it writes no [`RECORD_END`] word.
const RECORD_END_LEAD: usize = 64;

/// The start of the next object, or the end of the stream, when bytes of `0` and `1` end the
/// record before it, within [`RECORD_END_LEAD`] bytes.
fn record_end_object(reader: &Reader<'_>) -> Option<usize> {
    let end = reader.p.checked_add(RECORD_END_LEAD)?.min(reader.len());
    (reader.p + 1..end)
        .find(|&at| object_starts(reader, at) && record_end_lead(reader, at))
        .or_else(|| {
            (reader.len() > reader.p
                && reader.len() - reader.p <= RECORD_END_LEAD
                && record_end_lead(reader, reader.len()))
            .then_some(reader.len())
        })
}

/// Whether the bytes from the reader to `at` hold bytes of `0` and `1`, with at most one thread
/// pitch among them.
fn record_end_lead(reader: &Reader<'_>, at: usize) -> bool {
    let flags = |from: usize, to: usize| {
        from <= to && reader.slice(from, to - from).iter().all(|&byte| byte <= 1)
    };
    if flags(reader.p, at) {
        return true;
    }
    (0..=PITCH_LEAD).step_by(4).any(|lead| {
        let pitch = reader.p + lead;
        pitch + 8 <= at
            && flags(reader.p, pitch)
            && flags(pitch + 8, at)
            && reader
                .pf64(pitch)
                .is_ok_and(|value| (PITCH_MIN_M..PITCH_MAX_M).contains(&value))
    })
}

/// Reads the end of a record after its f64: [`RECORD_END`], or, where the record writes no u32 `1`,
/// bytes of `0` and `1`, then its zero-byte suffix.
pub(super) fn read_record_end(reader: &mut Reader<'_>) -> Res<()> {
    if reader.eq(reader.p, &RECORD_END) {
        reader.skip(RECORD_END.len());
    } else if reader.pu32(reader.p).is_ok_and(|word| word == 1) {
        return Err(bad(format!("hole record end at +{}", reader.p)));
    } else if let Some(at) = record_end_object(reader) {
        reader.layout_assumptions.push(format!(
            "hole record at {}: assume the bytes of 0 and 1 before the next object end it",
            reader.p
        ));
        reader.p = at;
        return Ok(());
    } else {
        return Err(bad(format!("hole record end at +{}", reader.p)));
    }
    skip_pitch(reader)?;
    read_zero_suffix(reader, "hole suffix")
}

/// The bytes that close a catalogue record after its two `CString` values: an f64, a u32 `1` and
/// eight zero bytes.
const CLOSE_LEN: usize = 20;

/// The layout assumption a close that the end of the stream cuts short.
pub(super) const CLOSE_TRUNCATED_ASSUMED: &str =
    "hole catalogue: assume the record ends at the end of the stream inside its close";

/// Reads the bytes that close a catalogue record after its two `CString` values: u32 `0` and the
/// [`CLOSE_LEN`] bytes after it, or, where fewer than [`CLOSE_LEN`] zero bytes remain before the
/// end of the stream, those zero bytes to that end.
pub(super) fn read_close(reader: &mut Reader<'_>) -> Res<()> {
    reader.expect_zeros(4, "hole u32 0")?;
    let left = reader.len() - reader.p;
    if left < CLOSE_LEN && reader.zeros(reader.p, left) {
        reader
            .layout_assumptions
            .push(CLOSE_TRUNCATED_ASSUMED.to_owned());
        reader.p = reader.len();
        return Ok(());
    }
    reader.f64()?;
    read_record_end(reader)
}

/// The words that open a Hole Wizard's instance list: `0`, or `2` for the
/// flagged list.
const LIST_WORDS: [u32; 2] = [0, LIST_FLAGGED];
/// The word of the flagged instance list.
const LIST_FLAGGED: u32 = 2;
/// The most instances a Hole Wizard lists.
const LIST_MAX: u32 = 4096;
/// The most zero bytes before a Hole Wizard's thread pitch.
const PITCH_LEAD: usize = 20;
/// A thread pitch is less than this many metres.
const PITCH_MAX_M: f64 = 1.0;
/// The least length in metres that a thread pitch among the bytes of `0` and `1` can state. A
/// record's leading word read as an f64 is far below it.
const PITCH_MIN_M: f64 = 1.0e-5;

/// A Hole Wizard's instance list: a u32 word (`0`, or `2` for the flagged
/// list), a u32 count, that many u32 keys each with an f64, and the
/// bytes of [`instance_tail`] after them. The first flag word of those bytes
/// can hold u32 `1` after either word.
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
    read_instance_tail(reader)?;
    Ok(instances)
}

/// Skips the thread pitch that can close a Hole Wizard record: up to eight
/// zero bytes, the pitch in metres and a u32 `0` or `1`, which is absent where the next object
/// follows the pitch.
pub(super) fn skip_pitch(reader: &mut Reader<'_>) -> Res<()> {
    if let Some(lead) = (0..=PITCH_LEAD).step_by(4).find(|&lead| {
        reader.zeros(reader.p, lead)
            && reader
                .pf64(reader.p + lead)
                .is_ok_and(|value| value > 0.0 && value < PITCH_MAX_M)
            && (reader.pu32(reader.p + lead + 8).is_ok_and(|word| word <= 1)
                || super::objat(reader, reader.p + lead + 8))
    }) {
        reader.skip(lead);
        reader.f64()?;
        if !super::objat(reader, reader.p) {
            reader.u32()?;
        }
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
