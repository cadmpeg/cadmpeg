// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::polyhedron::cross;

use crate::test_support::smbh_header_fixture::smbh_header_prefix;
use crate::test_support::smbh_records::{
    insert_before_history, point_at_added_record, solved_records, token_offsets, BODY_ATTRIBUTE,
    BODY_TRANSFORM, COEDGE_ATTRIBUTE, FACE_ATTRIBUTE,
};
use crate::test_support::tokens_fixture::{
    push_u8_string, t_attribute_base, t_dbl, t_end, t_ident, t_long, t_pos, t_ref, t_subident,
    t_vec,
};

/// Assemble the active slice: header prefix + records + `delta_state` boundary.
/// `RecordTable` indices are the order below, starting at 0 (`asmheader`).
pub(crate) fn synthetic_geometry_smbh() -> Vec<u8> {
    synthetic_geometry_smbh_with_points([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
}

/// The geometry of [`synthetic_geometry_smbh`] with the three vertex points
/// (records 16, 17, 18) at `points`, in cm. The face's plane is the plane of
/// the points: its root is the first point, its UV reference direction runs
/// to the second, and its normal follows the loop's order.
pub(crate) fn synthetic_geometry_smbh_with_points(points: [[f64; 3]; 3]) -> Vec<u8> {
    let [first, second, third] = points;
    let to_second = difference(second, first);
    let normal = unit(cross(to_second, difference(third, first)));
    let reference = unit(to_second);
    let mut r = Vec::new();

    t_ident(&mut r, "asmheader");
    push_u8_string(&mut r, "231.6.3.65535");
    t_end(&mut r);

    t_ident(&mut r, "body");
    t_ref(&mut r, -1);
    t_long(&mut r, 42);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_end(&mut r);

    t_ident(&mut r, "region");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 3);
    t_ref(&mut r, 1);
    t_end(&mut r);

    t_ident(&mut r, "shell");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 4);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_end(&mut r);

    t_ident(&mut r, "face");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 5);
    t_ref(&mut r, 3);
    t_ref(&mut r, -1);
    t_ref(&mut r, 6);
    r.push(0x0b);
    r.push(0x0b);
    t_end(&mut r);

    t_ident(&mut r, "loop");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 7);
    t_ref(&mut r, 4);
    t_end(&mut r);

    t_subident(&mut r, "plane");
    t_ident(&mut r, "surface");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_pos(&mut r, first);
    t_vec(&mut r, normal);
    t_vec(&mut r, reference);
    r.push(0x0b);
    t_end(&mut r);

    let coedges = [(7i64, 8, 9, 10), (8, 9, 7, 11), (9, 7, 8, 12)];
    for (_id, next, prev, edge) in coedges {
        t_ident(&mut r, "coedge");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, next);
        t_ref(&mut r, prev);
        t_ref(&mut r, -1);
        t_ref(&mut r, edge);
        r.push(0x0b);
        t_ref(&mut r, 5);
        t_long(&mut r, 0);
        t_ref(&mut r, -1);
        t_end(&mut r);
    }

    let edges = [(10i64, 13, 14), (11, 14, 15), (12, 15, 13)];
    for (_id, start, end) in edges {
        t_ident(&mut r, "edge");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, start);
        t_dbl(&mut r, 0.0);
        t_ref(&mut r, end);
        t_dbl(&mut r, 1.0);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        r.push(0x0b);
        push_u8_string(&mut r, "unknown");
        t_end(&mut r);
    }

    let verts = [(13i64, 10, 0, 16), (14, 10, 1, 17), (15, 12, 0, 18)];
    for (_id, edge, index_flag, point) in verts {
        t_ident(&mut r, "vertex");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, edge);
        t_long(&mut r, index_flag);
        t_ref(&mut r, point);
        t_end(&mut r);
    }

    for p in points {
        t_ident(&mut r, "point");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_pos(&mut r, p);
        t_end(&mut r);
    }

    t_ident(&mut r, "delta_state");

    let mut out = smbh_header_prefix();
    out.extend_from_slice(&r);
    out
}

pub(crate) fn replace_generated_record_head(bytes: &mut Vec<u8>, from: &str, to: &str) {
    let mut needle = vec![
        0x0d,
        u8::try_from(from.len()).expect("fixture value fits u8"),
    ];
    needle.extend_from_slice(from.as_bytes());
    let mut replacement = vec![0x0d, u8::try_from(to.len()).expect("fixture value fits u8")];
    replacement.extend_from_slice(to.as_bytes());
    let offsets = bytes
        .windows(needle.len())
        .enumerate()
        .filter_map(|(offset, window)| (window == needle).then_some(offset))
        .collect::<Vec<_>>();
    for offset in offsets.into_iter().rev() {
        bytes.splice(offset..offset + needle.len(), replacement.iter().copied());
    }
}

pub(crate) fn append_generated_record_tail(bytes: &mut Vec<u8>, head: &str, tail: &[u8]) {
    let record_start = bytes
        .windows(b"\x0d\x09asmheader".len())
        .position(|window| window == b"\x0d\x09asmheader")
        .expect("generated ASM record table");
    let offsets = cadmpeg_asm::test_support::sab::frame(
        bytes,
        record_start,
        bytes.len(),
        cadmpeg_asm::kernel_header::RefWidth::Eight,
    )
    .expect("generated ASM records must frame")
    .into_iter()
    .filter(|record| record.head() == head)
    .map(|record| record.offset + record.len - 1)
    .collect::<Vec<_>>();
    for offset in offsets.into_iter().rev() {
        bytes.splice(offset..offset, tail.iter().copied());
    }
}

pub(crate) fn synthetic_geometry_with_history_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_smbh();
    let name_tag = bytes
        .windows(b"\x0d\x0bdelta_state".len())
        .position(|window| window == b"\x0d\x0bdelta_state")
        .unwrap();
    let mut preamble = Vec::new();
    for name in ["Begin", "of", "ASM", "History"] {
        t_subident(&mut preamble, name);
    }
    t_ident(&mut preamble, "Data");
    t_ident(&mut preamble, "history_stream");
    for value in [2, 2, 0, 99] {
        t_long(&mut preamble, value);
    }
    for reference in [-1, 0, 1, -1] {
        t_ref(&mut preamble, reference);
    }
    t_end(&mut preamble);
    bytes.splice(name_tag..name_tag, preamble);

    let first_name_end = bytes
        .windows(b"delta_state".len())
        .position(|window| window == b"delta_state")
        .unwrap()
        + b"delta_state".len();
    let mut tail = Vec::new();
    for value in [2, 1, 0] {
        t_long(&mut tail, value);
    }
    for reference in [-1, 1, 0, -1, 0] {
        t_ref(&mut tail, reference);
    }
    tail.push(0x0b);
    t_long(&mut tail, 1);
    t_ref(&mut tail, 0);
    t_long(&mut tail, 2);
    t_long(&mut tail, 1);
    t_ref(&mut tail, 1830);
    t_ref(&mut tail, 1);
    t_long(&mut tail, 1);
    t_ref(&mut tail, -1);
    t_ref(&mut tail, 8);
    t_long(&mut tail, 0);
    t_long(&mut tail, 0);
    t_end(&mut tail);
    t_ident(&mut tail, "history_payload");
    t_long(&mut tail, 37);
    t_ref(&mut tail, 1830);
    t_ref(&mut tail, -1);
    t_end(&mut tail);
    t_ident(&mut tail, "delta_state");
    for value in [3, 1, 0] {
        t_long(&mut tail, value);
    }
    for reference in [0, -1, 1, -1, 0] {
        t_ref(&mut tail, reference);
    }
    tail.push(0x0b);
    t_end(&mut tail);
    bytes.splice(first_name_end.., tail);
    bytes
}

pub(crate) fn synthetic_geometry_with_insert_history_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_smbh();
    for node in 0..=1 {
        if node != 0 {
            t_ident(&mut bytes, "delta_state");
        }
        for value in [2 - node, 1, 0] {
            t_long(&mut bytes, value);
        }
        for reference in [
            if node == 0 { -1 } else { 0 },
            if node == 0 { 1 } else { -1 },
            node,
            -1,
            0,
        ] {
            t_ref(&mut bytes, reference);
        }
        bytes.push(0x0b);
        if node == 0 {
            t_long(&mut bytes, 1);
            t_ref(&mut bytes, 0);
            t_long(&mut bytes, 2);
            for slot in 1..19 {
                t_long(&mut bytes, 1);
                t_ref(&mut bytes, -1);
                t_ref(&mut bytes, slot);
            }
            t_long(&mut bytes, 0);
        }
        t_long(&mut bytes, 0);
        t_end(&mut bytes);
        t_ident(&mut bytes, "End-of-ASM-History-Section");
        t_end(&mut bytes);
    }
    bytes
}

/// [`synthetic_geometry_smbh`] with `records` added from record 19 and the
/// reference at `slot` pointed at the first of them.
pub(super) fn synthetic_geometry_with_added_records(
    slot: (usize, usize),
    records: Vec<u8>,
) -> Vec<u8> {
    let mut bytes = synthetic_geometry_smbh();
    point_at_added_record(&mut bytes, slot);
    insert_before_history(&mut bytes, records);
    bytes
}

/// An `rgb_color` attribute of record `owner`, chained between the records
/// `previous` and `next`.
fn push_rgb_color(bytes: &mut Vec<u8>, next: i64, previous: i64, owner: i64, channels: [f64; 4]) {
    t_subident(bytes, "rgb_color");
    t_subident(bytes, "st");
    t_ident(bytes, "attrib");
    t_attribute_base(bytes, next, previous, owner);
    for channel in channels {
        t_dbl(bytes, channel);
    }
    t_end(bytes);
}

pub(crate) fn synthetic_geometry_with_transform_smbh() -> Vec<u8> {
    let mut transform = Vec::new();
    t_ident(&mut transform, "transform");
    for vector in [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 2.0, 3.0],
    ] {
        t_vec(&mut transform, vector);
    }
    t_dbl(&mut transform, 1.0);
    transform.extend_from_slice(&[0x0b, 0x0b, 0x0b]);
    t_end(&mut transform);
    synthetic_geometry_with_added_records(BODY_TRANSFORM, transform)
}

pub(crate) fn synthetic_geometry_with_body_color_smbh() -> Vec<u8> {
    let mut attribute = Vec::new();
    push_rgb_color(&mut attribute, -1, -1, 1, [0.1, 0.2, 0.3, 1.0]);
    synthetic_geometry_with_added_records(BODY_ATTRIBUTE, attribute)
}

pub(crate) fn synthetic_geometry_with_body_truecolor_chain_smbh() -> Vec<u8> {
    let mut attributes = Vec::new();
    t_subident(&mut attributes, "truecolor");
    t_subident(&mut attributes, "adesk");
    t_ident(&mut attributes, "attrib");
    t_attribute_base(&mut attributes, 20, -1, 1);
    attributes.push(0x17);
    attributes.extend_from_slice(&i64::from(0xc2_20_40_60_u32).to_le_bytes());
    t_end(&mut attributes);

    push_rgb_color(&mut attributes, -1, 19, 1, [0.8, 0.7, 0.6, 1.0]);
    synthetic_geometry_with_added_records(BODY_ATTRIBUTE, attributes)
}

pub(crate) fn synthetic_geometry_with_body_decimal_color_chain_smbh(decimal: &str) -> Vec<u8> {
    let mut attributes = Vec::new();
    t_subident(&mut attributes, "entatt_color");
    t_subident(&mut attributes, "bt");
    t_ident(&mut attributes, "attrib");
    t_attribute_base(&mut attributes, 20, -1, 1);
    push_u8_string(&mut attributes, decimal);
    t_end(&mut attributes);

    push_rgb_color(&mut attributes, -1, 19, 1, [0.8, 0.7, 0.6, 1.0]);
    synthetic_geometry_with_added_records(BODY_ATTRIBUTE, attributes)
}

pub(crate) fn synthetic_geometry_with_face_color_smbh() -> Vec<u8> {
    let mut attribute = Vec::new();
    push_rgb_color(&mut attribute, -1, -1, 4, [0.15, 0.25, 0.35, 1.0]);
    synthetic_geometry_with_added_records(FACE_ATTRIBUTE, attribute)
}

/// The generated geometry whose face carries the material GUID `guid`.
pub(crate) fn synthetic_geometry_with_face_material_smbh(guid: &str) -> Vec<u8> {
    let mut attribute = Vec::new();
    t_subident(&mut attribute, "ATTRIB_CUSTOM");
    t_ident(&mut attribute, "attrib");
    t_attribute_base(&mut attribute, -1, -1, 4);
    push_u8_string(&mut attribute, "NEUTRON_Material_attrib_def");
    t_long(&mut attribute, 1);
    push_u8_string(&mut attribute, guid);
    t_end(&mut attribute);
    synthetic_geometry_with_added_records(FACE_ATTRIBUTE, attribute)
}

pub(crate) fn synthetic_geometry_with_mesh_surface_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_smbh();
    let records = solved_records(&bytes);
    let plane = records
        .iter()
        .find(|record| record.head() == "plane")
        .expect("generated plane surface");
    let mut sentinel = Vec::new();
    t_ident(&mut sentinel, "mesh_surface");
    t_end(&mut sentinel);
    bytes.splice(plane.offset..plane.offset + plane.len, sentinel);
    bytes
}

pub(crate) fn synthetic_geometry_with_attribute_smbh() -> Vec<u8> {
    synthetic_geometry_with_attribute_at(1)
}

pub(crate) fn synthetic_geometry_with_face_attribute_smbh() -> Vec<u8> {
    synthetic_geometry_with_attribute_at(4)
}

fn synthetic_geometry_with_attribute_at(owner_record_index: usize) -> Vec<u8> {
    let mut attribute = Vec::new();
    t_subident(&mut attribute, "ATTRIB_CUSTOM");
    t_ident(&mut attribute, "attrib");
    t_ref(&mut attribute, 20);
    push_u8_string(&mut attribute, "generic_tag_attrib_def");
    for value in [3, 3, -1] {
        t_long(&mut attribute, value);
    }
    push_u8_string(&mut attribute, "generic_tag_attrib_def ");
    t_long(&mut attribute, 3);
    if owner_record_index == 4 {
        for (selector, token, references) in [
            (1, "8", &[301, -314, 411][..]),
            (2, "-1", &[511][..]),
            (3, "42", &[][..]),
        ] {
            t_long(&mut attribute, selector);
            push_u8_string(&mut attribute, token);
            t_long(&mut attribute, 0);
            t_long(
                &mut attribute,
                i64::try_from(references.len()).expect("fixture value fits i64"),
            );
            for reference in references {
                t_long(&mut attribute, *reference);
            }
            t_long(&mut attribute, 0);
        }
    } else {
        for (kind, id, reference) in [(3, "311", 6), (4, "900", 42), (3, "322", 7)] {
            t_long(&mut attribute, kind);
            push_u8_string(&mut attribute, id);
            for value in [reference, 0, 0] {
                t_long(&mut attribute, value);
            }
        }
    }
    t_end(&mut attribute);
    t_subident(&mut attribute, "ATTRIB_CUSTOM");
    t_ident(&mut attribute, "attrib");
    t_ref(&mut attribute, -1);
    push_u8_string(&mut attribute, "Timestamp_attrib_def");
    t_long(&mut attribute, 1);
    t_dbl(&mut attribute, 1_579_392_000_000_007.0);
    t_end(&mut attribute);
    synthetic_geometry_with_added_records((owner_record_index, 0), attribute)
}

/// One `sketch_attrib_def` payload form: the form selector the third header
/// integer carries and the members that follow it.
pub(crate) enum SketchLinkForm<'a> {
    /// Form `3`: the members as one tagged ASCII field.
    Tagged(&'a str),
    /// Form `2` or `0`: the members as integers.
    Integers(i64, &'a [i64]),
}

pub(crate) fn synthetic_geometry_with_sketch_link_smbh(form: SketchLinkForm<'_>) -> Vec<u8> {
    let mut attribute = Vec::new();
    t_subident(&mut attribute, "ATTRIB_CUSTOM");
    t_ident(&mut attribute, "attrib");
    t_ref(&mut attribute, -1);
    push_u8_string(&mut attribute, "sketch_attrib_def");
    let (selector, members) = match form {
        SketchLinkForm::Tagged(_) => (3, &[][..]),
        SketchLinkForm::Integers(selector, members) => (selector, members),
    };
    for value in [1, 1, selector] {
        t_long(&mut attribute, value);
    }
    match form {
        SketchLinkForm::Tagged(tuple) => push_u8_string(&mut attribute, tuple),
        SketchLinkForm::Integers(..) => {
            for value in members {
                t_long(&mut attribute, *value);
            }
        }
    }
    t_end(&mut attribute);
    synthetic_geometry_with_added_records(COEDGE_ATTRIBUTE, attribute)
}

/// Append one wire with its edge from `z` = `height`, numbered from its
/// coedge record; the wire record precedes the coedge and belongs to shell 3.
fn push_wire_edge(records: &mut Vec<u8>, coedge: i64, height: f64) {
    t_ident(records, "wire");
    t_ref(records, -1);
    t_long(records, -1);
    for reference in [-1, -1, coedge, 3, -1] {
        t_ref(records, reference);
    }
    records.push(0x0b);
    t_end(records);

    t_ident(records, "coedge");
    t_ref(records, -1);
    t_long(records, -1);
    for reference in [-1, coedge, coedge, -1, coedge + 1] {
        t_ref(records, reference);
    }
    records.push(0x0b);
    t_ref(records, coedge - 1);
    t_long(records, 0);
    t_ref(records, -1);
    t_end(records);

    t_ident(records, "edge");
    t_ref(records, -1);
    t_long(records, -1);
    t_ref(records, -1);
    t_ref(records, coedge + 2);
    t_dbl(records, 0.0);
    t_ref(records, coedge + 3);
    t_dbl(records, 2.0);
    t_ref(records, coedge);
    t_ref(records, coedge + 6);
    records.push(0x0b);
    push_u8_string(records, "unknown");
    t_end(records);

    for (point, index_flag) in [(coedge + 4, 0), (coedge + 5, 1)] {
        t_ident(records, "vertex");
        t_ref(records, -1);
        t_long(records, -1);
        t_ref(records, -1);
        t_ref(records, coedge + 1);
        t_long(records, index_flag);
        t_ref(records, point);
        t_end(records);
    }
    for position in [[0.0, 0.0, height], [2.0, 0.0, height]] {
        t_ident(records, "point");
        t_ref(records, -1);
        t_long(records, -1);
        t_ref(records, -1);
        t_pos(records, position);
        t_end(records);
    }
    t_subident(records, "straight");
    t_ident(records, "curve");
    t_ref(records, -1);
    t_long(records, -1);
    t_ref(records, -1);
    t_pos(records, [0.0, 0.0, height]);
    t_vec(records, [1.0, 0.0, 0.0]);
    t_end(records);
}

pub(crate) fn synthetic_wire_body_smbh() -> Vec<u8> {
    let mut records = Vec::new();
    t_ident(&mut records, "asmheader");
    push_u8_string(&mut records, "231.6.3.65535");
    t_end(&mut records);

    t_ident(&mut records, "body");
    t_ref(&mut records, -1);
    t_long(&mut records, 1);
    t_ref(&mut records, -1);
    t_ref(&mut records, 2);
    t_ref(&mut records, -1);
    t_ref(&mut records, -1);
    t_end(&mut records);

    t_ident(&mut records, "region");
    for reference in [-1, -1, -1, -1, 3, 1] {
        t_ref(&mut records, reference);
    }
    t_end(&mut records);

    t_ident(&mut records, "shell");
    t_ref(&mut records, -1);
    t_long(&mut records, -1);
    for reference in [-1, -1, -1, -1, 4, 2] {
        t_ref(&mut records, reference);
    }
    t_end(&mut records);

    push_wire_edge(&mut records, 5, 0.0);
    t_ident(&mut records, "delta_state");

    let mut out = smbh_header_prefix();
    out.extend_from_slice(&records);
    out
}

pub(crate) fn synthetic_free_vertex_body_smbh() -> Vec<u8> {
    let mut records = Vec::new();
    t_ident(&mut records, "asmheader");
    push_u8_string(&mut records, "231.6.3.65535");
    t_end(&mut records);

    t_ident(&mut records, "body");
    t_ref(&mut records, -1);
    t_long(&mut records, 1);
    for reference in [-1, 2, 4, -1] {
        t_ref(&mut records, reference);
    }
    t_end(&mut records);

    t_ident(&mut records, "region");
    for reference in [-1, -1, -1, -1, 3, 1] {
        t_ref(&mut records, reference);
    }
    t_end(&mut records);

    t_ident(&mut records, "shell");
    t_ref(&mut records, -1);
    t_long(&mut records, -1);
    for reference in [-1, -1, -1, -1, 4, 2] {
        t_ref(&mut records, reference);
    }
    t_end(&mut records);

    t_ident(&mut records, "wire");
    t_ref(&mut records, -1);
    t_long(&mut records, -1);
    for reference in [-1, -1, -1, 3, 5] {
        t_ref(&mut records, reference);
    }
    records.push(0x0b);
    t_end(&mut records);

    t_ident(&mut records, "vertex");
    t_ref(&mut records, -1);
    t_long(&mut records, -1);
    t_ref(&mut records, -1);
    t_ref(&mut records, 4);
    t_long(&mut records, -1);
    t_ref(&mut records, 6);
    t_end(&mut records);

    t_ident(&mut records, "point");
    t_ref(&mut records, -1);
    t_long(&mut records, -1);
    t_ref(&mut records, -1);
    t_pos(&mut records, [1.0, 2.0, 3.0]);
    t_end(&mut records);
    t_ident(&mut records, "delta_state");

    let mut out = smbh_header_prefix();
    out.extend_from_slice(&records);
    out
}

pub(crate) fn synthetic_mixed_face_wire_body_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_smbh();
    let records = solved_records(&bytes);
    for (record_index, reference_ordinal) in [(1usize, 3usize), (3, 5)] {
        let record = &records[record_index];
        let offsets = token_offsets(&bytes, record, 0x0c);
        let offset = offsets[reference_ordinal];
        bytes[offset + 1..offset + 9].copy_from_slice(&19i64.to_le_bytes());
    }
    let updated = solved_records(&bytes);
    assert_eq!(updated[1].ref_at(4), Some(19));
    assert_eq!(updated[3].ref_at(6), Some(19));

    let mut appended = Vec::new();
    push_wire_edge(&mut appended, 20, 1.0);
    insert_before_history(&mut bytes, appended);
    bytes
}

pub(crate) fn synthetic_geometry_with_degenerate_curve_smbh() -> Vec<u8> {
    let mut bytes = synthetic_geometry_smbh();
    let records = solved_records(&bytes);
    let edge = &records[10];
    let offsets = token_offsets(&bytes, edge, 0x0c);
    bytes[offsets[3] + 1..offsets[3] + 9].copy_from_slice(&13i64.to_le_bytes());
    bytes[offsets[5] + 1..offsets[5] + 9].copy_from_slice(&19i64.to_le_bytes());
    let vertex = &records[14];
    let owner = token_offsets(&bytes, vertex, 0x0c)[2];
    bytes[owner + 1..owner + 9].copy_from_slice(&11i64.to_le_bytes());
    let endpoint = token_offsets(&bytes, vertex, 0x04)[1];
    bytes[endpoint + 1..endpoint + 9].copy_from_slice(&0i64.to_le_bytes());

    let mut curve = Vec::new();
    t_subident(&mut curve, "degenerate_curve");
    t_ident(&mut curve, "curve");
    t_ref(&mut curve, -1);
    t_long(&mut curve, -1);
    t_ref(&mut curve, -1);
    t_pos(&mut curve, [0.0, 0.0, 0.0]);
    curve.extend_from_slice(&[0x0b, 0x0b]);
    t_end(&mut curve);
    insert_before_history(&mut bytes, curve);
    bytes
}

/// Two disjoint one-triangle bodies with the given native body keys. The second
/// triangle lies one centimetre above the first.
pub(crate) fn synthetic_two_body_smbh(keys: [i64; 2]) -> Vec<u8> {
    let mut r = Vec::new();
    t_ident(&mut r, "asmheader");
    push_u8_string(&mut r, "231.6.3.65535");
    t_end(&mut r);
    for (height, (first, key)) in [(1_i64, keys[0]), (19, keys[1])].into_iter().enumerate() {
        let at = |record: i64| first + record - 1;
        let height = f64::from(u32::try_from(height).unwrap());
        t_ident(&mut r, "body");
        t_ref(&mut r, -1);
        t_long(&mut r, key);
        t_ref(&mut r, -1);
        t_ref(&mut r, at(2));
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_end(&mut r);
        t_ident(&mut r, "region");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, at(3));
        t_ref(&mut r, at(1));
        t_end(&mut r);
        t_ident(&mut r, "shell");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, at(4));
        t_ref(&mut r, -1);
        t_ref(&mut r, at(2));
        t_end(&mut r);
        t_ident(&mut r, "face");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, at(5));
        t_ref(&mut r, at(3));
        t_ref(&mut r, -1);
        t_ref(&mut r, at(6));
        r.push(0x0b);
        r.push(0x0b);
        t_end(&mut r);
        t_ident(&mut r, "loop");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, -1);
        t_ref(&mut r, at(7));
        t_ref(&mut r, at(4));
        t_end(&mut r);
        t_subident(&mut r, "plane");
        t_ident(&mut r, "surface");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_pos(&mut r, [0.0, 0.0, height]);
        t_vec(&mut r, [0.0, 0.0, 1.0]);
        t_vec(&mut r, [1.0, 0.0, 0.0]);
        r.push(0x0b);
        t_end(&mut r);
        for (next, prev, edge) in [(8, 9, 10), (9, 7, 11), (7, 8, 12)] {
            t_ident(&mut r, "coedge");
            t_ref(&mut r, -1);
            t_long(&mut r, -1);
            t_ref(&mut r, -1);
            t_ref(&mut r, at(next));
            t_ref(&mut r, at(prev));
            t_ref(&mut r, -1);
            t_ref(&mut r, at(edge));
            r.push(0x0b);
            t_ref(&mut r, at(5));
            t_long(&mut r, 0);
            t_ref(&mut r, -1);
            t_end(&mut r);
        }
        for (start, end) in [(13, 14), (14, 15), (15, 13)] {
            t_ident(&mut r, "edge");
            t_ref(&mut r, -1);
            t_long(&mut r, -1);
            t_ref(&mut r, -1);
            t_ref(&mut r, at(start));
            t_dbl(&mut r, 0.0);
            t_ref(&mut r, at(end));
            t_dbl(&mut r, 1.0);
            t_ref(&mut r, -1);
            t_ref(&mut r, -1);
            r.push(0x0b);
            push_u8_string(&mut r, "unknown");
            t_end(&mut r);
        }
        for (edge, index_flag, point) in [(10, 0, 16), (10, 1, 17), (12, 0, 18)] {
            t_ident(&mut r, "vertex");
            t_ref(&mut r, -1);
            t_long(&mut r, -1);
            t_ref(&mut r, -1);
            t_ref(&mut r, at(edge));
            t_long(&mut r, index_flag);
            t_ref(&mut r, at(point));
            t_end(&mut r);
        }
        for point in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]] {
            t_ident(&mut r, "point");
            t_ref(&mut r, -1);
            t_long(&mut r, -1);
            t_ref(&mut r, -1);
            t_pos(&mut r, [point[0], point[1], height]);
            t_end(&mut r);
        }
    }
    t_ident(&mut r, "delta_state");
    let mut out = smbh_header_prefix();
    out.extend_from_slice(&r);
    out
}

/// Two triangular faces sharing one edge: face 4 rests on a plane (analytic),
/// face 5 on a `spline-surface` (undecoded → unknown-geometry carrier). The
/// shared edge 16 is used by coedge 10 (face 4, forward) and coedge 13 (face 5,
/// reversed), which must decode as mutually-referencing partners.
pub(crate) fn synthetic_mixed_smbh() -> Vec<u8> {
    let mut r = Vec::new();

    t_ident(&mut r, "asmheader");
    push_u8_string(&mut r, "231.6.3.65535");
    t_end(&mut r);

    t_ident(&mut r, "body");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_end(&mut r);

    t_ident(&mut r, "region");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 3);
    t_ref(&mut r, 1);
    t_end(&mut r);

    t_ident(&mut r, "shell");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 4);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_end(&mut r);

    let face = |r: &mut Vec<u8>, next: i64, first_loop: i64, surface: i64| {
        t_ident(r, "face");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, next);
        t_ref(r, first_loop);
        t_ref(r, 3);
        t_ref(r, -1);
        t_ref(r, surface);
        r.push(0x0b);
        r.push(0x0b);
        t_end(r);
    };
    face(&mut r, 5, 6, 8);
    face(&mut r, -1, 7, 9);

    let lp = |r: &mut Vec<u8>, first_coedge: i64, owner_face: i64| {
        t_ident(r, "loop");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, -1);
        t_ref(r, first_coedge);
        t_ref(r, owner_face);
        t_end(r);
    };
    lp(&mut r, 10, 4);
    lp(&mut r, 13, 5);

    t_subident(&mut r, "plane");
    t_ident(&mut r, "surface");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_pos(&mut r, [0.0, 0.0, 0.0]);
    t_vec(&mut r, [0.0, 0.0, 1.0]);
    t_vec(&mut r, [1.0, 0.0, 0.0]);
    r.push(0x0b);
    t_end(&mut r);

    t_subident(&mut r, "spline");
    t_ident(&mut r, "surface");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_dbl(&mut r, 0.0);
    r.push(0x0b);
    t_end(&mut r);

    let ce =
        |r: &mut Vec<u8>, next: i64, prev: i64, partner: i64, edge: i64, rev: bool, owner: i64| {
            t_ident(r, "coedge");
            t_ref(r, -1);
            t_long(r, -1);
            t_ref(r, -1);
            t_ref(r, next);
            t_ref(r, prev);
            t_ref(r, partner);
            t_ref(r, edge);
            r.push(if rev { 0x0a } else { 0x0b });
            t_ref(r, owner);
            t_long(r, 0);
            t_ref(r, -1);
            t_end(r);
        };
    ce(&mut r, 11, 12, 13, 16, false, 6);
    ce(&mut r, 12, 10, -1, 17, false, 6);
    ce(&mut r, 10, 11, -1, 18, false, 6);
    ce(&mut r, 14, 15, 10, 16, true, 7);
    ce(&mut r, 15, 13, -1, 19, false, 7);
    ce(&mut r, 13, 14, -1, 20, false, 7);

    let edge = |r: &mut Vec<u8>, start: i64, end: i64| {
        t_ident(r, "edge");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, start);
        t_dbl(r, 0.0);
        t_ref(r, end);
        t_dbl(r, 1.0);
        t_ref(r, -1);
        t_ref(r, -1);
        r.push(0x0b);
        push_u8_string(r, "unknown");
        t_end(r);
    };
    edge(&mut r, 21, 22);
    edge(&mut r, 22, 23);
    edge(&mut r, 23, 21);
    edge(&mut r, 21, 24);
    edge(&mut r, 24, 22);

    let vert = |r: &mut Vec<u8>, owning_edge: i64, index_flag: i64, point: i64| {
        t_ident(r, "vertex");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, owning_edge);
        t_long(r, index_flag);
        t_ref(r, point);
        t_end(r);
    };
    vert(&mut r, 16, 0, 25);
    vert(&mut r, 16, 1, 26);
    vert(&mut r, 17, 1, 27);
    vert(&mut r, 19, 1, 28);

    for p in [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
    ] {
        t_ident(&mut r, "point");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_pos(&mut r, p);
        t_end(&mut r);
    }

    t_ident(&mut r, "delta_state");

    let mut out = smbh_header_prefix();
    out.extend_from_slice(&r);
    out
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v[0].hypot(v[1]).hypot(v[2]);
    v.map(|component| component / length)
}

/// Point the last record reference of record `index` at record 999, which
/// `smbh` does not hold.
pub(crate) fn dangle_last_reference(smbh: &mut [u8], index: usize) {
    let records = solved_records(smbh);
    let framed = &records[index];
    let record = &mut smbh[framed.offset..framed.offset + framed.len];
    let reference = record.iter().rposition(|byte| *byte == 0x0c).unwrap();
    record[reference + 1..reference + 9].copy_from_slice(&999i64.to_le_bytes());
}

/// [`synthetic_mixed_smbh`] with record 9 replaced by a `spline` surface record
/// of `subtype`, whose subtype body `body` writes.
pub(crate) fn mixed_smbh_with_spline_surface(
    subtype: &str,
    body: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    let mut bytes = synthetic_mixed_smbh();
    let records = solved_records(&bytes);
    let old = &records[9];
    let mut surface = Vec::new();
    t_subident(&mut surface, "spline");
    t_ident(&mut surface, "surface");
    t_ref(&mut surface, -1);
    t_long(&mut surface, -1);
    t_ref(&mut surface, -1);
    surface.push(0x0f);
    t_ident(&mut surface, subtype);
    body(&mut surface);
    surface.push(0x10);
    t_end(&mut surface);
    bytes.splice(old.offset..old.offset + old.len, surface);
    bytes
}
