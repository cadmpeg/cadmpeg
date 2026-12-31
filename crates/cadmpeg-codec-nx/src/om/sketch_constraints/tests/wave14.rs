// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::offset::{OFFSET_PREFIX_80D8, OFFSET_TAG_80D8};
use super::pattern::{AUX_2801_MARKER, AUX_2801_PREFIX_01};
use super::*;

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

fn ref_vertex_at(owner_idx: u16, x: &[u8], y: &[u8], z: &[u8]) -> Vec<u8> {
    let mut b = vertex_obj_3d(0x45, 0x04, &[0x80, 0x86], x, y, z);
    b.extend_from_slice(&[0xe0, 0x2c, 0x01, 0x17, 0x21]);
    b.extend_from_slice(&abs_ref(owner_idx));
    b
}

fn run_parse(
    objects: &[Vec<u8>],
    sketch_idx: usize,
    geom: &BTreeMap<usize, GeomEntityEntry<'_>>,
    refs: &BTreeSet<usize>,
) -> ParsedSketchConstraints {
    let bytes = build_model_table(objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &bytes,
    })
    .unwrap();
    let (sk_bytes, _) = table.object(sketch_idx).unwrap();
    parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: sketch_idx,
            sketch_bytes: sk_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: refs,
            geom_entities: geom,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    )
}

#[test]
fn decodes_frame_origin_distances_and_rejects_non_origin_ref_vertex() {
    let objects = vec![
        // 0: ref X axis
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: ref vertex at (0, 0, 0)
        ref_vertex_at(0, &[0x00], &[0x00], &[0x00]),
        // 2: ref vertex at (1, 0, 0) — NOT origin
        ref_vertex_at(0, &[0x01], &[0x00], &[0x00]),
        // 3: point entity at (2, 0)
        vec![0x01],
        // 4: horizontal line y = 2
        vec![0x01],
        // 5: aligned distance [3, 1] = 2.0
        dim_constraint_with_tag(&[3, 1], 0x40, &[0x02], [0x00, 0x01], [0x01, 0x01], 0x16),
        // 6: horizontal distance [3, 1, 0] = 2.0
        dim_constraint_with_tag(&[3, 1, 0], 0x40, &[0x02], [0x00, 0x01], [0x01, 0x03], 0x14),
        // 7: line-to-origin distance [4, 1] = 2.0
        dim_constraint_with_tag(&[4, 1], 0x40, &[0x02], [0x00, 0x01], [0x01, 0x01], 0x17),
        // 8: non-origin ref vertex distance [3, 2] = 1.0 -> must stay unread
        dim_constraint_with_tag(&[3, 2], 0x40, &[0x01], [0x00, 0x01], [0x01, 0x01], 0x16),
        // 9: sketch
        sketch_with_refs(&[5, 6, 7, 8]),
    ];
    let pt = test_point(2.0, 0.0);
    let ln = test_line(-2.0, 2.0, 2.0, 2.0);
    let geom = BTreeMap::from([
        (
            3usize,
            GeomEntityEntry {
                object_id: 103,
                kind: GeomEntityKind::Point,
                curve: &pt,
            },
        ),
        (
            4usize,
            GeomEntityEntry {
                object_id: 104,
                kind: GeomEntityKind::Line,
                curve: &ln,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 9, &geom, &BTreeSet::from([0usize]));
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 1);
    assert_eq!(parsed.constraints.len(), 3);
    assert_eq!(
        parsed.constraints[0].kind,
        ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Entity(103),
            b: ResolvedConstraintOperand::FrameOrigin,
            along: DistanceDirection::Aligned,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
    assert_eq!(
        parsed.constraints[1].kind,
        ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Entity(103),
            b: ResolvedConstraintOperand::FrameOrigin,
            along: DistanceDirection::Horizontal,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
    assert_eq!(
        parsed.constraints[2].kind,
        ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Entity(104),
            b: ResolvedConstraintOperand::FrameOrigin,
            along: DistanceDirection::Aligned,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
}

#[test]
fn classifies_empty_fixed_1301_as_internal() {
    let mut empty = vec![0x06, 0x00, 0xf0, 0x02, 0x18, 0x18, 0x00];
    empty.extend_from_slice(&[0xc4, 0x01, 0x0a, 0x81, 0x01]);
    empty.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x4a, 0x80, 0xf3, 0x01]);
    empty.extend_from_slice(&[0x04, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x03, 0x01]);
    empty.extend_from_slice(&[
        0x00, 0x00, 0x01, 0x01, 0x13, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00,
    ]);
    let objects = vec![empty, sketch_with_refs(&[0])];
    let parsed = run_parse(&objects, 1, &BTreeMap::new(), &BTreeSet::new());
    assert!(parsed.list_decoded);
    assert!(parsed.constraints.is_empty());
    assert_eq!(parsed.unread_count, 0);
}

fn offset_record_80d8(s1: &[u8], s2: &[u8], src_dst: &[(u16, u16)]) -> Vec<u8> {
    let mut b = vec![0x06, 0x00, 0xf0, 0x02, 0x17, 0x00];
    b.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00, 0x80, 0xf3, 0x09]);
    b.extend_from_slice(&[0x04, 0x01, 0xc0, 0x40]);
    b.extend_from_slice(&OFFSET_PREFIX_80D8);
    b.extend_from_slice(s1);
    b.extend_from_slice(&OFFSET_TAG_80D8);
    b.extend_from_slice(s2);
    b.push(0x03); // tol = 0.5
                  // source chain
    b.extend_from_slice(&[0x01, 0x02, 0x80, 0x00]);
    b.push(0x01);
    b.push(u8::try_from(src_dst.len() + 1).unwrap());
    for &(src, _) in src_dst {
        b.extend_from_slice(&[0x80, 0x00, 0x00, 0x01]);
        b.extend_from_slice(&abs_ref(src));
        b.push(0x01);
    }
    b.extend_from_slice(&[0x01, 0x01, 0x00]);
    // result chain
    b.extend_from_slice(&[0x01, 0x02, 0x80, 0x00]);
    b.push(0x01);
    b.push(u8::try_from(src_dst.len() + 1).unwrap());
    for &(src, dst) in src_dst {
        b.extend_from_slice(&[0x80, 0x00, 0x00, 0x01]);
        b.extend_from_slice(&abs_ref(dst));
        b.push(0x01);
        b.extend_from_slice(&abs_ref(src));
        b.extend_from_slice(&[0x01, 0x01, 0x00]);
    }
    b
}

#[test]
fn decodes_2326_offset_including_mixed_sign_split_and_rejects_mismatch() {
    let objects = vec![
        vec![0x01], // 0: line L0 y=0
        vec![0x01], // 1: line L1 y=1 (+1.0 left normal)
        vec![0x01], // 2: circle C2 r=2
        vec![0x01], // 3: circle C3 r=3 (-1.0 left normal, since CCW normal points inward)
        vec![0x01], // 4: line L4 y=2 (wrong distance 2.0 != 1.0)
        // 5: mixed-sign offset (L0->L1 is +1, C2->C3 is -1)
        offset_record_80d8(&[0x01], &[0x01], &[(0, 1), (2, 3)]),
        // 6: mismatched distance (L0->L4 is 2.0 != 1.0) -> unread
        offset_record_80d8(&[0x01], &[0x01], &[(0, 4)]),
        // 7: mismatched s1 != s2 -> unread
        offset_record_80d8(&[0x01], &[0x02], &[(0, 1)]),
        // 8: sketch
        sketch_with_refs(&[5, 6, 7]),
    ];
    let l0 = test_line(0.0, 0.0, 4.0, 0.0);
    let l1 = test_line(0.0, 1.0, 4.0, 1.0);
    let c2 = test_circle(0.0, 0.0, 2.0);
    let c3 = test_circle(0.0, 0.0, 3.0);
    let l4 = test_line(0.0, 2.0, 4.0, 2.0);
    let geom = BTreeMap::from([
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
                kind: GeomEntityKind::Line,
                curve: &l1,
            },
        ),
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Circular,
                curve: &c2,
            },
        ),
        (
            3usize,
            GeomEntityEntry {
                object_id: 103,
                kind: GeomEntityKind::Circular,
                curve: &c3,
            },
        ),
        (
            4usize,
            GeomEntityEntry {
                object_id: 104,
                kind: GeomEntityKind::Line,
                curve: &l4,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 8, &geom, &BTreeSet::new());
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 2);
    assert_eq!(parsed.constraints.len(), 2);
    assert_eq!(parsed.constraints[0].sub_index, Some(0));
    assert_eq!(
        parsed.constraints[0].kind,
        ResolvedConstraintKind::Offset {
            pairs: vec![[100, 101]],
            distance: Length::new(1.0).unwrap(),
        }
    );
    assert_eq!(parsed.constraints[1].sub_index, Some(1));
    assert_eq!(
        parsed.constraints[1].kind,
        ResolvedConstraintKind::Offset {
            pairs: vec![[102, 103]],
            distance: Length::new(-1.0).unwrap(),
        }
    );
}

fn pattern_record_80d8(
    pitch: &[u8],
    seeds: &[u16],
    instances: &[(u8, &[u16])],
    meta: u16,
) -> Vec<u8> {
    let mut b = vec![0x06, 0x00, 0xf0, 0x02, 0x11, 0x00];
    b.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00, 0x80, 0xf3, 0x0c]);
    b.extend_from_slice(&[0x04, 0x01, 0xc0, 0x40]);
    b.extend_from_slice(&MIRROR_PREFIX_80D8);
    b.extend_from_slice(pitch);
    b.push(0x00); // s2 = 0
    b.push(0x01);
    b.push(u8::try_from(seeds.len() + 1).unwrap());
    for &s in seeds {
        b.extend_from_slice(&abs_ref(s));
    }
    b.push(0x01);
    b.push(u8::try_from(instances.len() + 1).unwrap());
    for &(step, ents) in instances {
        b.extend_from_slice(&abs_ref(meta));
        b.push(0x01);
        b.push(u8::try_from(ents.len() + 1).unwrap());
        for &e in ents {
            b.extend_from_slice(&abs_ref(e));
        }
        b.push(0x01);
        b.push(u8::try_from(ents.len() + 1).unwrap());
        b.resize(b.len() + ents.len(), 0x00);
        b.extend_from_slice(&[step, step, 0xff, 0xff, 0x00, 0x00]);
    }
    b
}

fn aux_2801_record(scalar: &[u8], target: u16) -> Vec<u8> {
    let mut b = vec![0x06, 0x00, 0xf0, 0x02, 0x11, 0x00];
    b.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00, 0x80, 0xf3, 0x0e]);
    b.extend_from_slice(&[0x04, 0x01, 0xc0, 0x40]);
    b.extend_from_slice(&AUX_2801_PREFIX_01);
    b.extend_from_slice(scalar);
    b.extend_from_slice(&[0x00, 0x01, 0x01]);
    b.extend_from_slice(&AUX_2801_MARKER);
    b.extend_from_slice(&abs_ref(target));
    b
}

#[test]
fn decodes_1d_linear_and_circular_patterns_and_pairs_2801_aux_records() {
    let objects = vec![
        vec![0x01], // 0: seed circle at (2, 0)
        vec![0x01], // 1: inst 1 linear at (4, 0)
        vec![0x01], // 2: inst 2 linear at (6, 0)
        vec![0x01], // 3: inst 1 circular at (0, 2)
        vec![0x01], // 4: inst 2 circular at (-2, 0)
        vec![0x01], // 5: meta
        // 6: linear pattern pitch = 2.0
        pattern_record_80d8(&[0x02], &[0], &[(1, &[1]), (2, &[2])], 5),
        // 7: circular pattern pitch = pi/2 (90 deg)
        pattern_record_80d8(
            &[0x30, 0x19, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x18],
            &[0],
            &[(1, &[3]), (2, &[4])],
            5,
        ),
        // 8: aux 2801 pitch record paired with patterns in same sketch
        aux_2801_record(&[0x02], 6),
        // 9: sketch with both patterns + aux
        sketch_with_refs(&[6, 7, 8]),
        // 10: sketch with orphan aux 2801 only -> must remain unread
        sketch_with_refs(&[8]),
    ];
    let c0 = test_circle(2.0, 0.0, 0.5);
    let c1 = test_circle(4.0, 0.0, 0.5);
    let c2 = test_circle(6.0, 0.0, 0.5);
    let c3 = test_circle(0.0, 2.0, 0.5);
    let c4 = test_circle(-2.0, 0.0, 0.5);
    let geom = BTreeMap::from([
        (
            0usize,
            GeomEntityEntry {
                object_id: 100,
                kind: GeomEntityKind::Circular,
                curve: &c0,
            },
        ),
        (
            1usize,
            GeomEntityEntry {
                object_id: 101,
                kind: GeomEntityKind::Circular,
                curve: &c1,
            },
        ),
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Circular,
                curve: &c2,
            },
        ),
        (
            3usize,
            GeomEntityEntry {
                object_id: 103,
                kind: GeomEntityKind::Circular,
                curve: &c3,
            },
        ),
        (
            4usize,
            GeomEntityEntry {
                object_id: 104,
                kind: GeomEntityKind::Circular,
                curve: &c4,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 9, &geom, &BTreeSet::new());
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 0);
    assert_eq!(parsed.constraints.len(), 2);
    assert_eq!(
        parsed.constraints[0].kind,
        ResolvedConstraintKind::Pattern {
            seeds: vec![ResolvedConstraintOperand::Entity(100)],
            layout: ResolvedPatternLayout::Linear {
                angle: Angle::new(0.0).unwrap(),
                pitch: PositiveLength::new(2.0).unwrap(),
                count: 3,
            },
            instances: vec![
                ResolvedPatternInstance {
                    index: 1,
                    entities: vec![ResolvedConstraintOperand::Entity(101)],
                },
                ResolvedPatternInstance {
                    index: 2,
                    entities: vec![ResolvedConstraintOperand::Entity(102)],
                },
            ],
        }
    );
    match &parsed.constraints[1].kind {
        ResolvedConstraintKind::Pattern {
            layout:
                ResolvedPatternLayout::Circular {
                    center,
                    pitch,
                    count,
                },
            ..
        } => {
            assert_eq!(*center, ResolvedConstraintOperand::FrameOrigin);
            assert!((pitch.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-9);
            assert_eq!(*count, 3);
        }
        other => panic!("expected circular pattern, got {other:?}"),
    }

    let orphan = run_parse(&objects, 10, &geom, &BTreeSet::new());
    assert!(orphan.constraints.is_empty());
    assert_eq!(orphan.unread_count, 1);
}

#[test]
fn decodes_272a_mirror_with_flag_01_when_symmetry_holds() {
    let objects = vec![
        vec![0x01],             // 0: L1
        vec![0x01],             // 1: L2
        vec![0x01],             // 2: axis x = 0
        vertex_obj(0x02, 0x00), // 3: v1 (2, 0)
        vertex_obj(0x82, 0x00), // 4: v2 (-2, 0)
        vec![0x01],             // 5: meta
        geo_constraint(
            &[0, 3],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        geo_constraint(
            &[1, 4],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        {
            let mut b = vec![0x06, 0x00, 0xf0, 0x02, 0x12, 0x00];
            b.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00, 0x80, 0xf3, 0x0c]);
            b.extend_from_slice(&[0x04, 0x01, 0xc0, 0x40]);
            b.extend_from_slice(&MIRROR_PREFIX_80D8);
            b.extend_from_slice(&[0x00, 0x00]); // s1 = s2 = 0
            b.extend_from_slice(&[0x01, 0x03]);
            b.extend_from_slice(&abs_ref(0));
            b.extend_from_slice(&abs_ref(3));
            b.extend_from_slice(&[0x01, 0x02]);
            b.extend_from_slice(&abs_ref(5));
            b.extend_from_slice(&[0x01, 0x03]);
            b.extend_from_slice(&abs_ref(1));
            b.extend_from_slice(&abs_ref(4));
            b.extend_from_slice(&[0x01, 0x03, 0x00, 0x01]);
            b.extend_from_slice(&MIRROR_AXIS_FORM_A);
            b.extend_from_slice(&abs_ref(2));
            b.extend_from_slice(&[0x03, 0x02, 0xff, 0x02, 0x02, 0xff, 0xff]);
            b
        },
        sketch_with_refs(&[6, 7, 8]),
    ];
    let l1 = test_line(2.0, 0.0, 2.0, 2.0);
    let l2 = test_line(-2.0, 0.0, -2.0, 2.0);
    let axis = test_line(0.0, 0.0, 0.0, 5.0);
    let geom = BTreeMap::from([
        (
            0usize,
            GeomEntityEntry {
                object_id: 100,
                kind: GeomEntityKind::Line,
                curve: &l1,
            },
        ),
        (
            1usize,
            GeomEntityEntry {
                object_id: 101,
                kind: GeomEntityKind::Line,
                curve: &l2,
            },
        ),
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Line,
                curve: &axis,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 9, &geom, &BTreeSet::new());
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 0);
    assert_eq!(parsed.constraints.len(), 2);
}
