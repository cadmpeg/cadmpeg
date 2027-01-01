//! The method block of a thread feature (`moSweepThread_c`) and the bytes that can end it after its
//! last object.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use super::{at_eq, at_obj, f64s};
use crate::carchive::reader::{Reader, Res, ThreadValues, WalkedThreadEnd, WalkedThreadMethod, V};
use crate::framed_string::text_at;
use crate::layout::modeled_thread_method_block as block;

const METHOD_ASSUMED: &str = "a thread that ends at an edge, a thread that ends at a face and whose block has zero flags at +40 and +44, and a thread whose block has the flags at +8 and +16 state method 1 as the other threads do";

/// Reads the 74 bytes before the closing objects of a thread that ends at `end`, and the method in
/// them.
pub(super) fn method_block(
    r: &mut Reader<'_>,
    end: &WalkedThreadEnd,
) -> Res<Option<WalkedThreadMethod>> {
    let stated = method_at(r, r.p, end);
    let mut tail = vec![1, 0, 0, 0, 1, 0, 0, 0];
    tail.extend_from_slice(&[0; block::LEN - block::ZERO_TAIL]);
    if at_eq(r, r.p, block::TAIL_FIRST, &tail) || !at_obj(r, r.p, block::LEN) {
        r.skip(block::TAIL_FIRST);
        r.expect_bytes(&tail, "thread 1 1 26 zero")?;
    } else {
        r.skip(block::LEN);
    }
    if stated.is_some_and(|stated| stated.assumed) {
        r.layout_assumptions.push(METHOD_ASSUMED.to_owned());
    }
    Ok(stated.map(|stated| stated.method))
}

#[derive(Clone, Copy)]
struct StatedMethod {
    method: WalkedThreadMethod,
    /// No solid confirms this method in this form of the block.
    assumed: bool,
}

/// The method in the block at `at` of a thread that ends at `end`. The flag of the end reference
/// agrees with `end`, the two flags of each other pair are equal, and the other bytes are zero.
fn method_at(r: &Reader<'_>, at: usize, end: &WalkedThreadEnd) -> Option<StatedMethod> {
    let bytes = r.b.get(at..at.checked_add(block::LEN)?)?;
    let flag = |at: usize| match View::u32_le_at(bytes, at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let (lead, tail) = (flag(block::LEAD_FIRST)?, flag(block::TAIL_FIRST)?);
    if flag(block::LEAD_SECOND)? != lead
        || flag(block::TAIL_SECOND)? != tail
        || flag(block::END_REFERENCE)? == matches!(end, WalkedThreadEnd::Stated)
    {
        return None;
    }
    let zeros = [
        block::ZERO_LEAD..block::LEAD_FIRST,
        block::ZERO_12..block::LEAD_SECOND,
        block::ZERO_20..block::METHOD,
        block::ZERO_36..block::TAIL_FIRST,
        block::ZERO_TAIL..block::LEN,
    ];
    if zeros
        .into_iter()
        .any(|zero| bytes[zero].iter().any(|byte| *byte != 0))
    {
        return None;
    }
    let adds = flag(block::METHOD)?;
    let confirmed = match end {
        WalkedThreadEnd::Stated => !lead,
        WalkedThreadEnd::Face(_) => !lead && tail,
        WalkedThreadEnd::Edge(_) => false,
    };
    Some(StatedMethod {
        method: if adds {
            WalkedThreadMethod::Add
        } else {
            WalkedThreadMethod::Cut
        },
        assumed: adds && !confirmed,
    })
}

const END_POINT_LEAD: usize = 10;

pub(super) const END_POINT_ASSUMED: &str = "a thread feature that ends its stream writes ten zero bytes, a nonzero point (three f64) and zero bytes to the end of the stream after its last object";

/// Where the point starts that a thread can write after its last object: [`END_POINT_LEAD`] zero
/// bytes, three f64 that are not all zero and zero bytes up to the end of the stream.
pub(super) fn end_point_at(r: &Reader<'_>) -> Option<usize> {
    const POINT_BYTES: usize = 3 * 8;
    let at = r.p.checked_add(END_POINT_LEAD)?;
    let end = at.checked_add(POINT_BYTES)?;
    let tail = r.len().checked_sub(end)?;
    (r.zeros(r.p, END_POINT_LEAD) && !r.zeros(at, POINT_BYTES) && r.zeros(end, tail)).then_some(at)
}

pub(super) fn end_point(r: &mut Reader<'_>) -> Res<V> {
    let Some(at) = end_point_at(r) else {
        return Ok(V::None);
    };
    r.layout_assumptions.push(END_POINT_ASSUMED.to_owned());
    r.p = at;
    let point = V::List(f64s(r, 3)?);
    r.p = r.len();
    Ok(point)
}

const THREAD_VALUES: usize = 33;
/// The bytes that the four strings and the pitch are read from.
const STRINGS_REACH: usize = 2048;
/// The u32 after each of the first three strings.
const STRING_CODE: usize = 4;

/// The values of the cosmetic thread at the reader whose first string stands at `strings`. `None`
/// where they state neither a pitch nor a standard.
pub(super) fn values(r: &Reader<'_>, strings: usize) -> Option<ThreadValues> {
    let per_mm = per_mm(r, strings);
    let (names, pitch) = designation(r.slice(strings, STRINGS_REACH)).unwrap_or_default();
    let values = ThreadValues {
        at: r.p,
        per_mm,
        pitch,
        names,
    };
    (per_mm.is_some() || pitch.is_some() || !values.names[0].is_empty()).then_some(values)
}

/// The standard, the type and the size designation that stand at the start of `bytes`, and the pitch
/// after the fourth string.
fn designation(bytes: &[u8]) -> Option<([String; 3], Option<f64>)> {
    let mut at = 0;
    let mut named = || {
        let (name, end) = text_at(bytes, at)?;
        at = end.checked_add(STRING_CODE)?;
        Some(name)
    };
    let names = [named()?, named()?, named()?];
    let (_, end) = text_at(bytes, at)?;
    let pitch = View::f64_le_at(bytes, end).filter(|pitch| pitch.is_finite() && *pitch > 0.0);
    Some((names, pitch))
}

/// The threads on one millimetre of the cosmetic thread whose first string stands at `strings`, after
/// u32 `1`.
pub(super) fn per_mm(r: &Reader<'_>, strings: usize) -> Option<f64> {
    let min_at = r.p.checked_add(4)?;
    let at = strings
        .checked_sub(THREAD_VALUES)
        .filter(|at| *at >= min_at)?;
    let positive = |at: usize| {
        r.pf64(at)
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
    };
    positive(at.checked_add(16)?)?;
    (r.pu32(at.checked_sub(4)?).ok()? == 1 && r.zeros(at.checked_add(24)?, 1))
        .then(|| positive(at))
        .flatten()
}

#[cfg(test)]
mod value_tests {
    use super::{designation, per_mm};
    use crate::test_support::carchive::read_with;

    #[test]
    fn the_threads_on_a_millimetre_stand_before_the_strings() {
        let read = |one: u32, per: f64, diameter: f64| {
            let mut bytes = vec![0; 8];
            bytes.extend(one.to_le_bytes());
            bytes.extend([per, 12.0, diameter].map(f64::to_le_bytes).concat());
            bytes.push(0);
            bytes.extend(0.0127_f64.to_le_bytes());
            let strings = bytes.len();
            read_with(&bytes, None, |reader| per_mm(reader, strings))
        };
        assert_eq!(read(1, 0.5, 14.0), Some(0.5));
        assert_eq!(read(0, 0.5, 14.0), None);
        assert_eq!(read(1, 0.0, 14.0), None);
        assert_eq!(read(1, f64::NAN, 14.0), None);
        assert_eq!(read(1, 0.5, 0.0), None);
        assert_eq!(read_with(&[0; 20], None, |reader| per_mm(reader, 20)), None);
    }

    #[test]
    fn the_strings_of_a_thread_state_its_designation_and_its_pitch() {
        let bytes = |names: [&str; 4], pitch: f64| {
            let mut bytes = Vec::new();
            for (index, name) in names.into_iter().enumerate() {
                bytes.extend(crate::test_support::cstring(name));
                if index < 3 {
                    bytes.extend((-2_i32).to_le_bytes());
                }
            }
            bytes.extend(pitch.to_le_bytes());
            bytes
        };
        let names = ["DIN", "Machine thread", "M12x1.25"];
        let [standard, kind, size] = names;
        let read = |pitch| designation(&bytes([standard, kind, size, ""], pitch));
        let names = names.map(str::to_owned);
        assert_eq!(read(0.00125), Some((names.clone(), Some(0.00125))));
        for pitch in [0.0, -1.0, f64::NAN] {
            assert_eq!(read(pitch), Some((names.clone(), None)));
        }
        assert_eq!(designation(&bytes(["", "", "", ""], 0.0)[..20]), None);
    }
}

#[cfg(test)]
mod method_tests {
    use super::{block, method_block, METHOD_ASSUMED};
    use crate::carchive::reader::{WalkedThreadEnd, WalkedThreadMethod};
    use crate::test_support::carchive::{declaration, read_with};
    use cadmpeg_test_support::bytes::push_fields;

    const STATED: WalkedThreadEnd = WalkedThreadEnd::Stated;
    const FACE: WalkedThreadEnd = WalkedThreadEnd::Face(None);
    const EDGE: WalkedThreadEnd = WalkedThreadEnd::Edge(None);

    /// The method that the 74 bytes `fields` before an object state for a thread that ends at
    /// `end`, and whether the reading is an assumption.
    fn method(fields: &str, end: &WalkedThreadEnd) -> (Option<WalkedThreadMethod>, bool) {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, fields);
        assert_eq!(bytes.len(), block::LEN, "{fields}");
        bytes.extend(declaration("moCylinderRef_w"));
        read_with(&bytes, None, |reader| {
            let method = method_block(reader, end).expect("a method block");
            assert_eq!(reader.p, block::LEN, "{fields}");
            let assumed = reader.layout_assumptions.iter();
            (
                method,
                assumed.into_iter().any(|text| text == METHOD_ASSUMED),
            )
        })
    }

    #[test]
    fn each_form_of_the_block_states_the_method_in_the_same_word() {
        for (end, lead, tail, confirmed) in [
            (STATED, "00*28", "u32:0 00*38", true),
            (STATED, "00*28", "u32:0 00*4 u32:1 u32:1 00*26", true),
            (FACE, "00*28", "u32:1 00*4 u32:1 u32:1 00*26", true),
            (FACE, "00*28", "u32:1 00*38", false),
            (EDGE, "00*28", "u32:1 00*4 u32:1 u32:1 00*26", false),
            (STATED, "00*8 u32:1 u32:0 u32:1 00*8", "u32:0 00*38", false),
        ] {
            let read = |word: u32| method(&format!("{lead} u32:{word} {tail}"), &end);
            assert_eq!(read(0), (Some(WalkedThreadMethod::Cut), false), "{tail}");
            assert_eq!(
                read(1),
                (Some(WalkedThreadMethod::Add), !confirmed),
                "{tail}"
            );
            assert_eq!(read(2), (None, false), "{tail}");
        }
    }

    #[test]
    fn a_block_of_another_content_states_no_method() {
        for (end, fields) in [
            (STATED, "01 00*27 u32:1 00*42"),
            (STATED, "00*27 01 u32:0 00*42"),
            (STATED, "00*28 u32:0 00*41 01"),
            (STATED, "00*8 u32:1 00*16 u32:0 00*42"),
            (STATED, "00*28 u32:0 00*8 u32:1 00*30"),
            (STATED, "00*28 u32:0 u32:1 00*38"),
            (FACE, "00*28 u32:0 00*42"),
            (EDGE, "00*28 u32:0 00*42"),
            (FACE, "00*28 u32:1 u32:2 00*38"),
        ] {
            assert_eq!(method(fields, &end), (None, false), "{fields}");
        }
    }
}
