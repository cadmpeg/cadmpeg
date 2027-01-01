//! The thread feature (`moSweepThread_c`), its method block and the bytes that can end it after its
//! last object.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use super::{add_or, at_eq, at_obj, bodyhead, f64s, feature, objat, refgeo, units_after_head};
use crate::carchive::reader::{
    bad, Reader, Res, ThreadValues, WalkedThread, WalkedThreadEnd, WalkedThreadMethod, V,
};
use crate::carchive::rules::refs::handle_run;
use crate::framed_string::text_at;
use crate::layout::modeled_thread_method_block as block;

/// The bytes before u32 `1`, u32 `1` and 26 zero bytes in the older form of the method block.
const OLDER_LEAD: usize = 40;

/// Reads the 74 bytes before the closing objects of a thread that ends at `end`. Only the form of
/// [`method_at`] states a method.
pub(super) fn method_block(
    r: &mut Reader<'_>,
    end: &WalkedThreadEnd,
) -> Res<Option<WalkedThreadMethod>> {
    let mut older = vec![1, 0, 0, 0, 1, 0, 0, 0];
    older.extend_from_slice(&[0; 26]);
    if at_eq(r, r.p, OLDER_LEAD, &older) || !at_obj(r, r.p, block::LEN) {
        r.skip(OLDER_LEAD);
        r.expect_bytes(&older, "thread 1 1 26 zero")?;
        return Ok(None);
    }
    let method = match end {
        WalkedThreadEnd::Stated => method_at(r, r.p),
        WalkedThreadEnd::Face(_) | WalkedThreadEnd::Edge(_) => None,
    };
    r.skip(block::LEN);
    Ok(method)
}

/// The method in the block at `at`: a u32 `0` or `1` between zero bytes.
fn method_at(r: &Reader<'_>, at: usize) -> Option<WalkedThreadMethod> {
    let zeros = |from: usize, to: usize| {
        at.checked_add(from)
            .zip(to.checked_sub(from))
            .is_some_and(|(from, len)| r.zeros(from, len))
    };
    if !zeros(block::ZERO_LEAD, block::METHOD) || !zeros(block::ZERO_TAIL, block::LEN) {
        return None;
    }
    match r.pu32(at.checked_add(block::METHOD)?).ok()? {
        0 => Some(WalkedThreadMethod::Cut),
        1 => Some(WalkedThreadMethod::Add),
        _ => None,
    }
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

const THREAD_EDGE_REACH: usize = 200;

pub(crate) fn sweepthread(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSweepThread_c")?;
    let hd = bodyhead(r, "moSweepThread_c")?;
    units_after_head(r, &hd)?;
    r.ptr(Some(&["moPMarkRecord_c"]))?;
    r.cstring()?;
    r.u32()?;
    r.cstring()?;
    r.u32()?;
    r.cstring()?;
    r.cstring()?;
    r.expect_zeros(36, "thread 36 zero")?;
    r.u32()?;
    let pitch = r.f64()?;
    let size = r.cstring()?;
    let lib = r.cstring()?;
    let start = r.p;
    r.ptr(None)?;
    let start = r.lists_from(start);
    r.expect_zeros(62, "thread 62 zero")?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "thread 1 0")?;
    r.u32()?;
    r.expect_zeros(12, "thread 12 zero")?;
    handle_run(r)?;
    r.f64()?;
    r.f64()?;
    let mut ffb = vec![0];
    ffb.extend_from_slice(&[0xff; 8]);
    ffb.extend_from_slice(&[0; 6]);
    r.expect_bytes(&ffb, "thread ff block")?;
    let mut axis = [0.0; 6];
    for value in &mut axis {
        *value = r.f64()?;
    }
    r.f64()?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "thread 1 0 b")?;
    let end = r.p;
    let face = r.ptr(None)?;
    let end = match face.obj_class() {
        Some("moSingleFaceRef_w") => {
            let lists = r.lists_from(end);
            WalkedThreadEnd::Face(lists.and_then(|lists| lists.into_iter().next()))
        }
        Some(_) => WalkedThreadEnd::Edge(r.lists_from(end)),
        None => WalkedThreadEnd::Stated,
    };
    if face.obj_class() == Some("moSingleFaceRef_w") {
        r.expect_zeros(10, "thread face 10 zero")?;
        r.u32()?;
        r.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
            "thread face 0 -1 0",
        )?;
        handle_run(r)?;
        for _ in 0..4 {
            r.f64()?;
        }
        r.expect_zeros(4, "thread face u32 0")?;
        r.u32()?;
        r.u32()?;
    } else if face.obj_class() == Some("moCircleRef_w") {
        // An edge target: the edge's handle block, the `ff` block, seven f64,
        // u32 `1` and u16 `0`.
        let Some(reach_end) = r.p.checked_add(THREAD_EDGE_REACH) else {
            return Err(bad(format!("thread edge ff block at +{}", r.p)));
        };
        let Some(at) = r.find(&ffb, r.p, reach_end) else {
            return Err(bad(format!("thread edge ff block at +{}", r.p)));
        };
        r.p = add_or(at, ffb.len(), "thread edge ff block offset overflow")?;
        f64s(r, 7)?;
        r.expect_bytes(&[1, 0, 0, 0, 0, 0], "thread edge 1 0")?;
    } else if !face.is_null() {
        return Err(bad("thread face form"));
    }
    let method = method_block(r, &end)?;
    let mut cylinder = None;
    while objat(r, r.p) {
        let at = r.p;
        let x = r.ptr(None)?;
        let Some(class) = x.obj_class().map(str::to_owned) else {
            return Err(bad("thread object is not an object"));
        };
        if class == "moCylinderRef_w" && cylinder.is_none() {
            cylinder = r.lists_from(at).and_then(|lists| lists.into_iter().next());
        }
        if class.ends_with("Ref_w") {
            refgeo(r, &class)?;
        }
    }
    if let V::Str(name) = n.get("name") {
        r.threads.push(WalkedThread {
            name: name.clone(),
            size: size.clone(),
            profile: lib.clone(),
            pitch: (pitch.is_finite() && pitch > 0.0).then_some(pitch),
            axis,
            start,
            end,
            method,
            face: cylinder,
        });
    }
    let end_point = end_point(r)?;
    Ok(V::map([
        ("n", n),
        ("size", V::from(size)),
        ("pitch", V::from(pitch)),
        ("lib", V::from(lib)),
        ("end_point", end_point),
    ]))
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
    use super::{block, method_block};
    use crate::carchive::reader::{WalkedThreadEnd, WalkedThreadMethod};
    use crate::test_support::carchive::{declaration, read_with};
    use cadmpeg_test_support::bytes::push_fields;

    /// The method that the 74 bytes `fields` before an object state for a thread that ends at `end`.
    fn method(fields: &str, end: &WalkedThreadEnd) -> Option<WalkedThreadMethod> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, fields);
        assert_eq!(bytes.len(), block::LEN, "{fields}");
        bytes.extend(declaration("moCylinderRef_w"));
        read_with(&bytes, None, |reader| {
            let method = method_block(reader, end).expect("a method block");
            assert_eq!(reader.p, block::LEN, "{fields}");
            method
        })
    }

    #[test]
    fn a_block_of_zero_bytes_around_its_word_states_the_method() {
        let stated = |fields| method(fields, &WalkedThreadEnd::Stated);
        assert_eq!(stated("00*28 u32:0 00*42"), Some(WalkedThreadMethod::Cut));
        assert_eq!(stated("00*28 u32:1 00*42"), Some(WalkedThreadMethod::Add));
    }

    #[test]
    fn a_block_of_another_content_states_no_method() {
        for fields in [
            "00*28 u32:2 00*42",
            "01 00*27 u32:1 00*42",
            "00*27 01 u32:0 00*42",
            "00*28 u32:1 01 00*41",
            "00*28 u32:0 00*41 01",
            "00*8 u32:1 u32:0 u32:1 00*54",
            "00*40 u32:1 u32:1 00*26",
            "00*28 u32:1 00*8 u32:1 u32:1 00*26",
        ] {
            assert_eq!(method(fields, &WalkedThreadEnd::Stated), None, "{fields}");
        }
    }

    #[test]
    fn a_block_after_an_end_face_or_an_end_edge_states_no_method() {
        for end in [
            WalkedThreadEnd::Face(None),
            WalkedThreadEnd::Face(Some(vec![81, 7, 3])),
            WalkedThreadEnd::Edge(None),
        ] {
            for fields in ["00*28 u32:0 00*42", "00*28 u32:1 00*42"] {
                assert_eq!(method(fields, &end), None, "{end:?} {fields}");
            }
        }
    }
}
