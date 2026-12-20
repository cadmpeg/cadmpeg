// SPDX-License-Identifier: Apache-2.0

use super::super::PrimaryRecords;
use crate::test_support::{owned_deltas, with_decode_context};

fn header() -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition) node contract";
    let schema = b"SCH_999_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend_from_slice(&250u16.to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes
}

/// A base-schema POINT: `node_id`, four pointers, and `pvec`.
fn point(index: u16, node_id: u32, owner: u16, pvec: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0, 29, 255];
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&node_id.to_be_bytes());
    for pointer in [1, owner, 1, 1] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    for value in pvec {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes
}

/// A base-schema FACE with a real tolerance and a `+` sense.
fn face(index: u16, loop_: u16, surface: u16) -> Vec<u8> {
    let mut bytes = vec![0, 14, 255];
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&7u32.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&1.0e-8_f64.to_be_bytes());
    for pointer in [1, 1, loop_, 1, surface] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    bytes.push(b'+');
    for _ in 0..5 {
        bytes.extend_from_slice(&1u16.to_be_bytes());
    }
    bytes
}

#[test]
fn nodes_expose_their_fields_by_schema_name() {
    let mut bytes = header();
    let point_at = bytes.len();
    bytes.extend(point(3, 99, 12, [0.001, -2.0, 3.5]));
    let face_at = bytes.len();
    bytes.extend(face(0x7fff, 21, 40));
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let nodes: Vec<_> = records.nodes().collect();
        assert_eq!(nodes.len(), 2);

        let point = nodes[0];
        assert_eq!((point.kind(), point.index()), (29, 3));
        assert_eq!(point.range().start, point_at);
        assert_eq!(point.fields_start(), Some(point_at + 5));
        assert_eq!(point.integer("node_id"), Some(99));
        assert_eq!(point.pointer("owner"), Some(12));
        assert_eq!(point.pointer("next"), Some(1));
        assert_eq!(point.pointers(["owner", "next"]), Some([12, 1]));
        assert_eq!(point.pointers(["owner", "absent"]), None);
        assert_eq!(point.vector("pvec"), Some([0.001, -2.0, 3.5]));
        assert_eq!(point.real("pvec"), None);
        assert_eq!(point.pointer("absent"), None);

        let face = nodes[1];
        assert_eq!((face.kind(), face.index()), (14, 0x7fff));
        assert_eq!(face.range(), face_at..bytes.len() - 4);
        assert_eq!(face.real("tolerance"), Some(1.0e-8));
        assert_eq!(face.is_null("tolerance"), Some(false));
        assert_eq!(face.is_null("sense"), None);
        assert_eq!(face.pointer("loop"), Some(21));
        assert_eq!(face.pointer("surface"), Some(40));
        assert_eq!(face.char("sense"), Some(b'+'));
        let sense = face.field_range("sense").unwrap();
        assert_eq!(bytes[sense], [b'+']);
    });
}

/// A scalar pointer field descriptor of an edit program.
fn descriptor(bytes: &mut Vec<u8>, op: u8, name: &[u8], class: u16) {
    bytes.push(op);
    bytes.push(u8::try_from(name.len()).unwrap());
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(&class.to_be_bytes());
    bytes.extend_from_slice(&[0, 1]);
}

/// A REGION whose first use edits the base fields: an optional `frame`
/// inserted before `type`, then an appended `owner`.
fn edited_region(index: u16, frame: bool) -> Vec<u8> {
    let mut bytes = vec![0, 19, if frame { 9 } else { 8 }];
    bytes.extend_from_slice(b"CCCCCC");
    if frame {
        descriptor(&mut bytes, b'I', b"frame", 230);
    }
    bytes.push(b'C');
    descriptor(&mut bytes, b'A', b"owner", 12);
    bytes.push(b'Z');
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&41u32.to_be_bytes());
    for pointer in [1u16, 3, 1, 1, 1] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    if frame {
        bytes.extend_from_slice(&1u16.to_be_bytes());
    }
    bytes.push(b'S');
    bytes.extend_from_slice(&3u16.to_be_bytes());
    bytes
}

#[test]
fn base_layout_survives_appended_fields_and_breaks_at_an_insert() {
    with_decode_context(|_ctx| {
        for frame in [false, true] {
            let mut bytes = header();
            bytes.extend(point(2, 99, 1, [0.0; 3]));
            bytes.extend(edited_region(5, frame));
            bytes.extend_from_slice(&[0, 1, 0, 1]);
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            assert!(records.is_terminated());
            let nodes: Vec<_> = records.nodes().collect();
            assert!(nodes[0].has_base_layout());
            assert_eq!(nodes[1].kind(), 19);
            assert_eq!(nodes[1].pointer("owner"), Some(3));
            assert_eq!(nodes[1].has_base_layout(), !frame);
        }
    });
}

/// A BODY whose first use deletes the base `owner` and inserts an `owner`
/// with pointer class `owner_class` at the same position.
fn retyped_owner_body(index: u16, owner_class: u16) -> Vec<u8> {
    let mut bytes = vec![0, 12, 23];
    bytes.extend_from_slice(&[b'C'; 13]);
    bytes.push(b'D');
    descriptor(&mut bytes, b'I', b"owner", owner_class);
    bytes.extend_from_slice(&[b'C'; 9]);
    bytes.push(b'Z');
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&40u32.to_be_bytes());
    for _ in 0..6 {
        bytes.extend_from_slice(&1u16.to_be_bytes());
    }
    bytes.extend_from_slice(&1.0e3f64.to_be_bytes());
    bytes.extend_from_slice(&1.0e-8f64.to_be_bytes());
    for _ in 0..3 {
        bytes.extend_from_slice(&1u16.to_be_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&[1, 0]);
    for _ in 0..7 {
        bytes.extend_from_slice(&1u16.to_be_bytes());
    }
    bytes
}

/// A REGION whose first use deletes the base `body` and inserts a `body`
/// with pointer class `body_class` at the same position.
fn retyped_body_region(index: u16, body_class: u16) -> Vec<u8> {
    let mut bytes = vec![0, 19, 7];
    bytes.extend_from_slice(b"CCD");
    descriptor(&mut bytes, b'I', b"body", body_class);
    bytes.extend_from_slice(b"CCCCZ");
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&41u32.to_be_bytes());
    for pointer in [1u16, 3, 1, 1, 1] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    bytes.push(b'S');
    bytes
}

#[test]
fn base_layout_admits_only_the_body_owner_class_edit() {
    with_decode_context(|_ctx| {
        for (owner_class, body_class) in [(1040, 12), (12, 12), (1040, 13)] {
            let mut bytes = header();
            bytes.extend(retyped_owner_body(3, owner_class));
            bytes.extend(retyped_body_region(5, body_class));
            bytes.extend_from_slice(&[0, 1, 0, 1]);
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            assert!(records.is_terminated());
            let nodes: Vec<_> = records.nodes().collect();
            assert_eq!(nodes[0].kind(), 12);
            assert_eq!(nodes[1].kind(), 19);
            assert_eq!(nodes[1].pointer("body"), Some(3));
            assert_eq!(nodes[0].has_base_layout(), owner_class == 1040);
            assert_eq!(nodes[1].has_base_layout(), body_class == 12);
        }
    });
}

/// The field names of edit-program `form`.
fn form_fields(form: u8) -> Vec<&'static str> {
    owned_deltas::body(form)
        .2
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// A BODY whose first use is `declaration` and whose instance stores
/// `fields`, with null pointers except `child`.
fn declared_body(declaration: Vec<u8>, fields: &[&str], index: u16, child: u16) -> Vec<u8> {
    let mut bytes = declaration;
    bytes.extend_from_slice(&index.to_be_bytes());
    for &name in fields {
        match name {
            "highest_node_id" | "index_map_offset" | "lowest_node_id" => {
                bytes.extend_from_slice(&0u32.to_be_bytes());
            }
            "res_size" => bytes.extend_from_slice(&1.0e3f64.to_be_bytes()),
            "res_linear" => bytes.extend_from_slice(&1.0e-8f64.to_be_bytes()),
            "state" | "body_type" | "nom_geom_state" => bytes.push(1),
            "child" => bytes.extend_from_slice(&child.to_be_bytes()),
            _ => bytes.extend_from_slice(&1u16.to_be_bytes()),
        }
    }
    bytes
}

/// `bytes` with the first occurrence of `from` replaced by `to`.
fn replaced(mut bytes: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = bytes
        .windows(from.len())
        .position(|window| window == from)
        .unwrap();
    bytes.splice(at..at + from.len(), to.iter().copied());
    bytes
}

fn single_body(body: Vec<u8>) -> Vec<u8> {
    let mut bytes = header();
    bytes.extend(body);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

#[test]
fn mesh_body_layout_is_the_33_34_35_or_36_field_list() {
    with_decode_context(|_ctx| {
        for form in [27, 29, 33, 34, 35, 36] {
            let declaration = owned_deltas::body(form).0;
            let bytes = single_body(declared_body(declaration, &form_fields(form), 3, 12));
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            assert!(records.is_terminated());
            let node = records.nodes().next().unwrap();
            assert_eq!(node.kind(), 12);
            assert_eq!(node.pointer("child"), (form >= 29).then_some(12));
            assert_eq!(node.real("res_linear"), Some(1.0e-8));
            assert_eq!(node.has_base_layout(), form <= 29);
            assert_eq!(node.has_mesh_body_layout(), form >= 33);
        }
    });
}

#[test]
fn mesh_body_layout_needs_each_field_name_of_its_list() {
    with_decode_context(|_ctx| {
        for (form, from, to) in [
            (34, &b"\x08polyline"[..], &b"\x08polylind"[..]),
            (35, b"\x07lattice", b"\x07latticf"),
            (36, b"\x07lattice", b"\x07latticf"),
            (36, b"\x05owner", b"\x05ownes"),
        ] {
            let declaration = replaced(owned_deltas::body(form).0, from, to);
            let bytes = single_body(declared_body(declaration, &form_fields(form), 3, 1));
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let node = records.nodes().next().unwrap();
            assert_eq!(node.kind(), 12);
            assert!(!node.has_mesh_body_layout());
        }
    });
}

#[test]
fn mesh_body_layout_needs_lattice_with_boundary_lattice() {
    with_decode_context(|_ctx| {
        let mut declaration = replaced(
            owned_deltas::body(36).0,
            b"I\x07lattice\x00\xde\x00\x01",
            b"",
        );
        declaration[2] -= 1;
        let mut fields = form_fields(36);
        fields.retain(|name| *name != "lattice");
        let bytes = single_body(declared_body(declaration, &fields, 3, 1));
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let node = records.nodes().next().unwrap();
        assert_eq!(node.kind(), 12);
        assert_eq!(node.pointer("boundary_lattice"), Some(1));
        assert!(!node.has_mesh_body_layout());
    });
}

#[test]
fn mesh_body_layout_needs_mesh_offset_data_with_lattice() {
    with_decode_context(|_ctx| {
        let mut declaration = replaced(
            owned_deltas::body(35).0,
            b"A\x10mesh_offset_data\x00\xce\x00\x01",
            b"",
        );
        declaration[2] -= 1;
        let mut fields = form_fields(35);
        fields.retain(|name| *name != "mesh_offset_data");
        let bytes = single_body(declared_body(declaration, &fields, 3, 1));
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let node = records.nodes().next().unwrap();
        assert_eq!(node.kind(), 12);
        assert_eq!(node.pointer("lattice"), Some(1));
        assert!(!node.has_mesh_body_layout());
    });
}

#[test]
fn mesh_body_layout_needs_a_pointer_child() {
    with_decode_context(|_ctx| {
        let declaration = replaced(
            owned_deltas::body(35).0,
            b"\x05child\x00\x0c\x00\x01",
            b"\x05child\x00\x00\x00\x01\x01d",
        );
        let mut fields = form_fields(35);
        let child = fields.iter().position(|name| *name == "child").unwrap();
        fields[child] = "lowest_node_id";
        let bytes = single_body(declared_body(declaration, &fields, 3, 1));
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let node = records.nodes().next().unwrap();
        assert_eq!(node.kind(), 12);
        assert_eq!(node.integer("child"), Some(0));
        assert!(!node.has_mesh_body_layout());
    });
}

#[test]
fn a_stopped_sequence_is_not_terminated() {
    let mut bytes = header();
    bytes.extend(point(3, 99, 12, [0.0; 3]));
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(!records.is_terminated());
        assert_eq!(records.nodes().count(), 1);
    });
}

/// A base-schema `KNOT_SET` (128): its variable `knots` field, counted before the index.
fn knot_set(index: u16, knots: &[f64]) -> Vec<u8> {
    let mut bytes = vec![0, 128, 255];
    bytes.extend_from_slice(&u32::try_from(knots.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    for knot in knots {
        bytes.extend_from_slice(&knot.to_be_bytes());
    }
    bytes
}

/// A base-schema `KNOT_MULT` (127): its variable `mult` field.
fn knot_mult(index: u16, mult: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 127, 255];
    bytes.extend_from_slice(&u32::try_from(mult.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    for value in mult {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes
}

#[test]
fn variable_fields_read_their_counted_elements() {
    let mut bytes = header();
    bytes.extend(knot_set(3, &[0.0, 0.5, 1.0]));
    bytes.extend(knot_mult(4, &[3, 1, 3]));
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let nodes: Vec<_> = records.nodes().collect();
        assert_eq!(nodes[0].reals("knots"), Some(vec![0.0, 0.5, 1.0]));
        assert_eq!(nodes[0].real("knots"), None);
        assert_eq!(nodes[0].shorts("knots"), None);
        assert_eq!(nodes[1].shorts("mult"), Some(vec![3, 1, 3]));
        assert_eq!(nodes[1].short("mult"), None);
    });
}

#[test]
fn a_variable_range_requires_the_declared_type() {
    let mut bytes = header();
    let start = bytes.len();
    bytes.extend(knot_set(3, &[0.0, 0.5]));
    let end = bytes.len();
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let node = records.nodes().next().unwrap();
        assert_eq!(
            node.variable_range("knots", crate::records::DataType::Real),
            Some(end - 16..end)
        );
        assert_eq!(node.range(), start..end);
        assert_eq!(
            node.variable_range("knots", crate::records::DataType::Integer),
            None
        );
        assert_eq!(
            node.variable_range("absent", crate::records::DataType::Real),
            None
        );
    });
}

/// A base-schema `BLEND_SURF` (56) whose `surface` array holds `surfaces`.
fn blend_surf(index: u16, surfaces: [u16; 2]) -> Vec<u8> {
    let mut bytes = vec![0, 56, 255];
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&7u32.to_be_bytes());
    for pointer in [1u16; 5] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    bytes.extend_from_slice(b"+R");
    for pointer in [surfaces[0], surfaces[1], 1] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    for value in [0.002, -0.5, 1.0, 2.0] {
        bytes.extend_from_slice(&f64::to_be_bytes(value));
    }
    for _ in 0..4 {
        bytes.extend_from_slice(&1u16.to_be_bytes());
    }
    bytes
}

#[test]
fn fixed_arrays_read_exactly_their_declared_extent() {
    let mut bytes = header();
    bytes.extend(blend_surf(3, [20, 21]));
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let nodes: Vec<_> = records.nodes().collect();
        let blend = nodes[0];
        assert_eq!(blend.pointer_array::<2>("surface"), Some([20, 21]));
        assert_eq!(blend.real_array::<2>("range"), Some([0.002, -0.5]));
        assert_eq!(blend.real_array::<2>("thumb_weight"), Some([1.0, 2.0]));
        assert_eq!(blend.pointer_array::<2>("boundary"), Some([1, 1]));
        assert_eq!(blend.pointer_array::<3>("surface"), None);
        assert_eq!(blend.pointer_array::<1>("spine"), None);
        assert_eq!(blend.real_array::<2>("surface"), None);
        assert_eq!(blend.pointer_array::<2>("range"), None);
        assert_eq!(blend.pointer("surface"), None);
    });
}

/// A base-schema `LIMIT` (41): its `type` and variable `hvec` field.
fn limit(index: u16, kind: u8, points: &[[f64; 3]]) -> Vec<u8> {
    let mut bytes = vec![0, 41, 255];
    bytes.extend_from_slice(&u32::try_from(points.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.push(kind);
    for value in points.iter().flatten() {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes
}

#[test]
fn hvec_fields_read_their_counted_points() {
    let points = [[0.001, 0.0, -2.0], [1.0, 2.0, 3.0]];
    let mut bytes = header();
    bytes.extend(limit(3, b'L', &points));
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let limit = records.nodes().next().unwrap();
        assert_eq!(limit.char("type"), Some(b'L'));
        assert_eq!(limit.hvec_points("hvec"), Some(points.to_vec()));
        assert_eq!(limit.reals("hvec"), None);
        assert_eq!(limit.hvec_points("type"), None);
    });
}

/// A base-schema `KEY` (79): its variable `string` field.
fn key(index: u16, text: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 79, 255];
    bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(text);
    bytes
}

/// A base-13006 `ATTRIB_DEF` (80) with `legal_owners` and a variable
/// `fields` list.
fn attrib_def(index: u16, identifier: u16, owners: [u8; 14], fields: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 80, 255];
    bytes.extend_from_slice(&u32::try_from(fields.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    for pointer in [1, identifier] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    bytes.extend_from_slice(&7u32.to_be_bytes());
    bytes.extend_from_slice(&[0, 1, 2, 3, 4, 5, 6, 0]);
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&owners);
    bytes.extend_from_slice(fields);
    bytes
}

/// A base-schema `ATTRIBUTE` (81) whose variable `fields` holds `fields`.
fn attribute(index: u16, definition: u16, owner: u16, fields: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0, 81, 255];
    bytes.extend_from_slice(&u32::try_from(fields.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes.extend_from_slice(&9u32.to_be_bytes());
    for pointer in [definition, owner, 1, 1, 1, 1] {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    for pointer in fields {
        bytes.extend_from_slice(&pointer.to_be_bytes());
    }
    bytes
}

/// A base-schema `INT_VALUES` (82): its variable `values` field.
fn int_values(index: u16, values: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0, 82, 255];
    bytes.extend_from_slice(&u32::try_from(values.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&index.to_be_bytes());
    for value in values {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes
}

#[test]
fn attribute_fields_read_their_declared_elements() {
    let mut owners = [0; 14];
    owners[3] = 1;
    let mut bytes = header();
    bytes.extend(key(3, b"FACE_ID_2001"));
    bytes.extend(attrib_def(4, 3, owners, &[9, 9, 1, 1]));
    bytes.extend(attribute(5, 4, 20, &[1, 1, 6, 1]));
    bytes.extend(int_values(6, &[36, 7, 0xffff_ffff]));
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        assert!(records.is_terminated());
        let nodes: Vec<_> = records.nodes().collect();
        assert_eq!(nodes[0].chars("string"), Some(b"FACE_ID_2001".to_vec()));
        assert_eq!(nodes[0].bytes("string"), None);
        let definition = nodes[1];
        assert_eq!(definition.pointer("identifier"), Some(3));
        assert_eq!(
            definition.byte_array::<8>("actions"),
            Some([0, 1, 2, 3, 4, 5, 6, 0])
        );
        assert_eq!(definition.byte_array::<7>("actions"), None);
        let expected: Vec<bool> = owners.iter().map(|owner| *owner == 1).collect();
        assert_eq!(definition.logicals("legal_owners"), Some(expected));
        assert_eq!(definition.logicals("actions"), None);
        assert_eq!(definition.bytes("fields"), Some(vec![9, 9, 1, 1]));
        assert_eq!(nodes[2].pointer_list("fields"), Some(vec![1, 1, 6, 1]));
        assert_eq!(nodes[2].integers("fields"), None);
        assert_eq!(nodes[3].integers("values"), Some(vec![36, 7, 0xffff_ffff]));
    });
}

#[test]
fn a_logical_array_with_an_element_outside_zero_and_one_does_not_read() {
    let mut owners = [0; 14];
    owners[0] = 2;
    let mut bytes = header();
    bytes.extend(attrib_def(4, 3, owners, &[1]));
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    with_decode_context(|_ctx| {
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let definition = records.nodes().next().unwrap();
        assert_eq!(definition.logicals("legal_owners"), None);
    });
}
