// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::units::Tolerances;

use super::*;

#[test]
fn decodes_3d_world_vertex_positions_on_offset_non_xy_plane() {
    // Sketch plane: origin (0, 2, 0), u = +X, v = -Z, w = +Y.
    // A 3D point (x, 2, z) projects to (u, v) = (x, -z).
    let objects = vec![
        // 0: line L1 from (0, 2, 0) -> (2, 2, 0), planar (0, 0) -> (2, 0)
        vec![0x00],
        // 1: line L2 from (0, 2, -2) -> (2, 2, -2), planar (0, 2) -> (2, 2)
        vec![0x00],
        // 2: v0 = (0, 2, 0) using 0x45 / 0x04 / 0x80 0x98
        vertex_obj_3d(0x45, 0x04, &[0x80, 0x98], &[0x00], &[0x02], &[0x00]),
        // 3: v1 = (2, 2, 0) using 0x45 / 0x00 / 0x80 0x98
        vertex_obj_3d(0x45, 0x00, &[0x80, 0x98], &[0x02], &[0x02], &[0x00]),
        // 4: v2 = (0, 2, -2) using 0x03 / 0x43 / 0x00 / 0x80 0x98
        vertex_obj_3d_tag(0x03, 0x43, 0x00, &[0x80, 0x98], &[0x00], &[0x02], &[0x82]),
        // 5: v3 = (2, 2, -2) using 0x03 / 0x40 / 0x04 / 0x80 0x86
        vertex_obj_3d_tag(0x03, 0x40, 0x04, &[0x80, 0x86], &[0x02], &[0x02], &[0x82]),
        // 6: off-plane vertex (2, 1, -2) — |delta.w| = 1.0 > plane_tol -> rejected
        vertex_obj_3d(0x45, 0x04, &[0x80, 0x98], &[0x02], &[0x01], &[0x82]),
        // 7..=11: internal endpoint bindings
        geo_constraint(
            &[0, 2],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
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
        geo_constraint(
            &[1, 6],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x0a, 0x01],
        ),
        // 12: Fixed on v1 (resolved through 3D world projection)
        geo_constraint(
            &[3],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 13: Fixed on off-plane vertex 6 -> must stay unread
        geo_constraint(
            &[6],
            0x45,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x13, 0x01],
        ),
        // 14: EqualDistance([v0, v1], [v2, v3])
        geo_constraint(
            &[2, 3, 4, 5],
            0x45,
            &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01, 0x01],
            [0x16, 0x08],
        ),
        // 15: Aligned Distance(v0, v2) = 2.0
        dim_constraint(&[2, 4], 0x45, &[0x02], [0x00, 0x01], [0x01, 0x16]),
        // 16: Sketch referencing 7..=15
        {
            let mut s = vec![0xe0, 0x18, 0x01, 0x10, 0x81, 0x01, 10];
            for idx in 7u16..=15u16 {
                s.extend_from_slice(&abs_ref(idx));
            }
            s
        },
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(16).unwrap();
    let l1 = test_line(0.0, 0.0, 2.0, 0.0);
    let l2 = test_line(0.0, 2.0, 2.0, 2.0);
    let geom_entities = BTreeMap::from([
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
    ]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 16,
            sketch_bytes,
            origin: Point3::new(0.0, 2.0, 0.0),
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(0.0, 1.0, 0.0),
            ],
            ref_entities: &BTreeSet::new(),
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    );
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 1);
    assert_eq!(parsed.vertices.len(), 4);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &ResolvedConstraintKind::Fixed(ResolvedConstraintOperand::Vertex(103)),
            &ResolvedConstraintKind::EqualDistance {
                first: [
                    ResolvedConstraintOperand::Vertex(102),
                    ResolvedConstraintOperand::Vertex(103),
                ],
                second: [
                    ResolvedConstraintOperand::Vertex(104),
                    ResolvedConstraintOperand::Vertex(105),
                ],
            },
            &ResolvedConstraintKind::Distance {
                a: ResolvedConstraintOperand::Vertex(102),
                b: ResolvedConstraintOperand::Vertex(104),
                along: DistanceDirection::Aligned,
                value: NonNegativeLength::new(2.0).unwrap(),
            },
        ]
    );
}

#[test]
fn parses_3d_vertex_pos_variants_and_rejects_bad_headers() {
    let v45_04 = vertex_obj_3d(0x45, 0x04, &[0x80, 0x98], &[0x01], &[0x02], &[0x81]);
    assert_eq!(
        parse_vertex_pos_3d(&v45_04, 1.0),
        Some(Point3::new(1.0, 2.0, -1.0))
    );

    let v45_00 = vertex_obj_3d(0x45, 0x00, &[0x80, 0x98], &[0x00], &[0x02], &[0x03]);
    assert_eq!(
        parse_vertex_pos_3d(&v45_00, 1.0),
        Some(Point3::new(0.0, 2.0, 0.5))
    );

    let v40_86 = vertex_obj_3d(0x40, 0x04, &[0x80, 0x86], &[0x02], &[0x00], &[0x04]);
    assert_eq!(
        parse_vertex_pos_3d(&v40_86, 25.4),
        Some(Point3::new(50.8, 0.0, 6.35))
    );

    let v03_45 = vertex_obj_3d_tag(0x03, 0x45, 0x04, &[0x80, 0x86], &[0x02], &[0x00], &[0x04]);
    assert_eq!(
        parse_vertex_pos_3d(&v03_45, 25.4),
        Some(Point3::new(50.8, 0.0, 6.35))
    );

    // Wrong prefix byte (0x02), wrong version byte (0x44), and missing 0x01 flag must be rejected.
    let bad_prefix = vertex_obj_3d_tag(0x02, 0x45, 0x04, &[0x80, 0x98], &[0x01], &[0x02], &[0x00]);
    assert_eq!(parse_vertex_pos_3d(&bad_prefix, 1.0), None);
    let bad_ver = vertex_obj_3d(0x44, 0x04, &[0x80, 0x98], &[0x01], &[0x02], &[0x00]);
    assert_eq!(parse_vertex_pos_3d(&bad_ver, 1.0), None);
    let mut bad_flag = vertex_obj_3d(0x45, 0x04, &[0x80, 0x98], &[0x01], &[0x02], &[0x00]);
    bad_flag[8] = 0x02;
    assert_eq!(parse_vertex_pos_3d(&bad_flag, 1.0), None);
}
