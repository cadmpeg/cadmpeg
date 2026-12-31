//! The macro feature rule: a feature whose parts hold identity hops, strings, a frame and a
//! component or a mesh.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::reader::{
    bad, MacroMesh, MacroReference, MeshSource, Reader, Res, WalkedMacro, V,
};
use super::feature::{
    block, body_selector, f64s, feature, isclass, objat, M12345, PLANE_SELECTOR_TAIL, PMARK,
};
use super::sketch;
use crate::layout::macro_curve_component_tail as curve_tail;
use crate::layout::three_sentinel_box_block as sentinel_box;
use crate::layout::{macro_mesh_face, macro_mesh_vertex};
use crate::word::tagword;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

const MACRO_HEAD: usize = 58;
const MACRO_ICON_GAP: usize = 64;
const MACRO_HEAD_REACH: usize = 256;
const MACRO_HOP_WORDS: usize = 8;
const MACRO_HOP_WORD_MAX: u32 = 4096;
const MACRO_STRINGS: usize = 12;
const MACRO_ZERO_REACH: usize = 64;
/// The words that open a macro feature's counted component lead: u32 `4`, `16` and `1`.
const MACRO_LEAD_HEAD: [u8; 12] = [4, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0];
const MACRO_LEAD_WORDS: u32 = 64;

/// The word count of a macro feature's counted component lead at `at`: the head, a u32 count *k*,
/// *k* u32 words and u16 *k* before the *k* components.
fn macro_lead_words(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &MACRO_LEAD_HEAD) {
        return None;
    }
    let k = r
        .pu32(at.checked_add(MACRO_LEAD_HEAD.len())?)
        .ok()
        .filter(|k| (1..=MACRO_LEAD_WORDS).contains(k))?;
    let words = usize::try_from(k).ok()?;
    let end = at
        .checked_add(const { MACRO_LEAD_HEAD.len() + 4 })?
        .checked_add(4_usize.checked_mul(words)?)?;
    (r.pu16(end).ok().map(u32::from) == Some(k) && objat(r, end.checked_add(2)?)).then_some(words)
}

/// Where `count` back-references that start at `at` end: a u16 index each, or u16 `0x7fff` and a
/// u32 index.
fn macro_references_end(r: &Reader<'_>, at: usize, count: usize) -> usize {
    (0..count).fold(at, |end, _| r.tag_end(end))
}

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
    let reach =
        r.p.checked_add(const { MACRO_FACE_HANDLE_REACH + M12345.len() })?;
    let run = r.find(&M12345, r.p, reach)?;
    let values = run.checked_add(sentinel_box::BOX)?;
    let end = run.checked_add(const { sentinel_box::LEN + MACRO_FACE_WORDS })?;
    (sketch::three_sentinel_head_at(r, run)
        && (0_usize..4).all(|i| {
            i.checked_mul(8)
                .and_then(|off| values.checked_add(off))
                .is_some_and(|at| r.pf64(at).is_ok_and(f64::is_finite))
        })
        && r.zeros(run.checked_add(sentinel_box::LEN)?, 4))
    .then_some(end)
}

/// Whether the bytes after an edge's curve reference stand at the reader: a flag byte, two i32
/// `-1` and six zero bytes.
fn curve_tail_at(r: &Reader<'_>) -> bool {
    let (Some(flag_at), Some(m1_at), Some(z_at)) = (
        r.p.checked_add(curve_tail::FLAG),
        r.p.checked_add(curve_tail::MINUS_ONES),
        r.p.checked_add(curve_tail::ZEROS),
    ) else {
        return false;
    };
    r.byte(flag_at).is_ok_and(|flag| flag <= 1)
        && r.eq(m1_at, &curve_tail::MINUS_ONES_VALUE)
        && r.zeros(z_at, curve_tail::LEN - curve_tail::ZEROS)
}

/// The words before a macro feature's component, before a u32 flag and u16 `1`.
const MACRO_COMPONENT_LEAD: [u8; 16] = [4, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];

/// `moMacroFeature_c`: a feature whose block is followed by one or more
/// parts; each later part opens with its own feature block.
pub(crate) fn macrofeature(r: &mut Reader<'_>) -> Res<V> {
    let head = feature(r, "moMacroFeature_c")?;
    if r.p >= r.len() {
        return Ok(head);
    }
    let (first, held) = macro_part(r)?;
    let (mut parts, mut held) = (vec![first], vec![held]);
    loop {
        let z = r.zero_run(r.p, MACRO_ZERO_REACH);
        let Some(after) = r.p.checked_add(z) else {
            r.skip(z);
            break;
        };
        if after.checked_add(2).is_none_or(|end| end > r.len()) || objat(r, after) {
            r.skip(z);
            break;
        }
        if r.attempt(|r| block(r, "moMacroFeature_c", false))?.is_err() {
            break;
        }
        let (part, holds) = macro_part(r)?;
        parts.push(part);
        held.push(holds);
    }
    note_mesh_sources(r, &head, &parts);
    let number = head.get("oid").as_int();
    if let Some(number) = number.and_then(|number| u32::try_from(number).ok()) {
        let held = held.into_iter();
        r.macros.extend(held.map(|part| (number, part)));
    }
    Ok(V::map([("head", head), ("parts", V::List(parts))]))
}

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
    let mut mesh = MacroMesh::default();
    for (table, stride, what) in [
        (&mut mesh.vertices, macro_mesh_vertex::LEN, "mesh vertex"),
        (&mut mesh.faces, macro_mesh_face::LEN, "mesh face"),
    ] {
        let n = r.u32()?;
        if r.u32()? != n {
            return Err(bad(format!("{what} counts differ at +{}", r.p)));
        }
        let len = usize::try_from(n)
            .ok()
            .and_then(|n| n.checked_mul(stride))
            .filter(|&len| r.p.checked_add(len).is_some_and(|end| end <= r.len()))
            .ok_or_else(|| bad(format!("{what} count {n}")))?;
        if n != 0 && !r.eq(r.p, &[3, 0, 0, 0]) {
            return Err(bad(format!("{what} record at +{}", r.p)));
        }
        *table = (r.p, n);
        r.skip(len);
        counts.push(V::from(n));
    }
    r.macro_meshes.push(mesh);
    Ok(V::map([("mesh", V::List(counts))]))
}

/// What the reference from `from` up to the cursor names.
fn reference(r: &Reader<'_>, from: usize) -> Option<MacroReference> {
    let first = r.sketch_slots.partition_point(|(at, ..)| *at < from);
    match r.sketch_slots.get(first..)? {
        [] => r.entity_in(from..r.p).map(MacroReference::Entity),
        &[(_, sketch, slot)] => Some(MacroReference::InSketch { sketch, slot }),
        _ => None,
    }
}

/// One macro-feature part: 58 bytes, a mark record, twelve strings, u32 `0`,
/// a 3x3 rotation, u32 `1` or `0`, an identifier, a translation, a scale, zero
/// bytes, the component lead and a component, zero bytes, u32 `1` and the
/// icon paths.
fn macro_part(r: &mut Reader<'_>) -> Res<(V, WalkedMacro)> {
    let mut hops = Vec::new();
    let n = r.pu16(r.p)?;
    if n != 0
        && r.p
            .checked_add(2)
            .is_some_and(|p| super::refs::hop_at(r, p))
    {
        // A u16 count and that many identity hops of the macro's faces.
        r.skip(2);
        for _ in 0..n {
            hops.push(V::from(r.ptr(None)?));
        }
        // Further hops, each after up to eight small u32 words, and further counted hop lists.
        loop {
            if r.pu16(r.p).is_ok_and(|n| n != 0 && !tagword(n))
                && r.p
                    .checked_add(2)
                    .is_some_and(|p| super::refs::hop_at(r, p))
                && !super::refs::hop_at(r, r.p)
            {
                hops.push(V::from(r.u16()?));
                continue;
            }
            let Some(words) = (0..=MACRO_HOP_WORDS).find(|&k| {
                (0..k).all(|i| {
                    i.checked_mul(4)
                        .and_then(|off| r.p.checked_add(off))
                        .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= MACRO_HOP_WORD_MAX))
                }) && k
                    .checked_mul(4)
                    .and_then(|off| r.p.checked_add(off))
                    .is_some_and(|p| super::refs::hop_at(r, p))
            }) else {
                break;
            };
            for _ in 0..words {
                hops.push(V::from(r.u32()?));
            }
            hops.push(V::from(r.ptr(None)?));
        }
        let reach =
            r.p.checked_add(MACRO_HEAD_REACH)
                .ok_or_else(|| bad("macro feature head reach"))?;
        let Some(at) = (r.p..reach).find(|&q| isclass(r, q, PMARK).unwrap_or(false)) else {
            return Err(bad(format!(
                "macro feature mark record after the hops at +{}",
                r.p
            )));
        };
        r.jump(at)?;
    } else {
        r.skip(MACRO_HEAD);
    }
    r.ptr(Some(PMARK))?;
    let mut part = WalkedMacro::default();
    let mut strings = Vec::new();
    for _ in 0..MACRO_STRINGS {
        r.skip(r.zero_run(r.p, r.len()));
        strings.push(V::Str(r.cstring()?));
    }
    let word = r.u32()?;
    let rotation = f64s(r, 9)?;
    if r.u32()? > 1 {
        let at = r.p.checked_sub(4).map_or(0_usize, |at| at);
        return Err(bad(format!("macro feature u32 1 at +{at}")));
    }
    r.u32()?;
    let translation = f64s(r, 3)?;
    let scale = r.f64()?;
    // The counted lead stands after zero bytes, alone or behind a u16 count of back-references.
    let counted_at = |z: usize| {
        let lead = r.p.checked_add(z)?;
        if macro_lead_words(r, lead).is_some() {
            return Some((z, None));
        }
        let ids = r.pu16(lead).map_or(0, usize::from);
        let after = lead.checked_add(2).filter(|_| ids > 0)?;
        macro_lead_words(r, macro_references_end(r, after, ids)).map(|_| (z, Some(ids)))
    };
    let found = r
        .zero_leads(r.p, MACRO_ZERO_REACH, size_of::<u16>())
        .find_map(counted_at);
    let z = found.map_or_else(|| r.zero_run(r.p, MACRO_ZERO_REACH), |(z, _)| z);
    let counted = found.map(|(_, ids)| ids);
    let lead =
        r.p.checked_add(z)
            .ok_or_else(|| bad("macro feature lead offset"))?;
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
        r.skip(const { MACRO_LEAD_HEAD.len() + 4 });
        for _ in 0..k {
            let mark = r.u32()?;
            part.marks.push(mark);
            values.push(V::from(mark));
        }
        let components = r.u16()?;
        for _ in 0..components {
            if !objat(r, r.p) {
                break;
            }
            let from = r.p;
            values.push(V::from(r.ptr(None)?));
            part.references.push(reference(r, from));
            if curve_tail_at(r) {
                r.skip(curve_tail::LEN);
            } else if let Some(end) = face_box_end(r) {
                // After a face reference: its handle block, its box, u32 `0` and two u32.
                r.p = end;
            }
        }
        V::List(values)
    } else if r.eq(lead, &MACRO_COMPONENT_LEAD)
        && lead
            .checked_add(MACRO_COMPONENT_LEAD.len())
            .is_some_and(|at| r.pu32(at).is_ok_and(|w| w <= 1))
        && lead
            .checked_add(const { MACRO_COMPONENT_LEAD.len() + 4 })
            .is_some_and(|at| r.eq(at, &[1, 0]))
    {
        r.skip(
            z.checked_add(const { MACRO_COMPONENT_LEAD.len() + 6 })
                .ok_or_else(|| bad("macro feature component lead skip"))?,
        );
        V::from(r.ptr(None)?)
    } else {
        r.skip(z);
        macro_mesh(r)?
    };
    let mut maps = Vec::new();
    loop {
        let z = r.zero_run(r.p, usize::MAX);
        let Some(at) = r.p.checked_add(z) else {
            break;
        };
        if !(r.pu16(at).is_ok_and(|n| n != 0)
            && at.checked_add(2).is_some_and(|p| r.eq(p, &STRING_MARKER)))
        {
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
        let settings = names.iter().zip(&words).zip(&strings);
        part.settings
            .extend(settings.filter_map(|((name, word), value)| {
                let word = u32::try_from(word.as_int()?).ok()?;
                Some((name.as_str()?.to_owned(), word, value.as_str()?.to_owned()))
            }));
        maps.push(V::map([
            ("names", V::List(names)),
            ("words", V::List(words)),
            ("values", V::List(strings)),
        ]));
    }
    r.skip(r.zero_run(r.p, r.len()));
    if !r.eq(r.p, &STRING_MARKER) {
        r.expect_bytes(&[1, 0, 0, 0], "macro feature icons u32 1")?;
    }
    let mut objects = Vec::new();
    if !maps.is_empty() {
        loop {
            let z = r.zero_run(r.p, MACRO_ICON_GAP);
            if r.p.checked_add(z).is_none_or(|at| !objat(r, at)) {
                break;
            }
            r.skip(z);
            objects.push(V::from(r.ptr(None)?));
            if sketch::body_selector_at(r, r.p) {
                // A body's selector, then u16 `0`, a u32 flag, a byte and a u16.
                body_selector(r)?;
                if r.zeros(r.p, 2)
                    && r.p
                        .checked_add(PLANE_SELECTOR_TAIL)
                        .is_some_and(|at| objat(r, at))
                {
                    r.skip(PLANE_SELECTOR_TAIL);
                }
            }
        }
    }
    let mut icons = Vec::new();
    loop {
        let z = r.zero_run(r.p, MACRO_ICON_GAP);
        if !r
            .p
            .checked_add(z)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
        {
            break;
        }
        r.skip(z);
        icons.push(V::Str(r.cstring()?));
    }
    let read = V::map([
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
    ]);
    Ok((read, part))
}

#[cfg(test)]
mod tests {
    use super::{macro_mesh, MacroMesh};
    use crate::test_support::carchive::reader_over;
    use cadmpeg_test_support::bytes::push_fields;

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
        push_fields(&mut bytes, "u32:1 u32:1 u32:3");
        for i in [0_u32, 1, 2] {
            bytes.extend_from_slice(&i.to_le_bytes());
        }

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut reader = reader_over(&ctx, &bytes);
        let snap = reader.snapshot();
        macro_mesh(&mut reader).expect("macro mesh reads");
        let mesh = MacroMesh {
            vertices: (8, 2),
            faces: (72, 1),
        };
        assert_eq!(reader.macro_meshes, [mesh]);
        reader.restore(snap);
        assert!(reader.macro_meshes.is_empty());
    }

    #[test]
    fn a_macro_part_keeps_its_references_their_marks_and_its_settings() {
        use crate::test_support::carchive::{inline_declaration, read_with};
        use crate::test_support::cstring;

        let words = |words: &[u32]| {
            let words = words.iter().flat_map(|word| word.to_le_bytes());
            words.collect::<Vec<_>>()
        };
        let mut bytes = vec![0; super::MACRO_HEAD + 2];
        for _ in 0..super::MACRO_STRINGS {
            bytes.extend(cstring(""));
        }
        bytes.extend([0; 4 + 9 * 8 + 4 + 4 + 3 * 8 + 8]);
        bytes.extend(super::MACRO_LEAD_HEAD);
        bytes.extend(words(&[1, 8]));
        bytes.extend([1, 0]);
        bytes.extend(inline_declaration("moMacroFeatSurfIdRep_c"));
        bytes.extend([0, 0]);
        bytes.extend(inline_declaration("moFR_c"));
        bytes.extend([0, 0]);
        bytes.extend(words(&[33, 7, 3, 14, 16]));
        bytes.extend([2, 0]);
        bytes.extend(cstring("BossType"));
        bytes.extend(cstring("Style"));
        bytes.extend(super::MACRO_LEAD_HEAD);
        bytes.extend(words(&[2, 2, 0]));
        bytes.extend([2, 0]);
        bytes.extend(cstring("1"));
        bytes.extend(cstring(""));
        bytes.extend([1, 0, 0, 0]);
        bytes.extend(cstring("icon"));
        bytes.extend([0; 80]);
        read_with(&bytes, None, |reader| {
            let (_, part) = super::macro_part(reader).unwrap();
            assert_eq!((part.references.len(), part.marks), (1, vec![8]));
            let settings = [("BossType", 2, "1"), ("Style", 0, "")];
            let settings = settings.map(|(name, word, value)| (name.into(), word, value.into()));
            assert_eq!(part.settings, settings);
        });
    }
}
