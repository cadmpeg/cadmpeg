// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::units::Tolerances;

use super::*;

fn point_entity_with_vertex(vertex_idx: u16) -> Vec<u8> {
    let mut b = vec![0x06, 0x00, 0xf0, 0x03, 0xcc, 0x01, 0x17, 0x21];
    b.extend_from_slice(&abs_ref(vertex_idx));
    b
}

fn vertex_with_owner(owner_idx: u16) -> Vec<u8> {
    let mut b = vec![0x41, 0x06, 0x00, 0xf0, 0x03, 0xe0, 0x2c, 0x01, 0x17, 0x21];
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
fn resolves_point_entity_bidirectional_cs2_vertex_without_helper_vertex() {
    // Line L0 along y = 0, Point P1 at (0, 2) with direct CS2_vertex V2.
    // Distance [L0, V2] = 2.0 and Fixed [V2] must resolve directly to P1 (oid 101),
    // emitting zero duplicate helper vertices.
    let objects = vec![
        // 0: line L0
        vec![0x00],
        // 1: point P1 -> vertex 2
        point_entity_with_vertex(2),
        // 2: vertex V2 -> owner 1
        vertex_with_owner(1),
        // 3: dim object with active value 2.0 (om_scalar 0x02)
        dim_obj_with_value(&[0x02]),
        // 4: Distance(L0, V2) = 2.0
        alt_dim_constraint(&[0, 2], 3, 0x45, &[0x02], [0x00, 0x01], [0x01, 0x17]),
        // 5: Fixed(V2)
        geo_constraint(
            &[2],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 6: Coincident(V2, L0) at (0, 2) -> fails geometry check and stays unread
        geo_constraint(
            &[2, 0],
            0x45,
            &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
            [0x0a, 0x0f],
        ),
        // 7: sketch
        sketch_with_refs(&[4, 5, 6]),
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(7).unwrap();
    let l0 = test_line(-5.0, 0.0, 5.0, 0.0);
    let p1 = test_point(0.0, 2.0);
    let geom_entities = BTreeMap::from([
        (
            0usize,
            GeomEntityEntry {
                object_id: 100,
                kind: GeomEntityKind::Line,
                curve: &l0,
            },
        ),
        (
            1usize,
            GeomEntityEntry {
                object_id: 101,
                kind: GeomEntityKind::Point,
                curve: &p1,
            },
        ),
    ]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 7,
            sketch_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &BTreeSet::new(),
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.vertices.is_empty());
    assert_eq!(parsed.unread_count, 1);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &ResolvedConstraintKind::Distance {
                a: ResolvedConstraintOperand::Entity(100),
                b: ResolvedConstraintOperand::Entity(101),
                along: DistanceDirection::Aligned,
                value: NonNegativeLength::new(2.0).unwrap(),
            },
            &ResolvedConstraintKind::Fixed(ResolvedConstraintOperand::Entity(101)),
        ]
    );
}

#[test]
fn rejects_mismatched_or_list_form_point_vertex_links() {
    let objects = vec![
        // 0: point P0 claims vertex 2, but vertex 2 points back to 1 (mismatch)
        point_entity_with_vertex(2),
        // 1: point P1 has list-form `cc 01 17 21 01 ...` (must be skipped)
        vec![0xcc, 0x01, 0x17, 0x21, 0x01, 0x02, 0x80, 0x02],
        // 2: vertex V2 points to 1
        vertex_with_owner(1),
        // 3: point P3 points to 4, vertex 4 points back to 3, but 4 has list-form owner marker
        point_entity_with_vertex(4),
        vec![0xe0, 0x2c, 0x01, 0x17, 0x21, 0x01, 0x02, 0x80, 0x03],
        // 5: Fixed(V2) -> unread
        geo_constraint(
            &[2],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 6: Fixed(V4) -> unread
        geo_constraint(
            &[4],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 7: sketch
        sketch_with_refs(&[5, 6]),
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(7).unwrap();
    let p0 = test_point(0.0, 0.0);
    let p1 = test_point(1.0, 0.0);
    let p3 = test_point(3.0, 0.0);
    let geom_entities = BTreeMap::from([
        (
            0usize,
            GeomEntityEntry {
                object_id: 100,
                kind: GeomEntityKind::Point,
                curve: &p0,
            },
        ),
        (
            1usize,
            GeomEntityEntry {
                object_id: 101,
                kind: GeomEntityKind::Point,
                curve: &p1,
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
    ]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 7,
            sketch_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &BTreeSet::new(),
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.constraints.is_empty());
    assert!(parsed.vertices.is_empty());
    assert_eq!(parsed.unread_count, 2);
}

#[test]
fn resolves_point_vertex_coincident_and_distance_to_point() {
    // Point P0 at (3, 4) -> V1, line-vertex / point-to-point distance from origin P2 at (0, 0) -> V3
    let objects = vec![
        point_entity_with_vertex(1),
        vertex_with_owner(0),
        point_entity_with_vertex(3),
        vertex_with_owner(2),
        // 4: dim object value 5.0 (om_scalar 0x30 0x34 ... -> (0x40 0x34 ... = 20.0) * 0.25 = 5.0)
        dim_obj_with_value(&[0x30, 0x34, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        // 5: Distance(V1, V3) = 5.0
        alt_dim_constraint(&[1, 3], 4, 0x45, &[0x02], [0x00, 0x01], [0x01, 0x16]),
        // 6: Coincident(V1, P2) mismatch -> unread
        geo_constraint(
            &[1, 2],
            0x45,
            &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
            [0x0a, 0x0c],
        ),
        // 7: sketch
        sketch_with_refs(&[5, 6]),
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(7).unwrap();
    let p0 = test_point(3.0, 4.0);
    let p2 = test_point(0.0, 0.0);
    let geom_entities = BTreeMap::from([
        (
            0usize,
            GeomEntityEntry {
                object_id: 100,
                kind: GeomEntityKind::Point,
                curve: &p0,
            },
        ),
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Point,
                curve: &p2,
            },
        ),
    ]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 7,
            sketch_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &BTreeSet::new(),
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.vertices.is_empty());
    assert_eq!(parsed.unread_count, 1);
    assert_eq!(
        parsed
            .constraints
            .iter()
            .map(|c| &c.kind)
            .collect::<Vec<_>>(),
        vec![&ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Entity(100),
            b: ResolvedConstraintOperand::Entity(102),
            along: DistanceDirection::Aligned,
            value: NonNegativeLength::new(5.0).unwrap(),
        }]
    );
}
