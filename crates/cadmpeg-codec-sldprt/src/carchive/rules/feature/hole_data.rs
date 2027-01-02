// SPDX-License-Identifier: Apache-2.0
//! Fixed headers in a Hole Wizard catalogue record.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::carchive::reader::{bad, Reader, Res, V};
use crate::layout::{
    hole_instance_tail as instance_tail, hole_wizard_catalog_tail as tail,
    hole_wizard_catalog_tail_short as short_tail, hole_wizard_data_header as header,
    hole_wizard_face_form_lead as face_lead, hole_wizard_record_end_sentinel as sentinel_end,
    hole_wizard_second_data_form as second,
};
use cadmpeg_core::decode::View;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

const CATALOG_CELL_OFFSET: usize = short_tail::LEN;
const CATALOG_CELL_LEN: usize = tail::LEN - CATALOG_CELL_OFFSET;

/// The layout assumption a catalogue prefix that ends at its sentinel records.
pub(super) const SHORT_PREFIX_ASSUMED: &str =
    "hole catalogue: assume the eight native bytes are absent where no CString follows the sentinel";

/// The `swVersion` below which a catalogue prefix can end at its sentinel.
const SHORT_PREFIX_BELOW: u32 = 10000;

pub(super) const CLOSE_ABSENT_ASSUMED: &str =
    "hole catalogue: assume the record ends after its two strings where an object opens after them";

/// The largest end condition code that a u32 before a face reference holds.
const FACE_FORM_WORD_MAX: u32 = 9;

/// Reads the face form of a data record in place of the data header, when a little-endian u32
/// from `0` to `9` and a `moSingleFaceRef_w` object stand at the reader: the u32, the face reference and
/// its in-context support, which is the first 36 bytes of the second data form (the face form of
/// the handle block, four f64 and u32 `0`), then the second form's two identifiers, f64 `0` and
/// u32 `1` (EV-150). Returns whether the form stood there.
pub(super) fn read_face_form(reader: &mut Reader<'_>) -> Res<bool> {
    const SECOND_DEPTH_SKIP: usize = second::DEPTH - second::FIRST_IDENTIFIER;
    let Some(ref_at) = reader.p.checked_add(face_lead::LEN) else {
        return Ok(false);
    };
    if !matches!(reader.pu32(reader.p), Ok(0..=FACE_FORM_WORD_MAX))
        || !super::isclass(reader, ref_at, &["moSingleFaceRef_w"])?
    {
        return Ok(false);
    }
    reader.skip(face_lead::LEN);
    reader.ptr(Some(&["moSingleFaceRef_w"]))?;
    crate::carchive::rules::sketch::support(reader, 1)?;
    reader.skip(SECOND_DEPTH_SKIP);
    if reader.f64()? != second::DEPTH_VALUE || reader.u32()? != second::ONE_VALUE {
        return Err(bad(format!("hole face form tail at +{}", reader.p)));
    }
    Ok(true)
}

#[derive(Debug, PartialEq)]
pub(super) struct Header {
    pub(super) native: [u8; header::DEPTH],
    pub(super) depth: f64,
}

pub(crate) const THIRD_WORDS: [u32; 2] = [0, 3];

/// Checks whether a Hole Wizard data header slice holds `header::ONE_VALUE`.
pub(crate) fn data_header_valid(bytes: &[u8]) -> bool {
    View::u32_le_at(bytes, header::ONE) == Some(header::ONE_VALUE)
}

/// Checks whether a 56-byte slice holds the second Hole Wizard data form.
pub(crate) fn is_second_form(bytes: &[u8]) -> bool {
    let f64_is = |at: usize, value: f64| {
        View::f64_le_at(bytes, at).map(f64::to_bits) == Some(value.to_bits())
    };
    f64_is(second::FIRST_SIGN, second::FIRST_SIGN_VALUE)
        && f64_is(second::FIRST_UNIT, second::FIRST_UNIT_VALUE)
        && f64_is(second::SECOND_UNIT, second::SECOND_UNIT_VALUE)
        && f64_is(second::SECOND_SIGN, second::SECOND_SIGN_VALUE)
        && View::u32_le_at(bytes, second::SEPARATOR) == Some(second::SEPARATOR_VALUE)
        && f64_is(second::DEPTH, second::DEPTH_VALUE)
        && View::u32_le_at(bytes, second::ONE) == Some(second::ONE_VALUE)
}

/// The names and words of a Hole Wizard record that follow its data header.
/// `T` is what the caller keeps of a string.
pub(crate) struct Designation<T> {
    pub(crate) hole_type: u32,
    pub(crate) family: u32,
    pub(crate) third: u32,
    pub(crate) standard: T,
    pub(crate) kind: T,
    pub(crate) size: T,
}

/// Reads two leading names, three words and the three catalogue strings
/// (standard, type, size) from `source` (§2).
pub(crate) fn designation<S, T, E>(
    source: &mut S,
    text: impl Fn(&mut S) -> Result<T, E>,
    word: impl Fn(&mut S) -> Result<u32, E>,
) -> Result<Designation<T>, E> {
    text(source)?;
    text(source)?;
    Ok(Designation {
        hole_type: word(source)?,
        family: word(source)?,
        third: word(source)?,
        standard: text(source)?,
        kind: text(source)?,
        size: text(source)?,
    })
}

/// Reads the data header and steps past it (§2). Its leading f64 is the
/// depth (or zero).
pub(super) fn read_header(reader: &mut Reader<'_>) -> Res<Header> {
    let start = reader.p;
    if start
        .checked_add(header::LEN)
        .is_none_or(|end| end > reader.len())
    {
        return Err(crate::carchive::reader::Stop::End(start));
    }
    if !data_header_valid(reader.slice(start, header::LEN)) {
        return Err(bad(format!("hole data header at +{start}")));
    }
    let depth_at = start
        .checked_add(header::DEPTH)
        .ok_or(crate::carchive::reader::Stop::End(start))?;
    let depth = reader.pf64(depth_at)?;
    let mut native = [0; header::DEPTH];
    for (index, byte) in native.iter_mut().enumerate() {
        let byte_at = start
            .checked_add(index)
            .ok_or(crate::carchive::reader::Stop::End(start))?;
        *byte = reader.byte(byte_at)?;
    }
    reader.skip(header::LEN);
    Ok(Header { native, depth })
}

pub(super) const INSTANCE_TAIL_FLAG_ASSUMED: &str =
    "hole instance tail: assume the u32 after the first four zero bytes is a flag of 0 or 1";

/// Reads the bytes after the instance table: four zero bytes, a little-endian u32 flag, 40 zero
/// bytes and a further little-endian u32 flag, each `0` or `1` (EV-150).
pub(super) fn read_instance_tail(reader: &mut Reader<'_>) -> Res<()> {
    const INSTANCE_TAIL_ZEROS: usize = instance_tail::FLAG - instance_tail::ZEROS;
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
    reader.expect_zeros(INSTANCE_TAIL_ZEROS, "hole instance tail zero bytes")?;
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
    let (Some(first_one), Some(second_one), Some(sentinel), Some(short_end), Some(full_end)) = (
        at.checked_add(short_tail::FIRST_ONE),
        at.checked_add(short_tail::SECOND_ONE),
        at.checked_add(short_tail::SENTINEL),
        at.checked_add(short_tail::LEN),
        at.checked_add(tail::LEN),
    ) else {
        return false;
    };
    let ends = version != 0
        && version < SHORT_PREFIX_BELOW
        && reader.pu32(first_one) == Ok(short_tail::FIRST_ONE_VALUE)
        && reader.pu32(second_one) == Ok(short_tail::SECOND_ONE_VALUE)
        && reader.pu32(sentinel) == Ok(short_tail::SENTINEL_VALUE)
        && (short_end == reader.len() || super::objat(reader, short_end))
        && !reader.eq(full_end, &STRING_MARKER);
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
    let first_at = start
        .checked_add(tail::FIRST_ONE)
        .ok_or(crate::carchive::reader::Stop::End(start))?;
    let second_at = start
        .checked_add(tail::SECOND_ONE)
        .ok_or(crate::carchive::reader::Stop::End(start))?;
    let sentinel_at = start
        .checked_add(tail::SENTINEL)
        .ok_or(crate::carchive::reader::Stop::End(start))?;
    let first = reader.pu32(first_at)?;
    let second = reader.pu32(second_at)?;
    if !(first == 0 || first == tail::FIRST_ONE_VALUE)
        || !(second == 0 || second == tail::SECOND_ONE_VALUE)
        || reader.pu32(sentinel_at)? != tail::SENTINEL_VALUE
    {
        return Err(bad(format!("hole catalogue tail at +{start}")));
    }
    let mut native = [0; CATALOG_CELL_LEN];
    for (index, byte) in native.iter_mut().enumerate() {
        let byte_at = CATALOG_CELL_OFFSET
            .checked_add(index)
            .and_then(|offset| start.checked_add(offset))
            .ok_or(crate::carchive::reader::Stop::End(start))?;
        *byte = reader.byte(byte_at)?;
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
    let ends = at == reader.len() || super::objat(reader, at) || super::named_object_at(reader, at);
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
    let (Some(at1), Some(at2), Some(at3)) =
        (at.checked_add(1), at.checked_add(2), at.checked_add(3))
    else {
        return super::objat(reader, at);
    };
    super::objat(reader, at)
        && !(reader.eq(at, &[0])
            && super::objat(reader, at1)
            && super::objat(reader, at3)
            && !super::objat(reader, at2))
}

pub(super) fn read_zero_suffix(reader: &mut Reader<'_>, what: &str) -> Res<()> {
    while reader.p < reader.len() && !object_starts(reader, reader.p) {
        if reader.byte(reader.p)? != 0 {
            return Err(bad(format!("{what} at +{}", reader.p)));
        }
        reader.skip(1);
    }
    Ok(())
}

const RECORD_END_LEAD: usize = 64;

fn record_end_object(reader: &Reader<'_>) -> Option<usize> {
    let start = reader.p.checked_add(1)?;
    let end = reader.p.checked_add(RECORD_END_LEAD)?.min(reader.len());
    (start..end)
        .find(|&at| object_starts(reader, at) && record_end_lead(reader, at))
        .or_else(|| {
            (reader
                .len()
                .checked_sub(reader.p)
                .is_some_and(|rem| rem > 0 && rem <= RECORD_END_LEAD)
                && record_end_lead(reader, reader.len()))
            .then_some(reader.len())
        })
}

fn record_end_lead(reader: &Reader<'_>, at: usize) -> bool {
    let flags = |from: usize, to: usize| {
        to.checked_sub(from)
            .is_some_and(|len| reader.slice(from, len).iter().all(|&byte| byte <= 1))
    };
    if flags(reader.p, at) {
        return true;
    }
    (0_usize..=PITCH_LEAD).step_by(4).any(|lead| {
        let Some(pitch) = reader.p.checked_add(lead) else {
            return false;
        };
        let Some(after_pitch) = pitch.checked_add(8) else {
            return false;
        };
        after_pitch <= at
            && flags(reader.p, pitch)
            && flags(after_pitch, at)
            && reader
                .pf64(pitch)
                .is_ok_and(|value| (PITCH_MIN_M..PITCH_MAX_M).contains(&value))
    })
}

/// Whether the end that holds a sentinel stands at the reader: sixteen zero bytes and u32
/// `0xffffffff`.
fn sentinel_end_at(reader: &Reader<'_>) -> bool {
    reader
        .p
        .checked_add(sentinel_end::SENTINEL)
        .is_some_and(|at| reader.pu32(at) == Ok(sentinel_end::SENTINEL_VALUE))
        && reader.zeros(reader.p, sentinel_end::SENTINEL)
}

/// Reads the end of a record after its f64: [`RECORD_END`], or, where the record writes no u32 `1`,
/// the end that holds a sentinel or bytes of `0` and `1`, then its zero-byte suffix.
pub(super) fn read_record_end(reader: &mut Reader<'_>) -> Res<()> {
    if sentinel_end_at(reader) {
        reader.skip(sentinel_end::LEN);
        return read_zero_suffix(reader, "hole suffix");
    }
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

pub(super) const CLOSE_TRUNCATED_ASSUMED: &str =
    "hole catalogue: assume the record ends at the end of the stream inside its close";

/// Reads the bytes that close a catalogue record after its two `CString` values: u32 `0` and the
/// [`CLOSE_LEN`] bytes after it, or, where fewer than [`CLOSE_LEN`] zero bytes remain before the
/// end of the stream, those zero bytes to that end.
pub(super) fn read_close(reader: &mut Reader<'_>) -> Res<()> {
    reader.expect_zeros(4, "hole u32 0")?;
    let left = reader
        .len()
        .checked_sub(reader.p)
        .ok_or_else(|| bad(format!("hole close at +{}", reader.p)))?;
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

const LIST_WORDS: [u32; 3] = [0, LIST_FLAGGED, LIST_UNSET];
const LIST_FLAGGED: u32 = 2;
const LIST_UNSET: u32 = u32::MAX;
const LIST_MAX: u32 = 4096;
const PITCH_LEAD: usize = 20;
const PITCH_MAX_M: f64 = 1.0;
const PITCH_MIN_M: f64 = 1.0e-5;

/// A Hole Wizard's instance list: a u32 word (`0`, `2` for the flagged
/// list, or `0xffffffff`), a u32 count, that many u32 keys each with an f64, and the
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
    if let Some(lead) = (0_usize..=PITCH_LEAD).step_by(4).find(|&lead| {
        let Some(pitch_at) = reader.p.checked_add(lead) else {
            return false;
        };
        let Some(after_at) = pitch_at.checked_add(8) else {
            return false;
        };
        reader.zeros(reader.p, lead)
            && reader
                .pf64(pitch_at)
                .is_ok_and(|value| value > 0.0 && value < PITCH_MAX_M)
            && (reader.pu32(after_at).is_ok_and(|word| word <= 1) || super::objat(reader, after_at))
    }) {
        reader.skip(lead);
        reader.f64()?;
        if !super::objat(reader, reader.p) {
            reader.u32()?;
        }
    }
    Ok(())
}

pub(super) fn read_body_scope(reader: &mut Reader<'_>) -> Res<super::V> {
    use super::{isclass, ptrs, u32s, V};

    let word = reader.pu16(reader.p)?;
    let bodies = if 0 < word && u32::from(word) <= super::BODY_SELECTOR_IDS {
        if let Some(at) = reader.p.checked_add(2) {
            if isclass(reader, at, &["moCompSolidBody_c"])? {
                let count = reader.u16()?;
                Some(ptrs(reader, usize::from(count))?)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    if bodies.is_none() && super::hole_body_ids_at(reader).is_none() {
        return Ok(V::None);
    }
    let ids = super::body_id_list(reader)?;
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

#[cfg(test)]
mod tests;
