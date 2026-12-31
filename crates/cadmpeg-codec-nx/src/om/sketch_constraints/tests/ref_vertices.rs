// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::units::Tolerances;

use super::*;

fn vertex_with_owner(owner_idx: u16) -> Vec<u8> {
    let mut b = vec![0x41, 0x06, 0x00, 0xf0, 0x03, 0xe0, 0x2c, 0x01, 0x17, 0x21];
    b.extend_from_slice(&abs_ref(owner_idx));
    b
}

fn vertex_with_list_owner(owner_idx: u16) -> Vec<u8> {
    let mut b = vec![
        0x41, 0x06, 0x00, 0xf0, 0x03, 0xe0, 0x2c, 0x01, 0x17, 0x21, 0x01, 0x02,
    ];
    b.extend_from_slice(&abs_ref(owner_idx));
    b
}

fn alt_dim_constraint(
    refs: &[u16],
    dim_obj_idx: u16,
    version: u8,
    scalar: &[u8],
    flags: [u8; 2],
    code: [u8; 2],
) -> Vec<u8> {
    let mut b = vec![
        0xc4,
        0x01,
        0x0a,
        0x81,
        0x01,
        u8::try_from(refs.len() + 1).unwrap(),
    ];
    for &r in refs {
        b.extend_from_slice(&abs_ref(r));
    }
    b.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00]);
    b.extend_from_slice(&[0xc4, 0x01, 0x0a, 0x61]);
    b.extend_from_slice(&abs_ref(dim_obj_idx));
    b.extend_from_slice(&[0x80, 0xf3, 0x04, 0x04, 0x01, 0xc0, version]);
    b.extend_from_slice(&[0x00, 0x00, 0x03, 0x01]);
    b.extend_from_slice(scalar);
    b.extend_from_slice(&flags);
    b.extend_from_slice(&code);
    b
}

fn dim_obj_with_value(scalar: &[u8]) -> Vec<u8> {
    let mut b = vec![0x01, 0x01, 0x00, 0x00, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00];
    b.extend_from_slice(scalar);
    b.push(0xff);
    b
}

fn sketch_with_refs(refs: &[u16]) -> Vec<u8> {
    let mut s = vec![
        0xe0,
        0x18,
        0x01,
        0x10,
        0x81,
        0x01,
        u8::try_from(refs.len() + 1).unwrap(),
    ];
    for &r in refs {
        s.extend_from_slice(&abs_ref(r));
    }
    s
}

#[test]
fn classifies_fixed_on_single_owner_ref_entity_vertex_as_internal() {
    let objects = vec![
        // 0: reference axis RX
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: CS2_vertex exclusively owned by RX (0)
        vertex_with_owner(0),
        // 2: CS2_vertex owned by RX (0) and also bound to RX via (0x0a, 0x01)
        vertex_with_owner(0),
        // 3: internal endpoint binding (0x0a, 0x01) [RX, V2]
        geo_constraint(
            &[0, 2],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        // 4: (0x13, 0x01) on V1 -> Internal
        geo_constraint(
            &[1],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 5: (0x13, 0x01) on V2 -> Internal
        geo_constraint(
            &[2],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 6: sketch
        sketch_with_refs(&[3, 4, 5]),
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(6).unwrap();
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 6,
            sketch_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &BTreeSet::from([0usize]),
            geom_entities: &BTreeMap::new(),
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.constraints.is_empty());
    assert!(parsed.vertices.is_empty());
    assert_eq!(parsed.unread_count, 0);
}

#[test]
fn rejects_ambiguous_non_ref_and_non_fixed_ref_entity_vertices() {
    let objects = vec![
        // 0: reference axis RX
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: non-reference geometry line L1
        line_obj([0x00, 0x00, 0x00], [0x02, 0x00, 0x00]),
        // 2: unknown non-reference object
        vec![0x00],
        // 3: list-form owner pointing at RX -> must stay Unread
        vertex_with_list_owner(0),
        // 4: single owner pointing at non-ref object 2 -> must stay Unread
        vertex_with_owner(2),
        // 5: missing owner marker -> must stay Unread
        vec![0x41, 0x06, 0x00, 0xf0, 0x03],
        // 6: owner marker points at RX (0), but (0x0a, 0x01) binds it to geom line L1 (1) -> conflict
        vertex_with_owner(0),
        // 7: internal binding (0x0a, 0x01) [L1, V6]
        geo_constraint(
            &[1, 6],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        // 8: valid ref-entity vertex used in a Distance constraint -> must stay Unread
        vertex_with_owner(0),
        // 9: point P9 at (0, 2)
        vec![0x00],
        // 10..13: (0x13, 0x01) on V3, V4, V5, V6
        geo_constraint(
            &[3],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        geo_constraint(
            &[4],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        geo_constraint(
            &[5],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        geo_constraint(
            &[6],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 14: Distance(V8, P9) -> ref vertex is not promoted to a point operand
        dim_constraint(&[8, 9], 0x45, &[0x02], [0x00, 0x01], [0x01, 0x16]),
        // 15: Coincident(V8, L1) -> must stay Unread
        geo_constraint(
            &[8, 1],
            0x45,
            &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
            [0x0a, 0x0f],
        ),
        // 16: sketch
        sketch_with_refs(&[7, 10, 11, 12, 13, 14, 15]),
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(16).unwrap();
    let l1 = test_line(0.0, 0.0, 2.0, 0.0);
    let p9 = test_point(0.0, 2.0);
    let geom_entities = BTreeMap::from([
        (
            1usize,
            GeomEntityEntry {
                object_id: 101,
                kind: GeomEntityKind::Line,
                curve: &l1,
            },
        ),
        (
            9usize,
            GeomEntityEntry {
                object_id: 109,
                kind: GeomEntityKind::Point,
                curve: &p9,
            },
        ),
    ]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 16,
            sketch_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &BTreeSet::from([0usize]),
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.constraints.is_empty());
    assert!(parsed.vertices.is_empty());
    assert_eq!(parsed.unread_count, 6);
}

#[test]
fn decodes_signed_inline_distance_verified_by_magnitude() {
    let objects = vec![
        // 0: reference axis RX
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: reference axis RY
        line_obj([0x00, 0x00, 0x00], [0x00, 0x01, 0x00]),
        // 2: sketch line L2 along y = 0
        line_obj([0x00, 0x00, 0x00], [0x02, 0x00, 0x00]),
        // 3: point P3 at (0, 0)
        vec![0x00],
        // 4: point P4 at (-2, 0)
        vec![0x00],
        // 5: point P5 at (0, -2)
        vec![0x00],
        // 6: point P6 at (0, -1)
        vec![0x00],
        // 7: inline signed horizontal distance -2.0 between P4(-2,0) and P3(0,0) -> decoded as 2.0
        dim_constraint(&[4, 3, 0], 0x45, &[0x82], [0x00, 0x01], [0x03, 0x14]),
        // 8: inline signed aligned line-to-point distance -2.0 between L2(y=0) and P5(0,-2) -> decoded as 2.0
        dim_constraint(&[2, 5], 0x45, &[0x82], [0x00, 0x01], [0x01, 0x17]),
        // 9: inline signed vertical distance -2.0 between P6(0,-1) and P3(0,0) -> mismatch, stays Unread
        dim_constraint(&[6, 3, 1], 0x45, &[0x82], [0x00, 0x01], [0x03, 0x15]),
        // 10: dim object with negative value -2.0
        dim_obj_with_value(&[0x82]),
        // 11: alternate-prefix signed distance -2.0 (verify_all == true) -> rejected, stays Unread
        alt_dim_constraint(&[4, 3, 0], 10, 0x45, &[0x82], [0x00, 0x01], [0x03, 0x14]),
        // 12: sketch
        sketch_with_refs(&[7, 8, 9, 11]),
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(12).unwrap();
    let l2 = test_line(-2.0, 0.0, 2.0, 0.0);
    let p3 = test_point(0.0, 0.0);
    let p4 = test_point(-2.0, 0.0);
    let p5 = test_point(0.0, -2.0);
    let p6 = test_point(0.0, -1.0);
    let geom_entities = BTreeMap::from([
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Line,
                curve: &l2,
            },
        ),
        (
            3usize,
            GeomEntityEntry {
                object_id: 103,
                kind: GeomEntityKind::Point,
                curve: &p3,
            },
        ),
        (
            4usize,
            GeomEntityEntry {
                object_id: 104,
                kind: GeomEntityKind::Point,
                curve: &p4,
            },
        ),
        (
            5usize,
            GeomEntityEntry {
                object_id: 105,
                kind: GeomEntityKind::Point,
                curve: &p5,
            },
        ),
        (
            6usize,
            GeomEntityEntry {
                object_id: 106,
                kind: GeomEntityKind::Point,
                curve: &p6,
            },
        ),
    ]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 12,
            sketch_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &BTreeSet::from([0usize, 1usize]),
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.vertices.is_empty());
    assert_eq!(parsed.unread_count, 2);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &ResolvedConstraintKind::Distance {
                a: ResolvedConstraintOperand::Entity(104),
                b: ResolvedConstraintOperand::Entity(103),
                along: DistanceDirection::Horizontal,
                value: NonNegativeLength::new(2.0).unwrap(),
            },
            &ResolvedConstraintKind::Distance {
                a: ResolvedConstraintOperand::Entity(102),
                b: ResolvedConstraintOperand::Entity(105),
                along: DistanceDirection::Aligned,
                value: NonNegativeLength::new(2.0).unwrap(),
            },
        ]
    );
}
