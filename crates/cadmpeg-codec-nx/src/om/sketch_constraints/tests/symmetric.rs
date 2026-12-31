// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::Tolerances;

use super::*;

struct MirrorSpec<'a> {
    prefix: &'a [u8],
    s1: &'a [u8],
    s2: &'a [u8],
    first: &'a [u16],
    meta: u16,
    second: &'a [u16],
    flags: &'a [u8],
    axis_hdr: &'a [u8],
    axis: u16,
}

fn mirror_record(spec: &MirrorSpec<'_>) -> Vec<u8> {
    let mut b = vec![0x06, 0x00, 0xf0, 0x02, 0x12, 0x00];
    b.extend_from_slice(&[0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00]);
    b.extend_from_slice(&[0x80, 0xf3, 0x0c, 0x04, 0x01, 0xc0, 0x40]);
    b.extend_from_slice(spec.prefix);
    b.extend_from_slice(spec.s1);
    b.extend_from_slice(spec.s2);
    b.push(0x01);
    b.push(u8::try_from(spec.first.len() + 1).unwrap());
    for &idx in spec.first {
        b.extend_from_slice(&abs_ref(idx));
    }
    b.extend_from_slice(&[0x01, 0x02]);
    b.extend_from_slice(&abs_ref(spec.meta));
    b.push(0x01);
    b.push(u8::try_from(spec.second.len() + 1).unwrap());
    for &idx in spec.second {
        b.extend_from_slice(&abs_ref(idx));
    }
    b.push(0x01);
    b.push(u8::try_from(spec.flags.len() + 1).unwrap());
    b.extend_from_slice(spec.flags);
    b.extend_from_slice(spec.axis_hdr);
    b.extend_from_slice(&abs_ref(spec.axis));
    b.extend_from_slice(&[0x03, 0x02, 0xff, 0x02, 0x02, 0xff, 0xff]);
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
fn decodes_0c1d_symmetric_about_line_and_frame_axis() {
    let objects = vec![
        // 0: line L1 from (2, 1) to (2, 5)
        vec![0x01],
        // 1: line L2 from (-2, 1) to (-2, 5)
        vec![0x01],
        // 2: symmetry axis line on x = 0
        vec![0x01],
        // 3: reference X axis (y = 0)
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 4: vertex (2, 1) on L1
        vertex_obj(0x02, 0x01),
        // 5: vertex (-2, 1) on L2
        vertex_obj(0x82, 0x01),
        // 6: vertex (2, -1) on L1
        vertex_obj(0x02, 0x81),
        // 7..10: internal endpoint bindings
        geo_constraint(
            &[0, 4],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        geo_constraint(
            &[1, 5],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        geo_constraint(
            &[0, 6],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        // 10: (0x0c, 0x1d) [v4, v5, axis 2] -> Symmetric across line 102
        geo_constraint(
            &[4, 5, 2],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
            [0x0c, 0x1d],
        ),
        // 11: (0x0c, 0x1d) [v4, v6, ref X axis 3] -> Symmetric across FrameXAxis
        geo_constraint(
            &[4, 6, 3],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
            [0x0c, 0x1d],
        ),
        // 12: sketch referencing constraints 7..=11
        sketch_with_refs(&[7, 8, 9, 10, 11]),
    ];
    let bytes = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &bytes,
    })
    .unwrap();
    let (sk_bytes, _) = table.object(12).unwrap();
    let l1 = test_line(2.0, 1.0, 2.0, -1.0);
    let l2 = test_line(-2.0, 1.0, -2.0, 5.0);
    let axis = test_line(0.0, 0.0, 0.0, 5.0);
    let mut geom = BTreeMap::new();
    geom.insert(
        0,
        GeomEntityEntry {
            object_id: 100,
            kind: GeomEntityKind::Line,
            curve: &l1,
        },
    );
    geom.insert(
        1,
        GeomEntityEntry {
            object_id: 101,
            kind: GeomEntityKind::Line,
            curve: &l2,
        },
    );
    geom.insert(
        2,
        GeomEntityEntry {
            object_id: 102,
            kind: GeomEntityKind::Line,
            curve: &axis,
        },
    );
    let ref_entities = BTreeSet::from([3]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 12,
            sketch_bytes: sk_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &ref_entities,
            geom_entities: &geom,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 0);
    assert_eq!(parsed.constraints.len(), 2);
    assert_eq!(parsed.constraints[0].sub_index, None);
    assert_eq!(
        parsed.constraints[0].kind,
        ResolvedConstraintKind::Symmetric {
            a: ResolvedConstraintOperand::Vertex(104),
            b: ResolvedConstraintOperand::Vertex(105),
            about: ResolvedConstraintOperand::Entity(102),
        }
    );
    assert_eq!(
        parsed.constraints[1].kind,
        ResolvedConstraintKind::Symmetric {
            a: ResolvedConstraintOperand::Vertex(104),
            b: ResolvedConstraintOperand::Vertex(106),
            about: ResolvedConstraintOperand::FrameXAxis,
        }
    );
}

#[test]
fn rejects_invalid_0c1d_symmetric_constraints() {
    let objects = vec![
        // 0: line L1
        vec![0x01],
        // 1: line L2 (asymmetric)
        vec![0x01],
        // 2: axis line x = 0
        vec![0x01],
        // 3: vertex (2, 1) on L1
        vertex_obj(0x02, 0x01),
        // 4: vertex (-1, 1) on L2 (wrong x, midpoint at 0.5 != 0)
        vertex_obj(0x81, 0x01),
        // 5: vertex (-2, 2) on L2 (not perpendicular to x = 0)
        vertex_obj(0x82, 0x02),
        // 6..9: internal bindings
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
        geo_constraint(
            &[1, 5],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        // 9: bad midpoint
        geo_constraint(
            &[3, 4, 2],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
            [0x0c, 0x1d],
        ),
        // 10: bad angle
        geo_constraint(
            &[3, 5, 2],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
            [0x0c, 0x1d],
        ),
        // 11: duplicate operand
        geo_constraint(
            &[3, 3, 2],
            0x40,
            &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
            [0x0c, 0x1d],
        ),
        // 12: sketch
        sketch_with_refs(&[6, 7, 8, 9, 10, 11]),
    ];
    let bytes = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &bytes,
    })
    .unwrap();
    let (sk_bytes, _) = table.object(12).unwrap();
    let l1 = test_line(2.0, 1.0, 2.0, 5.0);
    let l2 = test_line(-1.0, 1.0, -2.0, 2.0);
    let axis = test_line(0.0, 0.0, 0.0, 5.0);
    let mut geom = BTreeMap::new();
    geom.insert(
        0,
        GeomEntityEntry {
            object_id: 100,
            kind: GeomEntityKind::Line,
            curve: &l1,
        },
    );
    geom.insert(
        1,
        GeomEntityEntry {
            object_id: 101,
            kind: GeomEntityKind::Line,
            curve: &l2,
        },
    );
    geom.insert(
        2,
        GeomEntityEntry {
            object_id: 102,
            kind: GeomEntityKind::Line,
            curve: &axis,
        },
    );
    let ref_entities = BTreeSet::new();
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 12,
            sketch_bytes: sk_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &ref_entities,
            geom_entities: &geom,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert_eq!(parsed.constraints.len(), 0);
    assert_eq!(parsed.unread_count, 3);
}

#[test]
fn decodes_272a_mirror_forms_a_and_b_with_sub_indices_and_rejects_bad_variants() {
    let objects = vec![
        // 0: line L1 from (2, 0) to (2, 2)
        vec![0x01],
        // 1: mirrored line L2 from (-2, 0) to (-2, 2)
        vec![0x01],
        // 2: axis line x = 0
        vec![0x01],
        // 3: ref Y axis (x = 0)
        line_obj([0x00, 0x00, 0x00], [0x00, 0x01, 0x00]),
        // 4: vertex (2, 0) on L1
        vertex_obj(0x02, 0x00),
        // 5: vertex (-2, 0) on L2
        vertex_obj(0x82, 0x00),
        // 6: vertex (0, 0) on axis (self-symmetric)
        vertex_obj(0x00, 0x00),
        // 7: metadata object placeholder
        vec![0x01],
        // 8..11: internal bindings
        geo_constraint(
            &[0, 4],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        geo_constraint(
            &[1, 5],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        geo_constraint(
            &[2, 6],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        // 11: Form A mirror [L1, v4, v6] <-> [L2, v5, v6] about line 2 (v6 self-symmetric)
        mirror_record(&MirrorSpec {
            prefix: &MIRROR_PREFIX_80D8,
            s1: &[0x00],
            s2: &[0x00],
            first: &[0, 4, 6],
            meta: 7,
            second: &[1, 5, 6],
            flags: &[0, 0, 0],
            axis_hdr: &MIRROR_AXIS_FORM_A,
            axis: 2,
        }),
        // 12: Form B mirror [L1, v4] <-> [L2, v5] about ref Y axis 3
        mirror_record(&MirrorSpec {
            prefix: &MIRROR_PREFIX_65,
            s1: &[0x00],
            s2: &[0x00],
            first: &[0, 4],
            meta: 7,
            second: &[1, 5],
            flags: &[0, 0],
            axis_hdr: &MIRROR_AXIS_FORM_B,
            axis: 3,
        }),
        // 13: rejected — non-zero pitch scalar
        mirror_record(&MirrorSpec {
            prefix: &MIRROR_PREFIX_80D8,
            s1: &[0x01],
            s2: &[0x00],
            first: &[0, 4],
            meta: 7,
            second: &[1, 5],
            flags: &[0, 0],
            axis_hdr: &MIRROR_AXIS_FORM_A,
            axis: 2,
        }),
        // 14: rejected — member flag byte outside {0, 1}
        mirror_record(&MirrorSpec {
            prefix: &MIRROR_PREFIX_80D8,
            s1: &[0x00],
            s2: &[0x00],
            first: &[0, 4],
            meta: 7,
            second: &[1, 5],
            flags: &[0, 2],
            axis_hdr: &MIRROR_AXIS_FORM_A,
            axis: 2,
        }),
        // 15: rejected — mismatched list lengths
        mirror_record(&MirrorSpec {
            prefix: &MIRROR_PREFIX_80D8,
            s1: &[0x00],
            s2: &[0x00],
            first: &[0, 4],
            meta: 7,
            second: &[1],
            flags: &[0, 0],
            axis_hdr: &MIRROR_AXIS_FORM_A,
            axis: 2,
        }),
        // 16: rejected — only self-symmetric pair
        mirror_record(&MirrorSpec {
            prefix: &MIRROR_PREFIX_80D8,
            s1: &[0x00],
            s2: &[0x00],
            first: &[6],
            meta: 7,
            second: &[6],
            flags: &[0],
            axis_hdr: &MIRROR_AXIS_FORM_A,
            axis: 2,
        }),
        // 17: sketch
        sketch_with_refs(&[8, 9, 10, 11, 12, 13, 14, 15, 16]),
    ];
    let bytes = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &bytes,
    })
    .unwrap();
    let (sk_bytes, _) = table.object(17).unwrap();
    let l1 = test_line(2.0, 0.0, 2.0, 2.0);
    let l2 = test_line(-2.0, 0.0, -2.0, 2.0);
    let axis = test_line(0.0, 0.0, 0.0, 5.0);
    let mut geom = BTreeMap::new();
    geom.insert(
        0,
        GeomEntityEntry {
            object_id: 100,
            kind: GeomEntityKind::Line,
            curve: &l1,
        },
    );
    geom.insert(
        1,
        GeomEntityEntry {
            object_id: 101,
            kind: GeomEntityKind::Line,
            curve: &l2,
        },
    );
    geom.insert(
        2,
        GeomEntityEntry {
            object_id: 102,
            kind: GeomEntityKind::Line,
            curve: &axis,
        },
    );
    let ref_entities = BTreeSet::from([3]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 17,
            sketch_bytes: sk_bytes,
            origin: Point3::new(0.0, 0.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities: &ref_entities,
            geom_entities: &geom,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 4);
    assert_eq!(parsed.constraints.len(), 4);
    assert_eq!(parsed.constraints[0].object_id, 111);
    assert_eq!(parsed.constraints[0].sub_index, Some(0));
    assert_eq!(
        parsed.constraints[0].kind,
        ResolvedConstraintKind::Symmetric {
            a: ResolvedConstraintOperand::Entity(100),
            b: ResolvedConstraintOperand::Entity(101),
            about: ResolvedConstraintOperand::Entity(102),
        }
    );
    assert_eq!(parsed.constraints[1].object_id, 111);
    assert_eq!(parsed.constraints[1].sub_index, Some(1));
    assert_eq!(
        parsed.constraints[1].kind,
        ResolvedConstraintKind::Symmetric {
            a: ResolvedConstraintOperand::Vertex(104),
            b: ResolvedConstraintOperand::Vertex(105),
            about: ResolvedConstraintOperand::Entity(102),
        }
    );
    assert_eq!(parsed.constraints[2].object_id, 112);
    assert_eq!(parsed.constraints[2].sub_index, Some(0));
    assert_eq!(
        parsed.constraints[2].kind,
        ResolvedConstraintKind::Symmetric {
            a: ResolvedConstraintOperand::Entity(100),
            b: ResolvedConstraintOperand::Entity(101),
            about: ResolvedConstraintOperand::FrameYAxis,
        }
    );
    assert_eq!(parsed.constraints[3].object_id, 112);
    assert_eq!(parsed.constraints[3].sub_index, Some(1));
    assert_eq!(
        parsed.constraints[3].kind,
        ResolvedConstraintKind::Symmetric {
            a: ResolvedConstraintOperand::Vertex(104),
            b: ResolvedConstraintOperand::Vertex(105),
            about: ResolvedConstraintOperand::FrameYAxis,
        }
    );
}
