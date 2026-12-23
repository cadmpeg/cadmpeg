//! The macro feature rule: a feature whose parts hold identity hops, strings, a frame and a
//! component or a mesh.

use super::super::reader::{bad, MeshSource, Reader, Res, V};
use super::feature::{
    block, body_selector, f64s, feature, isclass, objat, FFFEFF, M12345, PLANE_SELECTOR_TAIL, PMARK,
};
use super::sketch;
use crate::layout::macro_curve_component_tail as curve_tail;
use crate::layout::three_sentinel_box_block as sentinel_box;

/// The bytes between a macro feature's block and its mark record.
const MACRO_HEAD: usize = 58;
/// The most zero bytes before one of a macro feature part's icon names.
const MACRO_ICON_GAP: usize = 64;
/// The most bytes between a macro feature's hops and its mark record.
const MACRO_HEAD_REACH: usize = 256;
/// The most u32 words before one of a macro feature's further hops.
const MACRO_HOP_WORDS: usize = 8;
/// The largest of those words.
const MACRO_HOP_WORD_MAX: u32 = 4096;
/// The strings a macro feature writes after its mark record.
const MACRO_STRINGS: usize = 12;
/// The most zero bytes before a macro feature's component lead.
const MACRO_ZERO_REACH: usize = 64;
/// The words that open a macro feature's counted component lead: u32 `4`, `16` and `1`.
const MACRO_LEAD_HEAD: [u8; 12] = [4, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0];
/// The most words a macro feature's counted component lead lists.
const MACRO_LEAD_WORDS: u32 = 64;

/// The word count of a macro feature's counted component lead at `at`: the head, a u32 count *k*,
/// *k* u32 words and u16 *k* before the *k* components.
fn macro_lead_words(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &MACRO_LEAD_HEAD) {
        return None;
    }
    let k = r
        .pu32(at + MACRO_LEAD_HEAD.len())
        .ok()
        .filter(|k| (1..=MACRO_LEAD_WORDS).contains(k))?;
    let words = usize::try_from(k).ok()?;
    let end = at + MACRO_LEAD_HEAD.len() + 4 + 4 * words;
    (r.pu16(end).ok().map(u32::from) == Some(k) && objat(r, end + 2)).then_some(words)
}

/// Where `count` back-references that start at `at` end: a u16 index each, or u16 `0x7fff` and a
/// u32 index.
fn macro_references_end(r: &Reader<'_>, at: usize, count: usize) -> Option<usize> {
    let mut end = at;
    for _ in 0..count {
        end += if r.pu16(end).ok()? == LONG_REFERENCE {
            6
        } else {
            2
        };
    }
    Some(end)
}

/// How far the handle block of a macro feature's face component can stand after the face.
const MACRO_FACE_HANDLE_REACH: usize = 64;

/// The bytes after that block's box: u32 `0` and two u32.
const MACRO_FACE_WORDS: usize = 12;

/// Where the box of a macro feature's face component ends: within [`MACRO_FACE_HANDLE_REACH`]
/// bytes, three i32 `-12345`, u32 `0`, the version, twelve zero bytes, four f64, u32 `0` and two
/// u32. An object at the reader leaves the bytes to that object.
fn face_box_end(r: &Reader<'_>) -> Option<usize> {
    if objat(r, r.p) {
        return None;
    }
    let run = r.find(&M12345, r.p, r.p + MACRO_FACE_HANDLE_REACH + M12345.len())?;
    let values = run + sentinel_box::BOX;
    let end = run + sentinel_box::LEN + MACRO_FACE_WORDS;
    (sketch::three_sentinel_head_at(r, run)
        && (0..4).all(|i| r.pf64(values + 8 * i).is_ok_and(f64::is_finite))
        && r.zeros(run + sentinel_box::LEN, 4))
    .then_some(end)
}

/// Whether the bytes after an edge's curve reference stand at the reader: a flag byte, two i32
/// `-1` and six zero bytes.
fn curve_tail_at(r: &Reader<'_>) -> bool {
    r.byte(r.p + curve_tail::FLAG).is_ok_and(|flag| flag <= 1)
        && r.eq(r.p + curve_tail::MINUS_ONES, &curve_tail::MINUS_ONES_VALUE)
        && r.zeros(r.p + curve_tail::ZEROS, curve_tail::LEN - curve_tail::ZEROS)
}

/// The u16 that opens a long back-reference.
const LONG_REFERENCE: u16 = 0x7fff;

/// The words before a macro feature's component, before a u32 flag and u16 `1`.
const MACRO_COMPONENT_LEAD: [u8; 16] = [4, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];

/// `moMacroFeature_c`: a feature whose block is followed by one or more
/// parts; each later part opens with its own feature block.
pub(crate) fn macrofeature(r: &mut Reader<'_>) -> Res<V> {
    let head = feature(r, "moMacroFeature_c")?;
    if r.p >= r.len() {
        return Ok(head);
    }
    let mut parts = vec![macro_part(r)?];
    loop {
        let mut z = 0;
        while r.zeros(r.p + z, 1) && z < MACRO_ZERO_REACH {
            z += 1;
        }
        if r.p + z + 2 > r.len() || objat(r, r.p + z) {
            r.skip(z);
            break;
        }
        let saved = r.snapshot();
        if block(r, "moMacroFeature_c", false).is_err() {
            r.restore(saved);
            break;
        }
        parts.push(macro_part(r)?);
    }
    note_mesh_sources(r, &head, &parts);
    Ok(V::map([("head", head), ("parts", V::List(parts))]))
}

/// Keep the feature whose mesh the macro feature with the head `head` takes, and the one that holds
/// a mesh. The first part of the feature names the feature that it takes a mesh from. That
/// feature holds the ones that take its mesh in its object, so its own part, with the mesh,
/// follows the parts of the last of them.
fn note_mesh_sources(r: &mut Reader<'_>, head: &V, parts: &[V]) {
    let number = head.get("oid").as_int();
    let Some(number) = number.and_then(|number| u32::try_from(number).ok()) else {
        return;
    };
    let Some((first, later)) = parts.split_first() else {
        return;
    };
    let holds = |part: &V| part.get("component").get("mesh").as_list().is_some();
    let mut sources = Vec::new();
    feature_numbers(first.get("component"), &mut sources);
    match sources[..] {
        [source] => {
            r.mesh_sources.push((number, MeshSource::Feature(source)));
            if matches!(later, [part] if holds(part)) {
                r.mesh_sources.push((source, MeshSource::Held));
            }
        }
        [] if later.is_empty() && holds(first) => r.mesh_sources.push((number, MeshSource::Held)),
        _ => {}
    }
}

/// The numbers of the features that the `moCompFeature_c` components in `value` name.
fn feature_numbers(value: &V, numbers: &mut Vec<u32>) {
    match value {
        V::List(values) => values
            .iter()
            .for_each(|value| feature_numbers(value, numbers)),
        V::Ptr(pointer) if pointer.obj_class() == Some("moCompFeature_c") => {
            let number = pointer.value().and_then(|value| value.get("fid").as_int());
            numbers.extend(number.and_then(|number| u32::try_from(number).ok()));
        }
        _ => {}
    }
}

/// A macro-feature part's mesh: the vertex count twice, the vertices (u32
/// `3` and three f64), the face count twice and the faces (u32 `3` and three
/// u32 vertex indices).
fn macro_mesh(r: &mut Reader<'_>) -> Res<V> {
    let mut counts = Vec::new();
    let mut raw_counts = [0_u32; 2];
    for (slot, (stride, what)) in [(MESH_VERTEX, "mesh vertex"), (MESH_FACE, "mesh face")]
        .into_iter()
        .enumerate()
    {
        let n = r.u32()?;
        if r.u32()? != n {
            return Err(bad(format!("{what} counts differ at +{}", r.p)));
        }
        let len = usize::try_from(n)
            .ok()
            .and_then(|n| n.checked_mul(stride))
            .filter(|&len| r.p + len <= r.len())
            .ok_or_else(|| bad(format!("{what} count {n}")))?;
        if n != 0 && !r.eq(r.p, &[3, 0, 0, 0]) {
            return Err(bad(format!("{what} record at +{}", r.p)));
        }
        r.skip(len);
        raw_counts[slot] = n;
        counts.push(V::from(n));
    }
    r.macro_meshes.push((raw_counts[0], raw_counts[1]));
    Ok(V::map([("mesh", V::List(counts))]))
}

/// The bytes one mesh vertex writes: u32 `3` and three f64.
const MESH_VERTEX: usize = 28;
/// The bytes one mesh face writes: u32 `3` and three u32.
const MESH_FACE: usize = 16;

/// One macro-feature part: 58 bytes, a mark record, twelve strings, u32 `0`,
/// a 3x3 rotation, u32 `1` or `0`, an identifier, a translation, a scale, zero
/// bytes, the component lead and a component, zero bytes, u32 `1` and the
/// icon paths.
fn macro_part(r: &mut Reader<'_>) -> Res<V> {
    let mut hops = Vec::new();
    let n = r.pu16(r.p)?;
    if n != 0 && super::refs::hop_at(r, r.p + 2) {
        // A u16 count and that many identity hops of the macro's faces.
        r.skip(2);
        for _ in 0..n {
            hops.push(V::from(r.ptr(None)?));
        }
        // Further hops, each after up to eight small u32 words, and further counted hop lists.
        loop {
            if r.pu16(r.p).is_ok_and(|n| n != 0 && n & 0x8000 == 0)
                && super::refs::hop_at(r, r.p + 2)
                && !super::refs::hop_at(r, r.p)
            {
                hops.push(V::from(r.u16()?));
                continue;
            }
            let Some(words) = (0..=MACRO_HOP_WORDS).find(|&k| {
                (0..k).all(|i| r.pu32(r.p + 4 * i).is_ok_and(|w| w <= MACRO_HOP_WORD_MAX))
                    && super::refs::hop_at(r, r.p + 4 * k)
            }) else {
                break;
            };
            for _ in 0..words {
                hops.push(V::from(r.u32()?));
            }
            hops.push(V::from(r.ptr(None)?));
        }
        let Some(at) =
            (r.p..r.p + MACRO_HEAD_REACH).find(|&q| isclass(r, q, PMARK).unwrap_or(false))
        else {
            return Err(bad(format!(
                "macro feature mark record after the hops at +{}",
                r.p
            )));
        };
        r.p = at;
    } else {
        r.skip(MACRO_HEAD);
    }
    r.ptr(Some(PMARK))?;
    let mut strings = Vec::new();
    for _ in 0..MACRO_STRINGS {
        while r.zeros(r.p, 1) && !r.eq(r.p, &FFFEFF) {
            r.skip(1);
        }
        strings.push(V::Str(r.cstring()?));
    }
    let word = r.u32()?;
    let rotation = f64s(r, 9)?;
    if r.u32()? > 1 {
        return Err(bad(format!("macro feature u32 1 at +{}", r.p - 4)));
    }
    r.u32()?;
    let translation = f64s(r, 3)?;
    let scale = r.f64()?;
    let mut z = 0;
    while r.zeros(r.p + z, 1) && z < MACRO_ZERO_REACH {
        z += 1;
    }
    let lead = r.p + z;
    let ids = r.pu16(lead).map_or(0, usize::from);
    let counted = if macro_lead_words(r, lead).is_some() {
        Some(None)
    } else {
        macro_references_end(r, lead + 2, ids)
            .filter(|&end| ids > 0 && macro_lead_words(r, end).is_some())
            .map(|_| Some(ids))
    };
    let component = if let Some(ids) = counted {
        // An optional u16 count and that many back-references, then the counted lead.
        r.skip(z);
        let mut values = Vec::new();
        if let Some(ids) = ids {
            r.skip(2);
            for _ in 0..ids {
                values.push(V::from(super::feature::short_or_long_ref(r)?));
            }
        }
        let k = macro_lead_words(r, r.p).ok_or_else(|| bad("macro feature lead"))?;
        r.skip(MACRO_LEAD_HEAD.len() + 4);
        for _ in 0..k {
            values.push(V::from(r.u32()?));
        }
        let components = r.u16()?;
        for _ in 0..components {
            if !objat(r, r.p) {
                // The icon names follow the last component.
                break;
            }
            values.push(V::from(r.ptr(None)?));
            if curve_tail_at(r) {
                r.skip(curve_tail::LEN);
            } else if let Some(end) = face_box_end(r) {
                // After a face reference: its handle block, its box, u32 `0` and two u32.
                r.p = end;
            }
        }
        V::List(values)
    } else if r.eq(lead, &MACRO_COMPONENT_LEAD)
        && r.pu32(lead + MACRO_COMPONENT_LEAD.len())? <= 1
        && r.eq(lead + MACRO_COMPONENT_LEAD.len() + 4, &[1, 0])
    {
        r.skip(z + MACRO_COMPONENT_LEAD.len() + 6);
        V::from(r.ptr(None)?)
    } else {
        r.skip(z);
        macro_mesh(r)?
    };
    let mut maps = Vec::new();
    loop {
        let mut z = 0;
        while r.zeros(r.p + z, 1) {
            z += 1;
        }
        if !(r.pu16(r.p + z).is_ok_and(|n| n != 0) && r.eq(r.p + z + 2, &FFFEFF)) {
            break;
        }
        // A named value map: u16 *n* and *n* names, the counted lead, u16 *k* and *k* values.
        r.skip(z);
        let n = r.u16()?;
        let mut names = Vec::new();
        for _ in 0..n {
            names.push(V::Str(r.cstring()?));
        }
        if !r.eq(r.p, &MACRO_LEAD_HEAD) {
            return Err(bad(format!("macro feature map lead at +{}", r.p)));
        }
        r.skip(MACRO_LEAD_HEAD.len());
        let k = r.u32()?;
        if k > MACRO_LEAD_WORDS {
            return Err(bad("macro feature map word count"));
        }
        let mut words = Vec::new();
        for _ in 0..k {
            words.push(V::from(r.u32()?));
        }
        let values = r.u16()?;
        let mut strings = Vec::new();
        for _ in 0..values {
            strings.push(V::Str(r.cstring()?));
        }
        maps.push(V::map([
            ("names", V::List(names)),
            ("words", V::List(words)),
            ("values", V::List(strings)),
        ]));
    }
    while r.zeros(r.p, 1) {
        r.skip(1);
    }
    if !r.eq(r.p, &FFFEFF) {
        r.expect_bytes(&[1, 0, 0, 0], "macro feature icons u32 1")?;
    }
    let mut objects = Vec::new();
    if !maps.is_empty() {
        // The part's bodies, dimensions and reference planes before its icon names.
        loop {
            let mut z = 0;
            while z < MACRO_ICON_GAP && r.zeros(r.p + z, 1) {
                z += 1;
            }
            if !objat(r, r.p + z) {
                break;
            }
            r.skip(z);
            objects.push(V::from(r.ptr(None)?));
            if sketch::body_selector_at(r, r.p) {
                // A body's selector, then u16 `0`, a u32 flag, a byte and a u16.
                body_selector(r)?;
                if r.zeros(r.p, 2) && objat(r, r.p + PLANE_SELECTOR_TAIL) {
                    r.skip(PLANE_SELECTOR_TAIL);
                }
            }
        }
    }
    let mut icons = Vec::new();
    loop {
        let mut z = 0;
        while z < MACRO_ICON_GAP && r.zeros(r.p + z, 1) {
            z += 1;
        }
        if !r.eq(r.p + z, &FFFEFF) {
            break;
        }
        r.skip(z);
        icons.push(V::Str(r.cstring()?));
    }
    Ok(V::map([
        ("strings", V::List(strings)),
        ("word", V::from(word)),
        ("hops", V::List(hops)),
        ("maps", V::List(maps)),
        ("objects", V::List(objects)),
        ("rotation", V::List(rotation)),
        ("translation", V::List(translation)),
        ("scale", V::from(scale)),
        ("component", component),
        ("icons", V::List(icons)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::super::super::reader::Ptr;
    use super::{
        curve_tail_at, face_box_end, macro_mesh, macro_references_end, note_mesh_sources,
        MeshSource, Reader, M12345, V,
    };
    use crate::test_support::carchive::reader_over;

    #[test]
    fn macro_mesh_records_counts_and_honors_snapshot_restore() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        for _ in 0..2 {
            bytes.extend_from_slice(&3_u32.to_le_bytes());
            for v in [0.0_f64, 0.0, 0.0] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        for i in [0_u32, 1, 2] {
            bytes.extend_from_slice(&i.to_le_bytes());
        }

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut reader = reader_over(&ctx, &bytes);
        let snap = reader.snapshot();
        macro_mesh(&mut reader).expect("macro mesh reads");
        assert_eq!(reader.macro_meshes, vec![(2, 1)]);
        reader.restore(snap);
        assert!(reader.macro_meshes.is_empty());
    }

    fn with_bytes<T>(bytes: &[u8], read: impl FnOnce(&Reader<'_>) -> T) -> T {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        read(&reader_over(&ctx, bytes))
    }

    #[test]
    fn a_components_lead_counts_references_of_either_length() {
        let bytes = [
            0xd4, 0x57, 0xff, 0x7f, 0x35, 0x24, 1, 0, 0x73, 0x5b, 0xff, 0x7f,
        ];
        with_bytes(&bytes, |r| {
            assert_eq!(macro_references_end(r, 0, 3), Some(10));
            assert_eq!(macro_references_end(r, 0, 1), Some(2));
            assert_eq!(macro_references_end(r, 10, 2), None);
        });
    }

    #[test]
    fn a_face_component_can_write_its_box_before_the_value_map() {
        let mut bytes = vec![0; 20];
        bytes.extend_from_slice(&M12345);
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&11000_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        for value in [-1.0_f64, 1.0, 1.0, -1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for word in [0_u32, 0x358d, 0x3170] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let end = bytes.len();
        bytes.extend_from_slice(&[9, 0, 0xff, 0xfe, 0xff, 0]);
        with_bytes(&bytes, |r| assert_eq!(face_box_end(r), Some(end)));
        bytes[36] = 1;
        with_bytes(&bytes, |r| assert_eq!(face_box_end(r), None));
    }

    #[test]
    fn a_curve_component_ends_with_a_flag_two_minus_ones_and_six_zero_bytes() {
        let mut bytes = vec![0];
        bytes.extend_from_slice(&[0xff; 8]);
        bytes.extend_from_slice(&[0; 6]);
        with_bytes(&bytes, |r| assert!(curve_tail_at(r)));
        bytes[0] = 2;
        with_bytes(&bytes, |r| assert!(!curve_tail_at(r)));
    }
    #[test]
    fn a_mesh_follows_the_last_feature_that_takes_it() {
        let head = V::map([("oid", V::from(30_u32))]);
        let part = |component| V::map([("component", component)]);
        let named = |numbers: &[u32]| {
            let named = numbers.iter().map(|number| {
                V::from(Ptr::Obj {
                    class: "moCompFeature_c".into(),
                    value: V::map([("fid", V::from(*number)), ("ts", V::from(7_u32))]),
                })
            });
            part(V::List(named.collect()))
        };
        let mesh = || {
            part(V::map([(
                "mesh",
                V::List(vec![V::from(3_u32), V::from(1_u32)]),
            )]))
        };
        for (parts, sources) in [
            (vec![named(&[25])], vec![(30, MeshSource::Feature(25))]),
            (
                vec![named(&[25]), mesh()],
                vec![(30, MeshSource::Feature(25)), (25, MeshSource::Held)],
            ),
            (vec![mesh()], vec![(30, MeshSource::Held)]),
            (vec![named(&[25, 26])], vec![]),
            (vec![named(&[])], vec![]),
            (vec![], vec![]),
        ] {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let mut r = reader_over(&ctx, &[]);
            note_mesh_sources(&mut r, &head, &parts);
            assert_eq!(r.mesh_sources, sources);
        }
    }
}
