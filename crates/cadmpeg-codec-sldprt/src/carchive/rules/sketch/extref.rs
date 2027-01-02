// SPDX-License-Identifier: Apache-2.0
//! External-reference sketch entity rules (`sketchextref`), split by record family.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::feature::before_named_string;
use super::{
    arc_circle, arc_circle_at, arc_range_before_circle_at, at_off, backed_geometry_at, bad,
    before_handle_gap, blob, body_handle_block, comp_profile_point_end, context_component_at,
    cseh_tail, cseh_transforms, curve_body_block_at, edge_circle, edge_circle_mark,
    edge_circle_values, edge_lead_narrow, entname, extent_face_box, extent_face_tail_at, f64s,
    face_two_handle_box, frame, group_curve_end, handle_run, handle_tail_at,
    handle_transforms_after_zeros, handle_version, in_context_body_ffs_lead,
    in_context_cylinder_at, in_context_face_body_at, isclass, iscomp, isver, line_direction,
    line_handle_in, mate_reference_tail, mate_selection_start, name_tail, named_block_len,
    named_handle, named_handle_9000, named_words_block, named_zero_version_block, objat,
    object_after_zeros, off, pattern_plane_line, selection_head, sentinel_box, sub, sub_at,
    synch_edge_handle_at, synch_group_box_end, synch_group_handle_at, tagword,
    three_sentinel_head_at, two_word, version_tail, versioned_name_at, vertex_handle_len,
    zeros12_then, Ptr, Reader, Res, BODY_BLOCK_VERSION_ZEROS, BODY_HANDLE_RUN_LEAD,
    BODY_HANDLE_SHORT_TAIL_ZEROS, BODY_HANDLE_TAIL_ZEROS, BODY_HANDLE_WORD_LEAD, CSEH_ZEROS,
    CURVE_BODY_AT, CURVE_BODY_ID_AT, CURVE_BODY_VERSION_AT, CURVE_EDGE_LONG_SCALE_AT,
    CURVE_EDGE_LONG_VERSION_AT, CURVE_EDGE_SCALE_AT, CURVE_EDGE_TAIL_ZEROS, CURVE_FLAG_TAIL_ZEROS,
    EDGE_CIRCLE_GAP, END_POINT_RUN_AT, EXTENT_FACE_TAIL_BACK, FACE_BARE_TAIL_ZEROS, FACE_BOX_LEAD,
    FACE_BOX_TAIL, FACE_ENTITY_BLOCK, FACE_HANDLE_REACH, FACE_TWO_RUN_BOX_LEAD, FACE_TWO_RUN_ZEROS,
    GROUP_POINT_AFTER_RUN, GROUP_POINT_REACH, HANDLE_ZERO_VERSION_TAIL, IN_CONTEXT_BODY_LEAD,
    IN_CONTEXT_CYLINDER_VALUES, IN_CONTEXT_FACE_VALUES_REACH, IN_CONTEXT_TAIL_REACH,
    LINE_NAME_LEAD, M12345, NAMED_HANDLE_EARLY_LEAD, NAMED_VERTEX_LEAD, NAMED_VERTEX_NEAR,
    NEXT_REFERENCES, PLANE_LINE_HANDLE, PLANE_LINE_REACH, SHORT_BLOCK_PAIR_AT, SHORT_BLOCK_SKIP,
    SHORT_BLOCK_VERSION_AT, SILHOUETTE_NAME_LEAD, SILHOUETTE_NAME_ZEROS, SILHOUETTE_ZEROS,
    STRING_MARKER, SUPPORT_VERSION_LEAD, SUPPORT_VERSION_ZEROS, SYNCH_EDGE_POINT_AT,
    SYNCH_EDGE_REACH, SYNCH_EDGE_VALUES, SYNCH_EDGE_VALUES_AT, SYNCH_GROUP_HANDLE,
    SYNCH_GROUP_REACH, SYNCH_GROUP_VALUES, SYNCH_GROUP_VALUES_AT, V,
};
use crate::carchive::start_blocks::BLOCK_ANCHOR;

pub(crate) fn sketchextref(reader: &mut Reader<'_>) -> Res<V> {
    let me = reader
        .last_class()
        .map_or_else(String::new, |c| c.to_string());
    let in_extent = reader
        .trace
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|frame| &*frame.class == "sgExtEnt_c");
    let entry = reader.ptr(None)?;
    let at = reader.p;
    if at == reader.len() {
        return Ok(V::from(entry));
    }
    if reader.st.reference.mate_reference {
        return mate_reference_tail(reader, entry);
    }
    if let Some(value) = sketchextref_in_context(reader, &entry, at, &me, in_extent)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_transforms(reader, &entry, at, &me)? {
        return Ok(value);
    }
    let eclass = entry.obj_class().map(str::to_owned);
    let eclass = eclass.as_deref();
    if let Some(value) = sketchextref_extent_and_line(reader, &entry, at, &me, eclass, in_extent)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_synch_and_curve(reader, &entry, at, &me, eclass)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_circle_and_mate(reader, &entry, at, &me, eclass)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_silhouette(reader, &entry, at, eclass)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_end_point_and_block(reader, &entry, at, &me, eclass)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_vertex(reader, &entry, at, eclass, in_extent)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_face_and_body(reader, &entry, at, &me, eclass, in_extent)? {
        return Ok(value);
    }
    if let Some(value) = sketchextref_tail(reader, &entry, at, &me, eclass)? {
        return Ok(value);
    }
    Ok(V::from(entry))
}

fn sketchextref_in_context(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    in_extent: bool,
) -> Res<Option<V>> {
    if in_extent
        && me == "moSketchExtRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && extent_face_tail_at(reader, at)
    {
        // The handle tail of a converted face starts in the last two zero bytes of the face.
        reader.p = sub_at(at, EXTENT_FACE_TAIL_BACK, "extent face tail back")?;
        let kind = cseh_tail(reader, false)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), kind])));
    }
    if !reader.st.mate
        && me == "moCylinderRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && context_component_at(reader, at, false)
    {
        // The in-context form of a cylinder: u16 `0`, u16 `1`, a context component, twelve zero
        // bytes, i32 `-1`, the box and the cylinder (eleven f64), seven zero bytes and u16 `3`.
        if let Some(found) = reader.form(|reader| {
            reader.skip(4);
            let context = reader.ptr(None)?;
            if let Some((values_at, end)) = in_context_cylinder_at(reader, reader.p) {
                reader.p = values_at;
                let values = f64s(reader, IN_CONTEXT_CYLINDER_VALUES)?;
                reader.p = end;
                return Ok(Some(V::map([
                    ("entry", V::from(entry.clone())),
                    ("context", V::from(context)),
                    ("values", values),
                ])));
            }
            Ok(None)
        })? {
            return Ok(Some(found));
        }
    }
    if !reader.st.mate
        && me == "moSingleFaceRef_w"
        && entry.obj_class() == Some("moCompFace_c")
        && context_component_at(reader, at, false)
    {
        // The in-context form: u16 `0`, u16 `1` and a context component (with the component
        // transforms and the face's handle block).
        if let Some(found) = reader.form(|reader| {
            reader.skip(4);
            let context = reader.ptr(None)?;
            let box_at = if reader.zeros(reader.p, 12)
                && off(reader.p, 12).is_some_and(|p| in_context_face_body_at(reader, p, 1))
            {
                reader.p.checked_add(12)
            } else {
                // Values and a version block between the context component and the box.
                reader
                    .p
                    .checked_add(IN_CONTEXT_FACE_VALUES_REACH)
                    .and_then(|reach| {
                        (reader.p..reach).find(|&q| {
                            sub(q, 4).is_some_and(|p| reader.ffs(p, 4))
                                && in_context_face_body_at(reader, q, 4)
                        })
                    })
            };
            if let Some(box_at) = box_at {
                // Twelve zero bytes (or values up to i32 `-1`) and the face's box, then u32 `1`, a
                // compressed body of the face's feature and u16 `0`, two u32 and an optional solid
                // body after u16 `0`.
                let lead_len = sub_at(box_at, reader.p, "in-context face lead len")?;
                let lead = V::Bytes(reader.slice(reader.p, lead_len).to_vec());
                reader.p = box_at;
                let frame = f64s(reader, 4)?;
                reader.skip(4);
                let body = blob(reader)?;
                reader.expect_zeros(2, "in-context face u16 0 after the body")?;
                let words = V::List(vec![V::from(reader.u32()?), V::from(reader.u32()?)]);
                let solid = if reader.zeros(reader.p, 2)
                    && off(reader.p, 2)
                        .is_some_and(|p| isclass(reader, p, &["moSolidRef_w"]).unwrap_or(false))
                {
                    // u16 `0`, then the solid body with its body selector and handle block.
                    reader.skip(2);
                    let solid = reader.ptr(None)?;
                    super::super::feature::body_selector(reader)?;
                    super::super::endspec::up_to_body_handle(reader)?;
                    let context_lead = if context_component_at(reader, reader.p, false) {
                        Some(4)
                    } else {
                        // The handle block can end with the form's u16 `0`.
                        (sub(reader.p, 2).is_some_and(|p| context_component_at(reader, p, false)))
                            .then_some(2)
                    };
                    if let Some(lead) = context_lead {
                        // The body's own in-context form: its context component, zero bytes, u32 `1`
                        // and a compressed body, then words up to the next object.
                        reader.skip(lead);
                        reader.ptr(None)?;
                        if let Some(z) = (0..=IN_CONTEXT_BODY_LEAD).find(|&z| {
                            (reader.zeros(reader.p, z) || in_context_body_ffs_lead(reader, z))
                                && off(reader.p, z).is_some_and(|p| reader.eq(p, &[1, 0, 0, 0]))
                                && reader
                                    .p
                                    .checked_add(z)
                                    .and_then(|p| p.checked_add(4))
                                    .is_some_and(|p| {
                                        super::super::feature::isblob(reader, p).unwrap_or(false)
                                    })
                        }) {
                            reader.skip(at_off(z, 4, "in-context body skip")?);
                            blob(reader)?;
                        }
                        if let Some(next) = reader
                            .p
                            .checked_add(IN_CONTEXT_TAIL_REACH)
                            .and_then(|reach| (reader.p..reach).find(|&q| objat(reader, q)))
                        {
                            reader.jump(next)?;
                        }
                    }
                    solid
                } else {
                    Ptr::Null
                };
                return Ok(Some(V::map([
                    ("entry", V::from(entry.clone())),
                    ("context", V::from(context)),
                    ("lead", lead),
                    ("frame", frame),
                    ("body", body),
                    ("words", words),
                    ("solid", V::from(solid)),
                ])));
            }
            Ok(None)
        })? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn sketchextref_transforms(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
) -> Res<Option<V>> {
    if !reader.st.mate && entry.is_obj() {
        // An optional version and a long zero run before the component transforms.
        let from = if isver(reader, at) {
            at_off(at, 4, "component transform offset")?
        } else {
            at
        };
        if let Some(start) = handle_transforms_after_zeros(reader, from) {
            reader.p = start;
            let mut n = cseh_transforms(reader)?;
            n.set("entry", V::from(entry.clone()));
            return Ok(Some(n));
        }
    }
    if !reader.st.mate
        && entry.is_obj()
        && isver(reader, at)
        && off(at, 4).is_some_and(|p| {
            super::super::feature::component_transform::component_transforms_at(reader, p)
        })
    {
        // The version before the component transforms.
        reader.p = at_off(at, 4, "component transform offset")?;
    }
    if (!reader.st.mate || (me == "moLineRef_w" && entry.obj_class() == Some("moCompFace_c")))
        && entry.is_obj()
        && super::super::feature::component_transform::component_transforms_at(reader, reader.p)
    {
        let handle_tail = super::super::feature::component_transform::component_transform_pair_end(
            reader, reader.p,
        )
        .is_some_and(|end| handle_tail_at(reader, end));
        if handle_tail {
            let mut n = cseh_transforms(reader)?;
            n.set("entry", V::from(entry.clone()));
            return Ok(Some(n));
        }
        if let Some(mark) = (me == "moCircleRef_w" && entry.obj_class() == Some("moCompEdge_c"))
            .then(|| {
                super::super::feature::component_transform::component_transform_pair_end(
                    reader, reader.p,
                )
            })
            .flatten()
            .and_then(|from| edge_circle_mark(reader, from))
        {
            let mut n =
                super::super::feature::component_transform::component_transform_pair(reader)?;
            let handle_len = sub_at(mark, reader.p, "edge circle handle len")?;
            n.set(
                "handle",
                V::Bytes(reader.slice(reader.p, handle_len).to_vec()),
            );
            reader.p = mark;
            let (circle, flag) = edge_circle(reader)?;
            reader.expect_zeros(4, "edge circle u32 0")?;
            n.set("entry", V::from(entry.clone()));
            n.set("circle", circle);
            n.set("flag", V::from(flag));
            return Ok(Some(n));
        }
        let mut n = super::super::feature::component_transform::component_transforms(reader)?;
        n.set("entry", V::from(entry.clone()));
        return Ok(Some(n));
    }
    Ok(None)
}

fn sketchextref_extent_and_line(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    eclass: Option<&str>,
    in_extent: bool,
) -> Res<Option<V>> {
    if (reader.st.sk.byref() || reader.st.core.framed)
        && me == "moCircleRef_w"
        && eclass == Some("moCompSketchEntHandle_c")
        && arc_circle_at(reader, reader.p)
    {
        // A plane reference to a sketch arc: the arc's circle after its parameter range.
        let (circle, flag) = arc_circle(reader)?;
        return Ok(Some(V::map([
            ("entry", V::from(entry.clone())),
            ("circle", circle),
            ("flag", V::from(flag)),
        ])));
    }
    if in_extent && me == "moSingleFaceRef_w" && eclass == Some("moCompFace_c") {
        if let Some((values, words)) = extent_face_box(reader, at) {
            if let Some(name_at) = words
                .checked_add(12)
                .and_then(|words_12| reader.string_after_zeros(words_12, LINE_NAME_LEAD))
            {
                // The face's handle block, its parameter box (four f64), three u32 and the face's
                // name.
                reader.p = values;
                let bounds = f64s(reader, 4)?;
                let ids = (0..3)
                    .map(|_| reader.u32().map(V::from))
                    .collect::<Res<Vec<_>>>()?;
                reader.p = name_at;
                let name = reader.cstring()?;
                return Ok(Some(V::map([
                    ("entry", V::from(entry.clone())),
                    ("bounds", bounds),
                    ("words", V::List(ids)),
                    ("name", V::Str(name)),
                ])));
            }
        }
    }
    let entity_line = in_extent && eclass == Some("moCompSketchEntHandle_c");
    if me == "moLineRef_w" && (eclass == Some("moCompRefPlane_c") || entity_line) {
        let from = at
            .checked_sub(PLANE_LINE_HANDLE + 8)
            .ok_or_else(|| bad(format!("plane line reference at +{at}")))?;
        let reach = at_off(at, PLANE_LINE_REACH, "plane line reach")?;
        if let Some(run) = line_handle_in(reader, from..reach) {
            if let Some(tail) = pattern_plane_line(reader, run) {
                reader.p = tail;
                return Ok(Some(V::from(entry.clone())));
            }
            // Words, the handle block, the line's range and geometry and its direction block.
            let word_len = run
                .max(at)
                .checked_sub(at)
                .ok_or_else(|| bad("plane line words len"))?;
            let words = reader.slice(at, word_len).to_vec();
            let from = reader.p;
            reader.p = at_off(run, PLANE_LINE_HANDLE, "plane line handle")?;
            let range = f64s(reader, 2)?;
            let geometry = f64s(reader, 6)?;
            let end = reader.p;
            if entity_line {
                if let Some(name_at) = reader.string_after_zeros(end, LINE_NAME_LEAD) {
                    // Zero bytes and the entity's name after its geometry.
                    reader.p = name_at;
                    let name = reader.cstring()?;
                    return Ok(Some(V::map([
                        ("entry", V::from(entry.clone())),
                        ("words", V::Bytes(words)),
                        ("range", range),
                        ("geometry", geometry),
                        ("name", V::Str(name)),
                    ])));
                }
            }
            let direction = if entity_line {
                reader.attempt(line_direction)?
            } else {
                Ok(line_direction(reader)?)
            };
            match direction {
                Ok(direction) => {
                    return Ok(Some(V::map([
                        ("entry", V::from(entry.clone())),
                        ("words", V::Bytes(words)),
                        ("range", range),
                        ("geometry", geometry),
                        ("direction", direction),
                    ])));
                }
                Err(_) => reader.p = from,
            }
        }
    }
    Ok(None)
}

fn sketchextref_synch_and_curve(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    eclass: Option<&str>,
) -> Res<Option<V>> {
    if me == "moLoftSynchRef_c" && eclass == Some("moCompEdge_c") {
        let reach = at_off(at, SYNCH_EDGE_REACH, "synch edge reach")?;
        if let Some(run) = (at..reach)
            .take_while(|&q| !objat(reader, q))
            .find(|&q| synch_edge_handle_at(reader, q))
        {
            // Words, then the edge's handle block with its point, a value and ten values.
            let word_len = sub_at(run, at, "synch edge words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, 12, "synch edge ver")?;
            let version = reader.u32()?;
            reader.p = at_off(run, SYNCH_EDGE_POINT_AT, "synch edge point")?;
            let point = f64s(reader, 3)?;
            let value = reader.f64()?;
            reader.p = at_off(run, SYNCH_EDGE_VALUES_AT, "synch edge values")?;
            let values = f64s(reader, SYNCH_EDGE_VALUES)?;
            reader.skip(4);
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
                ("point", point),
                ("value", V::from(value)),
                ("values", values),
            ])));
        }
    }
    if matches!(me, "moLoftSynchRef_c" | "moGeneralCurveRef_w")
        && eclass == Some("moCompEntGroup_c")
    {
        // Words and further component objects, then the group's handle block with its four
        // values, u32 `1` and an identifier.
        if let Some(found) = reader.form(|reader| {
            let mut members = Vec::new();
            let mut q = at;
            let mut found = None;
            let reach = at_off(at, SYNCH_GROUP_REACH, "synch group reach")?;
            while q < reach {
                if me == "moLoftSynchRef_c" && synch_group_handle_at(reader, q) {
                    found = Some(q);
                    break;
                }
                if let Some(end) = synch_group_box_end(reader, q) {
                    // The handle block with the box form: its values end the reference; the owner's
                    // block reads the words after them.
                    let word_len = sub_at(q, at, "synch group words")?;
                    let words = reader.slice(at, word_len).to_vec();
                    reader.p = end;
                    return Ok(Some(V::map([
                        ("entry", V::from(entry.clone())),
                        ("members", V::List(members)),
                        ("words", V::Bytes(words)),
                    ])));
                }
                if objat(reader, q)
                    && reader
                        .tagged_class_at(q)
                        .is_some_and(|c| c.starts_with("moComp"))
                {
                    reader.p = q;
                    let Ok(member) = reader.attempt(|r| r.ptr(None))? else {
                        break;
                    };
                    members.push(V::from(member));
                    q = reader.p;
                } else {
                    q = at_off(q, 1, "synch group step")?;
                }
            }
            let Some(run) = found else {
                return Ok(None);
            };
            let word_len = sub_at(run, at, "synch group words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, 16, "synch group version")?;
            let version = reader.u32()?;
            reader.p = at_off(run, SYNCH_GROUP_VALUES_AT, "synch group values")?;
            let point = f64s(reader, SYNCH_GROUP_VALUES)?;
            reader.skip(4);
            let id = reader.u32()?;
            reader.p = at_off(run, SYNCH_GROUP_HANDLE, "synch group handle")?;
            Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("members", V::List(members)),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
                ("point", point),
                ("id", V::from(id)),
            ])))
        })? {
            return Ok(Some(found));
        }
    }
    if me == "moGeneralCurveRef_w" && eclass == Some("moCompEdge_c") {
        let edge_scale_at = |scale: usize| {
            reader.pf64(scale).is_ok_and(|v| v == 1.0)
                && off(scale, 8).is_some_and(|p| reader.byte(p).is_ok_and(|b| b <= 1))
                && off(scale, 9).is_some_and(|p| reader.ffs(p, 8))
        };
        let face_reach = at_off(at, FACE_HANDLE_REACH, "curve edge reach")?;
        if let Some(run) = reader.find(&M12345[..8], at, face_reach).filter(|&run| {
            let Some(scale) = run.checked_add(CURVE_EDGE_SCALE_AT) else {
                return false;
            };
            !off(run, 8).is_some_and(|p| reader.eq(p, &M12345[..4]))
                && off(run, 8).is_some_and(|p| reader.zeros(p, 4))
                && off(run, 16)
                    .is_some_and(|p| sub(scale, p).is_some_and(|len| reader.zeros(p, len)))
                && edge_scale_at(scale)
                && off(scale, 17).is_some_and(|p| reader.zeros(p, CURVE_EDGE_TAIL_ZEROS))
                && off(scale, 17 + CURVE_EDGE_TAIL_ZEROS).is_some_and(|p| objat(reader, p))
        }) {
            // The edge's handle block with two i32 -12345, zero bytes, f64 `1`, a flag byte, two
            // i32 `-1` and zero bytes before the next object.
            reader.p = at_off(run, 12, "curve edge ver")?;
            let version = reader.u32()?;
            reader.p = at_off(run, CURVE_EDGE_SCALE_AT, "curve edge scale")?;
            let scale = reader.f64()?;
            let flag = reader.u8()?;
            reader.skip(8 + CURVE_EDGE_TAIL_ZEROS);
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("version", V::from(version)),
                ("scale", V::from(scale)),
                ("flag", V::from(flag)),
            ])));
        }
        let reach = (at..face_reach)
            .find(|&q| objat(reader, q))
            .unwrap_or(face_reach);
        if let Some(run) = reader.find(&M12345, at, reach).filter(|&run| {
            let Some(scale) = run.checked_add(CURVE_EDGE_LONG_SCALE_AT) else {
                return false;
            };
            three_sentinel_head_at(reader, run)
                && sub(scale, 8).is_some_and(|p| reader.zeros(p, 8))
                && edge_scale_at(scale)
        }) {
            // The edge's handle block with three i32 -12345, u32 `0`, the version and zero bytes;
            // its owner reads the f64 `1` and what follows.
            let word_len = sub_at(run, at, "curve edge words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, CURVE_EDGE_LONG_VERSION_AT, "curve edge long ver")?;
            let version = reader.u32()?;
            reader.p = at_off(run, CURVE_EDGE_LONG_SCALE_AT, "curve edge long scale")?;
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
            ])));
        }
        if let Some(block) = curve_body_block_at(reader, at) {
            // Zero bytes, the edge's handle block with three i32 -12345, f64 `1`, a byte `1`, the
            // curve's compressed body, and two i32 `-1` and six zero bytes.
            reader.p = at_off(block, CURVE_BODY_ID_AT, "curve body id")?;
            let id = reader.u32()?;
            reader.p = at_off(block, CURVE_BODY_VERSION_AT, "curve body ver")?;
            let version = reader.u32()?;
            reader.p = at_off(block, CURVE_BODY_AT, "curve body")?;
            let body = blob(reader)?;
            if reader.ffs(reader.p, 8)
                && off(reader.p, 8).is_some_and(|p| reader.zeros(p, CURVE_FLAG_TAIL_ZEROS))
            {
                // Two i32 `-1` and six zero bytes after the body.
                reader.skip(8 + CURVE_FLAG_TAIL_ZEROS);
            }
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("id", V::from(id)),
                ("version", V::from(version)),
                ("body", body),
            ])));
        }
    }
    Ok(None)
}

fn sketchextref_circle_and_mate(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    eclass: Option<&str>,
) -> Res<Option<V>> {
    if reader.st.mate
        && eclass == Some("moCompReferenceCurve_c")
        && entry
            .value()
            .is_some_and(|value| value.get("faceted").truthy() || value.get("component").truthy())
        && me == "moCircleRef_w"
    {
        let (circle, flag) = edge_circle_values(reader)?;
        if flag != 1 {
            return Err(bad("mate circle u32 1"));
        }
        return Ok(Some(V::map([
            ("entry", V::from(entry.clone())),
            ("circle", circle),
        ])));
    }
    if me == "moCircleRef_w" && eclass == Some("moCompEdge_c") {
        if !reader.st.mate {
            let reach = at
                .checked_add(const { FACE_HANDLE_REACH + M12345.len() })
                .ok_or_else(|| bad("circle edge reach"))?;
            if let Some(run) = reader.find(&M12345, at, reach).filter(|&run| {
                three_sentinel_head_at(reader, run)
                    && off(run, sentinel_box::BOX)
                        .is_some_and(|p| arc_range_before_circle_at(reader, p))
            }) {
                // The edge's handle block with three i32 -12345, its parameter range and its circle.
                reader.p = at_off(run, sentinel_box::BOX, "circle edge box")?;
                let range = f64s(reader, 2)?;
                let (circle, flag) = arc_circle(reader)?;
                return Ok(Some(V::map([
                    ("entry", V::from(entry.clone())),
                    ("range", range),
                    ("circle", circle),
                    ("flag", V::from(flag)),
                ])));
            }
        }
        if let Some(gap) = (0..EDGE_CIRCLE_GAP).find(|&k| {
            off(at, k).is_some_and(|p| {
                super::super::feature::isblob(reader, p).unwrap_or(false)
                    && off(p, 10).is_some_and(|q| reader.eq(q, &super::super::feature::BLOB_MARK))
            })
        }) {
            reader.p = at_off(at, gap, "circle edge blob")?;
            blob(reader)?;
            let (circle, flag) = edge_circle(reader)?;
            let mut direction = Vec::new();
            if reader.eq(reader.p, &[0, 0]) {
                // u16 `0` and no direction.
                reader.skip(2);
            } else {
                reader.expect_bytes(&[1, 0], "mate edge circle u16 1")?;
                for _ in 0..3 {
                    direction.push(V::from(reader.f64()?));
                }
            }
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("circle", circle),
                ("flag", V::from(flag)),
                ("direction", V::List(direction)),
            ])));
        }
    }
    if reader.st.mate && selection_head(reader, at) {
        reader.p = at;
        return super::super::ctx::mateselection(reader, me, entry.clone()).map(Some);
    }
    if let Some(start) = mate_selection_start(reader, at).filter(|_| reader.st.mate) {
        reader.p = at_off(start, 2, "mate selection start")?;
        return super::super::ctx::mateselection(reader, me, entry.clone()).map(Some);
    }
    Ok(None)
}

/// Where the name of a silhouette vertex stands when it follows the version at `version` and ten
/// zero bytes.
pub(super) fn silhouette_vertex_name(reader: &Reader<'_>, version: usize) -> Option<usize> {
    let zeros = version.checked_add(4)?;
    let name = zeros.checked_add(SILHOUETTE_NAME_ZEROS)?;
    (isver(reader, version)
        && reader.zeros(zeros, SILHOUETTE_NAME_ZEROS)
        && reader.eq(name, &STRING_MARKER))
    .then_some(name)
}

fn sketchextref_silhouette(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    eclass: Option<&str>,
) -> Res<Option<V>> {
    if eclass == Some("moCompSilhVertex_c")
        && (1..=16).contains(&reader.pu32(at)?)
        && (1..=8).contains(&reader.pu32(at_off(at, 20, "silh vertex")?)?)
    {
        let end = reader.pu32(at_off(at, 20, "silh vertex")?)?;
        reader.note_silhouette(at, Some(end));
        reader.skip(4);
        let first = vec![V::from(reader.f64()?), V::from(reader.f64()?)];
        reader.skip(4);
        if reader.zeros(reader.p, 4)
            && off(reader.p, 4).is_some_and(|p| {
                isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false)
            })
        {
            reader.skip(4);
            reader.ptr(None)?;
            if reader.zeros(reader.p, 14) && off(reader.p, 14).is_some_and(|p| objat(reader, p)) {
                // Fourteen zero bytes and no i32 `-1`.
                reader.skip(14);
            } else {
                let mut tail = zeros12_then(&[0xff; 4]);
                tail.extend_from_slice(&[0, 0]);
                reader.expect_bytes(&tail, "silhouette vertex context tail")?;
            }
            let bk = reader.ptr(None)?;
            let nm = entname(reader)?;
            return Ok(Some(V::List(vec![
                V::from(entry.clone()),
                V::List(first),
                V::from(bk),
                nm,
            ])));
        }
        reader.expect_zeros(10, "silhouette vertex 10 zero")?;
        reader.u32()?;
        reader.expect_zeros(4, "silhouette vertex u32 0")?;
        reader.u32()?;
        reader.expect_zeros(4, "silhouette vertex u32 0")?;
        if reader.eq(reader.p, &M12345[..8])
            && !off(reader.p, 8).is_some_and(|p| reader.eq(p, &M12345[..4]))
            && off(reader.p, 8).is_some_and(|p| reader.zeros(p, 4))
        {
            // Two i32 `-12345` in place of three.
            reader.skip(12);
            if let Some(name) = silhouette_vertex_name(reader, reader.p) {
                // The version, ten zero bytes and the name, with no backed-up point.
                reader.p = name;
                let nm = V::Str(reader.cstring()?);
                return Ok(Some(V::List(vec![
                    V::from(entry.clone()),
                    V::List(first),
                    V::None,
                    nm,
                ])));
            }
            version_tail(reader)?;
        } else {
            handle_run(reader)?;
        }
        reader.expect_zeros(2, "silhouette vertex u16 0")?;
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(Some(V::List(vec![
            V::from(entry.clone()),
            V::List(first),
            V::from(bk),
            nm,
        ])));
    }
    if eclass == Some("moCompSilhEdge_c") && (1..=16).contains(&reader.pu32(at)?) {
        reader.note_silhouette(at, None);
        reader.skip(4);
        let first = vec![V::from(reader.f64()?), V::from(reader.f64()?)];
        // The low bytes of the block's first field, and of the context component's tag, can be
        // zero, so that they start inside the run.
        let run = reader
            .p
            .checked_add(reader.zero_run(reader.p, SILHOUETTE_ZEROS))
            .ok_or_else(|| bad("silhouette zero run"))?;
        reader.p = (reader.p..=run)
            .rev()
            .find(|&q| {
                off(q, 16).is_some_and(|p| reader.eq(p, &M12345[..8]))
                    || isclass(reader, q, &["moContextChainComponent_c"]).unwrap_or(false)
            })
            .unwrap_or(run);
        if off(reader.p, 16).is_some_and(|p| reader.eq(p, &M12345))
            && !reader.eq(reader.p, &[1, 0, 0, 0])
        {
            reader.skip(16);
            handle_run(reader)?;
            let closed = sub(reader.p, 4).is_some_and(|p| reader.ffs(p, 4));
            if closed
                && reader.zeros(reader.p, 2)
                && off(reader.p, 2).is_some_and(|p| objat(reader, p))
            {
                // Two zero bytes after the i32 `-1`, then the backed-up geometry.
                reader.skip(2);
                let mut geometry = Vec::new();
                while backed_geometry_at(reader, reader.p) {
                    geometry.push(V::from(reader.ptr(None)?));
                }
                let nm =
                    if let Some(name) = reader.string_after_zeros(reader.p, SILHOUETTE_NAME_LEAD) {
                        reader.p = name;
                        V::Str(reader.cstring()?)
                    } else {
                        V::None
                    };
                return Ok(Some(V::List(vec![
                    V::from(entry.clone()),
                    V::List(first),
                    nm,
                    V::List(geometry),
                ])));
            }
            reader.expect_zeros(SILHOUETTE_NAME_ZEROS, "silhouette zero bytes")?;
            let named = reader.eq(reader.p, &STRING_MARKER);
            if !closed && !named {
                return Err(bad(format!("silhouette name at +{}", reader.p)));
            }
            let nm = if named {
                V::Str(reader.cstring()?)
            } else {
                V::None
            };
            return Ok(Some(V::List(vec![
                V::from(entry.clone()),
                V::List(first),
                nm,
            ])));
        }
        if let Some(end) = [50_usize, 54].into_iter().find(|&end| {
            off(reader.p, 16).is_some_and(|p| reader.eq(p, &M12345[..8]))
                && off(reader.p, 24).is_some_and(|p| reader.zeros(p, 4))
                && end
                    .checked_sub(32)
                    .and_then(|len| reader.p.checked_add(32).map(|p| reader.zeros(p, len)))
                    .unwrap_or(false)
                && off(reader.p, end).is_some_and(|p| reader.eq(p, &STRING_MARKER))
        }) {
            // The 50- or 54-byte handle tail: sixteen bytes, two i32 -12345, u32 0, the
            // version and eighteen or 22 zero bytes before the name.
            reader.skip(end);
            let nm = V::Str(reader.cstring()?);
            return Ok(Some(V::List(vec![
                V::from(entry.clone()),
                V::List(first),
                nm,
            ])));
        }
        if isclass(reader, reader.p, &["moContextChainComponent_c"])? {
            // The silhouette of another part: its context component, then the version and the name.
            let context = reader.ptr(None)?;
            let Some(at) = versioned_name_at(reader, reader.p) else {
                return Err(bad("silhouette context tail"));
            };
            reader.p = at;
            let nm = V::Str(reader.cstring()?);
            return Ok(Some(V::List(vec![
                V::from(entry.clone()),
                V::List(first),
                V::from(context),
                nm,
            ])));
        }
        reader.expect_bytes(&[1, 0, 0, 0], "silhouette u32 1")?;
        frame(reader, "silhouette frame")?;
        reader.expect_bytes(&[0], "silhouette u8 0")?;
        let kind = cseh_tail(reader, true)?;
        return Ok(Some(V::List(vec![
            V::from(entry.clone()),
            V::List(first),
            kind,
        ])));
    }
    Ok(None)
}

/// The identifier and the point of the end point reference whose handle block with two i32
/// `-12345` stands at `block`: u32 `1`, u32 `0`, the identifier, twelve zero bytes, the run,
/// u32 `0`, the version, eight zero bytes, the point (three f64), the fraction along the edge
/// (an f64) and u32 `0`. The last two bytes of that u32 open the extrusion's block.
fn end_point_two_sentinels(reader: &Reader<'_>, block: usize) -> Option<(usize, usize)> {
    const RUN: usize = 8;
    const POINT: usize = 24;
    let id_at = block.checked_add(8)?;
    let run_at = block.checked_add(END_POINT_RUN_AT)?;
    let zero_at = run_at.checked_add(RUN)?;
    let version_at = zero_at.checked_add(4)?;
    let point_at = version_at.checked_add(12)?;
    let fraction_at = point_at.checked_add(POINT)?;
    let end = fraction_at.checked_add(12)?;
    (reader.eq(block, &[1, 0, 0, 0, 0, 0, 0, 0])
        && reader.zeros(id_at.checked_add(4)?, 12)
        && reader.eq(run_at, &M12345[..RUN])
        && reader.zeros(zero_at, 4)
        && isver(reader, version_at)
        && reader.zeros(version_at.checked_add(4)?, 8)
        && reader
            .pf64(fraction_at)
            .is_ok_and(|fraction| (0.0..=1.0).contains(&fraction))
        && reader.zeros(end.checked_sub(4)?, 4)
        && reader.eq(end, &BLOCK_ANCHOR))
    .then_some((id_at, point_at))
}

fn sketchextref_end_point_and_block(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    eclass: Option<&str>,
) -> Res<Option<V>> {
    let zeros_ = reader.zero_run(at, CSEH_ZEROS);
    if me == "moEndPointRef_w" && zeros_ >= 2 {
        if let Some(z_at) = at.checked_add(zeros_) {
            if reader.eq(z_at, &[1, 0])
                && off(z_at, 2).is_some_and(|p| {
                    isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false)
                })
                && sub(z_at, 1).is_some_and(|p| reader.byte(p).ok() == Some(0))
            {
                reader.p = at_off(z_at, 2, "end point context")?;
                reader.ptr(None)?;
                reader.expect_zeros(12, "end point 12 zero")?;
                if reader.eq(reader.p, &[0xff, 0xff, 0xff, 0xff]) {
                    reader.skip(4); // an i32 -1 before the point (1 part)
                }
                let pt = f64s(reader, 3)?;
                let fr = reader.f64()?;
                if !(0.0..=1.0).contains(&fr) {
                    return Err(bad("end point fraction"));
                }
                reader.expect_bytes(&[0, 0], "end point u16 0")?;
                return Ok(Some(V::List(vec![V::from(entry.clone()), pt])));
            }
        }
    }
    if let Some(block) = at.checked_add(zeros_).filter(|&block| {
        me == "moEndPointRef_w"
            && zeros_ >= 2
            && reader.eq(block, &[1, 0, 0, 0, 0, 0, 0, 0])
            && off(block, 12).is_some_and(|p| reader.zeros(p, 12))
            && off(block, END_POINT_RUN_AT).is_some_and(|p| three_sentinel_head_at(reader, p))
    }) {
        // The edge's handle block in place of a context chain; i32 `-1` can follow its twelve zero
        // bytes.
        reader.p = at_off(block, 8, "end point id")?;
        let id = reader.u32()?;
        reader.p = at_off(block, END_POINT_RUN_AT + 16, "end point ver")?;
        let version = reader.u32()?;
        reader.skip(12);
        if reader.ffs(reader.p, 4) {
            reader.skip(4);
        }
        let pt = f64s(reader, 3)?;
        let fr = reader.f64()?;
        if !(0.0..=1.0).contains(&fr) {
            return Err(bad("end point fraction"));
        }
        reader.expect_zeros(4, "end point u32 0")?;
        return Ok(Some(V::List(vec![
            V::from(entry.clone()),
            pt,
            V::from(fr),
            V::from(id),
            V::from(version),
        ])));
    }
    if me == "moEndPointRef_w" && zeros_ >= 2 {
        if let Some((id_at, point_at)) = at
            .checked_add(zeros_)
            .and_then(|block| end_point_two_sentinels(reader, block))
        {
            let id = reader.pu32(id_at)?;
            reader.p = point_at;
            let pt = f64s(reader, 3)?;
            let fr = reader.f64()?;
            reader.expect_zeros(4, "end point u32 0")?;
            return Ok(Some(V::List(vec![
                V::from(entry.clone()),
                pt,
                V::from(fr),
                V::from(id),
            ])));
        }
    }
    if reader.st.sk.byref()
        && reader.zeros(at, 62)
        && off(at, 62).is_some_and(|p| reader.eq(p, &[1, 0]))
        && off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345))
    {
        reader.skip(58);
        let kind = cseh_tail(reader, false)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), kind])));
    }
    if reader.zeros(at, 64)
        && (off(at, 64).is_some_and(|p| iscomp(reader, p).unwrap_or(false))
            || off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345))
            || (off(at, 66 + 32).is_some_and(|p| reader.zeros(p, 4))
                && off(at, 66 + 36).is_some_and(|p| isver(reader, p)))
            || (off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345[..8]))
                && off(at, 66 + 32).is_some_and(|p| handle_version(reader, p)))
            || (off(at, 66 + 20).is_some_and(|p| reader.eq(p, &M12345[..8]))
                && off(at, 66 + 28).is_some_and(|p| reader.zeros(p, 4))
                && off(at, 66 + 32).is_some_and(|p| reader.zeros(p, HANDLE_ZERO_VERSION_TAIL))
                && off(at, 66 + 32 + HANDLE_ZERO_VERSION_TAIL)
                    .is_some_and(|p| !reader.zeros(p, 4)))
            || (eclass == Some("moCompEdge_c")
                && off(at, 66).is_some_and(|p| named_zero_version_block(reader, p)))
            || (eclass == Some("moCompEdge_c")
                && off(at, 66).is_some_and(|p| named_words_block(reader, p))))
    {
        reader.skip(58);
        let kind = cseh_tail(reader, false)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), kind])));
    }
    // Before 10000 the handle block of a component with a name stands four bytes nearer.
    if before_named_string(reader)
        && reader.zeros(at, 64)
        && ((off(at, SHORT_BLOCK_PAIR_AT).is_some_and(|p| reader.eq(p, &M12345[..8]))
            && (off(at, SHORT_BLOCK_VERSION_AT).is_some_and(|p| isver(reader, p))
                || (eclass == Some("moCompEdge_c")
                    && off(at, SHORT_BLOCK_PAIR_AT - named_handle::FIRST_SENTINEL)
                        .is_some_and(|p| named_zero_version_block(reader, p)))))
            || (eclass == Some("moCompEdge_c")
                && off(at, SHORT_BLOCK_PAIR_AT - two_word::FIRST_WORD)
                    .is_some_and(|p| named_words_block(reader, p))))
    {
        reader.skip(SHORT_BLOCK_SKIP);
        let kind = cseh_tail(reader, false)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), kind])));
    }
    if before_named_string(reader)
        && eclass == Some("moCompEdge_c")
        && reader.zeros(at, edge_lead_narrow::LEN)
        && off(at, edge_lead_narrow::LEN)
            .is_some_and(|p| isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        // Before 10000 the second context component of an edge follows the narrow edge context
        // lead.
        reader.skip(SHORT_BLOCK_SKIP);
        let kind = cseh_tail(reader, false)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), kind])));
    }
    Ok(None)
}

fn sketchextref_vertex(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    eclass: Option<&str>,
    in_extent: bool,
) -> Res<Option<V>> {
    let context_lead = if eclass != Some("moCompVertex_c") {
        None
    } else if reader.zeros(at, 4)
        && off(at, 4)
            .is_some_and(|p| isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        Some(4)
    } else if before_named_string(reader) && isclass(reader, at, &["moContextChainComponent_c"])? {
        // Before 10000 the context component follows the vertex's reference at once.
        Some(0)
    } else {
        None
    };
    if let Some(lead) = context_lead {
        reader.skip(lead);
        let context = reader.ptr(None)?;
        // A form B component ends with its handle block's version; zero bytes and the name
        // follow, and no backed-up point.
        if let Some(tail) = reader.p.checked_sub(name_tail::ZEROS).filter(|&tail| {
            context
                .value()
                .is_some_and(|value| value.get("form").as_str() == Some("B"))
                && isver(reader, tail)
                && reader.zeros(reader.p, name_tail::LEN - name_tail::ZEROS)
                && off(tail, name_tail::LEN).is_some_and(|p| reader.eq(p, &STRING_MARKER))
        }) {
            reader.p = at_off(tail, name_tail::LEN, "vertex name tail")?;
            let nm = V::Str(reader.cstring()?);
            return Ok(Some(V::List(vec![V::from(entry.clone()), V::None, nm])));
        }
        if reader.zeros(reader.p, 14) && off(reader.p, 14).is_some_and(|p| objat(reader, p)) {
            reader.skip(14);
        } else {
            let mut x_value = zeros12_then(&[0xff; 4]);
            x_value.extend_from_slice(&[0, 0]);
            reader.expect_bytes(&x_value, "vertex context tail")?;
        }
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), V::from(bk), nm])));
    }
    // `blk = r.b[q+6:q+64]`: its offsets below are `blk + i`.
    let vertex_block = vertex_handle_len(reader, at).filter(|_| eclass == Some("moCompVertex_c"));
    if let Some(len) = vertex_block {
        reader.skip(len);
        let nm = if reader.eq(reader.p, &STRING_MARKER) {
            V::Str(reader.cstring()?)
        } else {
            V::None
        };
        return Ok(Some(V::List(vec![V::from(entry.clone()), V::None, nm])));
    }
    // A vertex or face with a name writes its handle block without the trailing zero bytes, so that
    // the name follows it at once; before 10000 the block stands four bytes nearer.
    let block = at
        .checked_add(NAMED_VERTEX_LEAD)
        .and_then(|p| {
            p.checked_sub(if before_named_string(reader) {
                NAMED_VERTEX_NEAR
            } else {
                0
            })
        })
        .ok_or_else(|| bad("named vertex block"))?;
    let name_at = block
        .checked_add(named_block_len(reader))
        .ok_or_else(|| bad("named vertex name"))?;
    let sentinels = || {
        // Below `swVersion` 9000 the block lacks the four bytes the later form leads with.
        let (sentinels, pair, reserved, reserved_word, version, tail) = if before_handle_gap(reader)
        {
            let lead = NAMED_HANDLE_EARLY_LEAD;
            (
                lead + named_handle_9000::SENTINELS,
                &named_handle_9000::SENTINELS_VALUE[..],
                lead + named_handle_9000::RESERVED,
                named_handle_9000::RESERVED_VALUE,
                lead + named_handle_9000::VERSION,
                lead + named_handle_9000::TAIL,
            )
        } else {
            (
                named_handle::FIRST_SENTINEL,
                &M12345[..8],
                named_handle::RESERVED,
                named_handle::RESERVED_VALUE,
                named_handle::VERSION,
                named_handle::TAIL,
            )
        };
        // A tail that starts past the name, or an offset that does not fit, is not this block.
        let Some(tail_at) = block.checked_add(tail) else {
            return false;
        };
        let Some(zero_tail) = name_at.checked_sub(tail_at) else {
            return false;
        };
        let Some(sentinels_at) = block.checked_add(sentinels) else {
            return false;
        };
        let Some(reserved_at) = block.checked_add(reserved) else {
            return false;
        };
        let Some(version_at) = block.checked_add(version) else {
            return false;
        };
        let Some(ver_zeros) = tail.checked_sub(version) else {
            return false;
        };
        reader.eq(sentinels_at, pair)
            && reader
                .pu32(reserved_at)
                .is_ok_and(|word| word == reserved_word)
            && (reader.zeros(version_at, ver_zeros) || isver(reader, version_at))
            && reader.zeros(tail_at, zero_tail)
            && reader.eq(name_at, &STRING_MARKER)
    };
    let named_len = if sentinels() {
        Some(sub_at(name_at, block, "named len")?)
    } else {
        named_words_block(reader, block).then_some(named_block_len(reader))
    };
    if let Some(len) = named_len.filter(|_| {
        (eclass == Some("moCompVertex_c") || (in_extent && eclass == Some("moCompFace_c")))
            && reader.zeros(at, NAMED_VERTEX_LEAD)
    }) {
        reader.p = at_off(block, len, "named block end")?;
        let nm = V::Str(reader.cstring()?);
        return Ok(Some(V::List(vec![V::from(entry.clone()), V::None, nm])));
    }
    if eclass == Some("moCompVertex_c")
        && reader.zeros(at, 6)
        && (off(at, 6 + 20).is_some_and(|p| reader.eq(p, &M12345))
            || (off(at, 6 + 32).is_some_and(|p| reader.zeros(p, 4))
                && off(at, 6 + 36).is_some_and(|p| isver(reader, p))))
    {
        reader.skip(6);
        let at = at_off(reader.p, 40, "vertex block")?;
        let word = reader.pu16(at_off(at, 14, "vertex word")?)?;
        reader.skip(if reader.zeros(at, 14) && tagword(word) {
            54
        } else {
            58
        });
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), V::from(bk), nm])));
    }
    Ok(None)
}

/// Whether the box of a face's handle block starts at `box_at`: four f64, the first `-1`, u32 `0`
/// and two u32, then the next object after no bytes, u16 `0`, or u16 `0` and a third u32.
pub(super) fn face_box_at(reader: &Reader<'_>, box_at: usize) -> bool {
    let object = |delta: usize| off(box_at, delta).is_some_and(|p| objat(reader, p));
    let body = || {
        off(box_at, FACE_BOX_TAIL).is_some_and(|p| {
            matches!(
                reader.back_ref_class(p),
                Some("moSolidRef_w" | "moConstSurfRef_w")
            )
        })
    };
    // An object after those bytes and two more has its tag where the third u32 would stand.
    let third_word = || object(FACE_BOX_TAIL + 4) && !object(FACE_BOX_TAIL + 2);
    reader.pf64(box_at).is_ok_and(|v| v == -1.0)
        && off(box_at, 32).is_some_and(|p| reader.zeros(p, 4))
        && (object(FACE_BOX_TAIL - 2)
            || (off(box_at, FACE_BOX_TAIL - 2).is_some_and(|p| reader.zeros(p, 2))
                && (object(FACE_BOX_TAIL) || body() || third_word())))
}

fn sketchextref_face_and_body(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    eclass: Option<&str>,
    in_extent: bool,
) -> Res<Option<V>> {
    if eclass == Some("moCompFace_c")
        && reader.zeros(at, 4)
        && off(at, 4)
            .is_some_and(|p| isclass(reader, p, &["moContextChainComponent_c"]).unwrap_or(false))
    {
        reader.skip(4);
        let chain = reader.ptr(None)?;
        let mut tail = zeros12_then(&[0xff; 4]);
        tail.extend_from_slice(&[0, 0]);
        if !reader.eq(reader.p, &tail)
            || !reader
                .p
                .checked_add(tail.len())
                .is_some_and(|p| objat(reader, p))
        {
            return Ok(Some(V::List(vec![V::from(entry.clone()), V::from(chain)])));
        }
        reader.skip(tail.len());
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(Some(V::List(vec![
            V::from(entry.clone()),
            V::from(chain),
            V::from(bk),
            nm,
        ])));
    }
    if eclass == Some("moCompFace_c") {
        let boxed = |box_at: usize| face_box_at(reader, box_at);
        let reach = at_off(at, FACE_HANDLE_REACH, "face handle reach")?;
        let three = reader
            .find(&M12345, at, reach)
            .filter(|&run| {
                three_sentinel_head_at(reader, run) && off(run, FACE_BOX_LEAD).is_some_and(boxed)
            })
            .and_then(|run| run.checked_add(FACE_BOX_LEAD));
        let two = || {
            reader
                .find(&M12345[..8], at, reach)
                .filter(|&run| {
                    !off(run, 8).is_some_and(|p| reader.eq(p, &M12345[..4]))
                        && off(run, 8).is_some_and(|p| reader.zeros(p, 4))
                        && off(run, 16).is_some_and(|p| reader.zeros(p, FACE_TWO_RUN_ZEROS))
                        && off(run, FACE_TWO_RUN_BOX_LEAD).is_some_and(boxed)
                })
                .and_then(|run| run.checked_add(FACE_TWO_RUN_BOX_LEAD))
        };
        let words = || {
            // Three u32 in place of the -12345 run.
            (at..reach)
                .find(|&run| {
                    off(run, 12).is_some_and(|p| reader.zeros(p, 4))
                        && off(run, 16).is_some_and(|p| isver(reader, p))
                        && off(run, 20).is_some_and(|p| reader.zeros(p, 12))
                        && off(run, FACE_BOX_LEAD).is_some_and(boxed)
                })
                .and_then(|run| run.checked_add(FACE_BOX_LEAD))
        };
        if let Some(box_at) = three.or_else(two).or_else(words) {
            // The face's handle block with its box and no i32 `-1`, then u32
            // `0`, two u32 and u16 `0` (absent before a declaration).
            reader.p = box_at;
            let frame = f64s(reader, 4)?;
            reader.skip(4);
            let mut words = vec![V::from(reader.u32()?), V::from(reader.u32()?)];
            if objat(reader, reader.p) {
            } else if reader.zeros(reader.p, 2)
                && off(reader.p, 2).is_some_and(|p| !objat(reader, p))
                && off(reader.p, 6).is_some_and(|p| objat(reader, p))
            {
                // u16 `0` and a third u32.
                reader.skip(2);
                words.push(V::from(reader.u32()?));
            } else {
                reader.skip(2);
            }
            let words = V::List(words);
            let body = if isclass(reader, reader.p, &["moSolidRef_w"])? {
                let body = reader.ptr(None)?;
                super::super::feature::body_selector(reader)?;
                super::super::endspec::up_to_body_handle(reader)?;
                body
            } else if matches!(
                reader.back_ref_class(reader.p),
                Some("moSolidRef_w" | "moConstSurfRef_w")
            ) {
                // A solid or surface body written earlier: its back-reference and u16 `0`.
                let body = reader.ptr(None)?;
                reader.expect_zeros(2, "face body reference u16 0")?;
                body
            } else {
                Ptr::Null
            };
            return Ok(Some(V::List(vec![
                V::from(entry.clone()),
                frame,
                words,
                V::from(body),
            ])));
        }
    }
    if !in_extent
        && matches!(me, "moSingleFaceRef_w" | "moConstSurfRef_w")
        && matches!(eclass, Some("moCompFace_c" | "moCompSurfaceBody_c"))
    {
        let reach = at_off(at, FACE_HANDLE_REACH, "bare face reach")?;
        let bare = reader
            .find(&M12345, at, reach)
            .filter(|&run| {
                three_sentinel_head_at(reader, run)
                    && off(run, FACE_BOX_LEAD).is_some_and(|p| !reader.zeros(p, 4))
            })
            .and_then(|run| {
                run.checked_add(FACE_BOX_LEAD + 4)
                    .and_then(|p| object_after_zeros(reader, p, FACE_BARE_TAIL_ZEROS))
                    .map(|next| (run, next))
            });
        if let Some((run, next)) = bare {
            // The face's handle block (of a face or a surface body) with an identifier in place
            // of the box, then zero bytes up to the next object.
            let word_len = sub_at(run, at, "bare face words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = at_off(run, FACE_BOX_LEAD, "bare face id")?;
            let id = reader.u32()?;
            reader.p = next;
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("words", V::Bytes(words)),
                ("id", V::from(id)),
            ])));
        }
    }
    if eclass == Some("moCompFace_c")
        && off(at, FACE_ENTITY_BLOCK - 6)
            .is_some_and(|p| reader.eq(p, &[0xff, 0xff, 0xff, 0xff, 0, 0]))
        && off(at, FACE_ENTITY_BLOCK).is_some_and(|p| objat(reader, p))
    {
        reader.skip(FACE_ENTITY_BLOCK);
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), V::from(bk), nm])));
    }
    // The block can follow zero bytes, the version and eight or twelve zero bytes.
    let block_at = (0..=SUPPORT_VERSION_LEAD)
        .flat_map(|k| [(k, SUPPORT_VERSION_ZEROS), (k, BODY_BLOCK_VERSION_ZEROS)])
        .find(|&(k, z)| {
            reader.zeros(at, k)
                && off(at, k).is_some_and(|p| isver(reader, p))
                && at
                    .checked_add(k)
                    .and_then(|p| p.checked_add(4))
                    .is_some_and(|p| reader.zeros(p, z))
                && at
                    .checked_add(k)
                    .and_then(|p| p.checked_add(4)?.checked_add(z))
                    .is_some_and(|p| body_handle_block(reader, p).is_some())
        })
        .and_then(|(k, z)| at.checked_add(k)?.checked_add(4)?.checked_add(z))
        .unwrap_or(at);
    let block = body_handle_block(reader, block_at).and_then(|second| {
        let word_end = second.checked_add(BODY_HANDLE_RUN_LEAD + BODY_HANDLE_WORD_LEAD + 4)?;
        [BODY_HANDLE_TAIL_ZEROS, BODY_HANDLE_SHORT_TAIL_ZEROS]
            .into_iter()
            .find(|&z| {
                eclass == Some("moCompSurfaceBody_c")
                    && reader.zeros(word_end, z)
                    && off(word_end, z)
                        .is_some_and(|p| objat(reader, p) || reader.eq(p, &[0xff, 0xff]))
            })
            .map(|z| (second, z))
    });
    if let Some((second, tail_zeros)) = block {
        reader.p = block_at;
        let n = reader.u32()?;
        let mut ids = Vec::new();
        for _ in 0..n {
            ids.push(V::from(reader.u32()?));
        }
        reader.p = second;
        let id = reader.u32()?;
        reader.p = at_off(
            second,
            BODY_HANDLE_RUN_LEAD + BODY_HANDLE_WORD_LEAD,
            "surface body word",
        )?;
        let word = reader.u32()?;
        reader.skip(tail_zeros);
        return Ok(Some(V::map([
            ("entry", V::from(entry.clone())),
            ("ids", V::List(ids)),
            ("id", V::from(id)),
            ("word", V::from(word)),
        ])));
    }
    Ok(None)
}

fn sketchextref_tail(
    reader: &mut Reader<'_>,
    entry: &Ptr,
    at: usize,
    me: &str,
    eclass: Option<&str>,
) -> Res<Option<V>> {
    if matches!(eclass, Some("moCompRefAxis_c" | "moCompRefPoint_c"))
        && !reader.st.mate
        && objat(reader, reader.p)
        && !isclass(reader, reader.p, NEXT_REFERENCES)?
    {
        let bk = reader.ptr(None)?;
        let nm = entname(reader)?;
        return Ok(Some(V::List(vec![V::from(entry.clone()), V::from(bk), nm])));
    }
    if matches!(me, "moLoftSynchRef_c" | "moGeneralCurveRef_w")
        && eclass == Some("moCompEntGroup_c")
    {
        // The handle block stands before the next object.
        let group_reach = at_off(reader.p, GROUP_POINT_REACH, "group point reach")?;
        let reach = (reader.p..group_reach)
            .find(|&q| objat(reader, q))
            .unwrap_or(group_reach);
        if let Some(run) = reader.find(&M12345, reader.p, reach) {
            let start = reader.p;
            // The group's handle block (three i32 `-12345`, u32 `0` and the version), then its
            // point form.
            reader.p = at_off(run, GROUP_POINT_AFTER_RUN, "group point after run")?;
            if let Some(end) = [0_usize, 4].into_iter().find_map(|lead| {
                reader
                    .p
                    .checked_add(lead)
                    .and_then(|p| group_curve_end(reader, p))
            }) {
                // The curve's tail: zero bytes, f64 `1`, a flag byte, two i32 `-1` and zero bytes,
                // then i32 `-1`, u16 `0`, its parameter range and two f64 `-1`, and zero bytes up
                // to the next object.
                let word_len = sub_at(run, start, "group curve words")?;
                let words_before = reader.slice(start, word_len).to_vec();
                let range_at = end.range;
                reader.p = range_at;
                let range = f64s(reader, 2)?;
                reader.p = end.next;
                return Ok(Some(V::map([
                    ("entry", V::from(entry.clone())),
                    ("words", V::Bytes(words_before)),
                    ("range", range),
                ])));
            }
            if let Some((point_at, words, end)) = comp_profile_point_end(reader) {
                let word_len = sub_at(run, start, "group point words")?;
                let words_before = reader.slice(start, word_len).to_vec();
                reader.p = point_at;
                let point_bytes = sub_at(words, point_at, "group point len")?;
                let point = f64s(reader, point_bytes / 8)?;
                reader.p = at_off(words, 4, "group point word")?;
                let word = reader.u32()?;
                reader.p = end;
                return Ok(Some(V::map([
                    ("entry", V::from(entry.clone())),
                    ("words", V::Bytes(words_before)),
                    ("point", point),
                    ("word", V::from(word)),
                ])));
            }
            reader.p = start;
        }
    }
    if me == "moGeneralCurveRef_w"
        && reader.byte(reader.p).is_ok_and(|b| b <= 1)
        && off(reader.p, 1).is_some_and(|p| reader.ffs(p, 8))
        && off(reader.p, 9).is_some_and(|p| reader.zeros(p, CURVE_FLAG_TAIL_ZEROS))
        && off(reader.p, 9 + CURVE_FLAG_TAIL_ZEROS).is_some_and(|p| objat(reader, p))
    {
        // The curve's flag byte, two i32 `-1` and six zero bytes.
        let flag = reader.u8()?;
        reader.skip(8 + CURVE_FLAG_TAIL_ZEROS);
        return Ok(Some(V::map([
            ("entry", V::from(entry.clone())),
            ("flag", V::from(flag)),
        ])));
    }
    if me == "moPointRef_w"
        && eclass == Some("moCompSketchEntHandle_c")
        && !objat(reader, reader.p)
        && off(reader.p, 24).is_some_and(|p| objat(reader, p))
        && (0..3).all(|i| {
            8_usize
                .checked_mul(i)
                .and_then(|d| reader.p.checked_add(d))
                .is_some_and(|p| reader.pf64(p).is_ok_and(f64::is_finite))
        })
    {
        let point = f64s(reader, 3)?;
        return Ok(Some(V::map([
            ("entry", V::from(entry.clone())),
            ("point", point),
        ])));
    }
    if eclass == Some("moCompFace_c") && !reader.st.mate {
        if let Some((box_at, z)) = face_two_handle_box(reader, at) {
            // Words, i32 `-1`, u32 `0`, two i32 `-12345`, u32 `0`, a u32, eight zero bytes,
            // the face's box (four f64), u32 `0`, two u32, zero bytes and the name.
            let word_len = sub_at(box_at, at, "face two handle words")?;
            let words = reader.slice(at, word_len).to_vec();
            reader.p = box_at;
            let bounds = f64s(reader, 4)?;
            reader.skip(4);
            let ids = V::List(vec![V::from(reader.u32()?), V::from(reader.u32()?)]);
            let name = match z {
                Some(z) => {
                    reader.skip(z);
                    V::Str(reader.cstring()?)
                }
                None => V::None,
            };
            return Ok(Some(V::map([
                ("entry", V::from(entry.clone())),
                ("words", V::Bytes(words)),
                ("bounds", bounds),
                ("ids", ids),
                ("name", name),
            ])));
        }
    }
    Ok(None)
}
