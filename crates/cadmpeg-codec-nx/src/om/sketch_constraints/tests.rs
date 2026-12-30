// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::{Angle, FinitePoint2, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::*;
use crate::om::model_objects::OmSectionSpan;

fn test_line(x1: f64, y1: f64, x2: f64, y2: f64) -> PlanarCurve {
    PlanarCurve::Line {
        start: FinitePoint2::new(Point2 { u: x1, v: y1 }).unwrap(),
        end: FinitePoint2::new(Point2 { u: x2, v: y2 }).unwrap(),
    }
}

fn test_circle(cx: f64, cy: f64, r: f64) -> PlanarCurve {
    PlanarCurve::Circle {
        center: FinitePoint2::new(Point2 { u: cx, v: cy }).unwrap(),
        radius: PositiveLength::new(r).unwrap(),
    }
}

fn test_point(x: f64, y: f64) -> PlanarCurve {
    PlanarCurve::Point(FinitePoint2::new(Point2 { u: x, v: y }).unwrap())
}

fn vertex_obj(x: u8, y: u8) -> Vec<u8> {
    let mut b = VERTEX_POS_MARKER.to_vec();
    b.push(x);
    b.push(y);
    b
}

fn dim_constraint_with_tag(
    refs: &[u16],
    version: u8,
    scalar: &[u8],
    flags: [u8; 2],
    code: [u8; 2],
    tag0: u8,
) -> Vec<u8> {
    let mut b = dim_constraint(refs, version, scalar, flags, code);
    b.push(tag0);
    b
}

fn build_model_table(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut section = vec![0u8; 15];
    // 4-byte zero sentinel at offset 16 (base_offset is 15).
    section.push(0);
    section.extend_from_slice(&0u32.to_le_bytes());

    let n = objects.len();
    let table_start = section.len();
    let table_bytes = (n + 1) * 4 + 4 + n * 4;
    section.resize(table_start + table_bytes, 0);

    let mut offsets = Vec::with_capacity(n + 1);
    for obj in objects {
        offsets.push(u32::try_from(section.len() - 15).unwrap());
        section.extend_from_slice(obj);
    }
    offsets.push(u32::try_from(section.len() - 15).unwrap());

    for (i, off) in offsets.iter().enumerate() {
        let pos = table_start + i * 4;
        section[pos..pos + 4].copy_from_slice(&off.to_le_bytes());
    }
    let count_pos = table_start + (n + 1) * 4;
    section[count_pos..count_pos + 4].copy_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
    for i in 0..n {
        let pos = count_pos + 4 + i * 4;
        let oid = u32::try_from(100 + i).unwrap();
        section[pos..pos + 4].copy_from_slice(&oid.to_le_bytes());
    }
    section
}

fn line_obj(p1: [u8; 3], p2: [u8; 3]) -> Vec<u8> {
    vec![
        0x04, 0x01, 0x03, 0x01, 0xc0, 0x40, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00, p1[0], p1[1],
        p1[2], p2[0], p2[1], p2[2],
    ]
}

fn abs_ref(index: u16) -> [u8; 2] {
    let [hi, lo] = index.to_be_bytes();
    [0x80 | (hi & 0x0f), lo]
}

fn geo_constraint(refs: &[u16], version: u8, prefix: &[u8], code: [u8; 2]) -> Vec<u8> {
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
    b.extend_from_slice(&[0x80, 0xf3, 0x03, 0x04, 0x01, 0xc0, version]);
    b.extend_from_slice(prefix);
    b.extend_from_slice(&code);
    b
}

fn dim_constraint(
    refs: &[u16],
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
    b.extend_from_slice(&[0xc4, 0x01, 0x0a, 0x61, 0x80, 0x00]);
    b.extend_from_slice(&[0x80, 0xf3, 0x04, 0x04, 0x01, 0xc0, version]);
    b.extend_from_slice(&[0x00, 0x00, 0x80, 0xd8, 0x01]);
    b.extend_from_slice(scalar);
    b.extend_from_slice(&flags);
    b.extend_from_slice(&code);
    b
}

#[test]
fn decodes_proven_geometric_and_dimensional_constraints() {
    let mut objects = vec![
        // 0: X reference line (along X)
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: Y reference line (along Y)
        line_obj([0x00, 0x00, 0x00], [0x00, 0x01, 0x00]),
        // 2: sketch line A (oid 102)
        line_obj([0x00, 0x00, 0x00], [0x02, 0x00, 0x00]),
        // 3: sketch line B (oid 103)
        line_obj([0x00, 0x00, 0x00], [0x00, 0x02, 0x00]),
        // 4: sketch circle C (oid 104)
        vec![0x00],
        // 5: sketch arc D (oid 105)
        vec![0x00],
    ];
    // 6: Horizontal (line 2 vs X ref 0)
    objects.push(geo_constraint(
        &[2, 0],
        0x45,
        &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
        [0x05, 0x03],
    ));
    // 7: Vertical (line 3 vs Y ref 1)
    objects.push(geo_constraint(
        &[3, 1],
        0x43,
        &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
        [0x05, 0x04],
    ));
    // 8: Parallel (line 2, line 3)
    objects.push(geo_constraint(
        &[2, 3],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x05, 0x05],
    ));
    // 9: Perpendicular (line 2, line 3)
    objects.push(geo_constraint(
        &[2, 3],
        0x45,
        &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
        [0x06, 0x06],
    ));
    // 10: Collinear (line 2, line 3)
    objects.push(geo_constraint(
        &[2, 3],
        0x45,
        &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
        [0x0a, 0x07],
    ));
    // 11: Tangent (line 2, circle 4)
    objects.push(geo_constraint(
        &[2, 4],
        0x45,
        &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
        [0x0b, 0x11],
    ));
    // 12: Equal (circle 4, arc 5)
    objects.push(geo_constraint(
        &[4, 5],
        0x45,
        &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
        [0x11, 0x09],
    ));
    // 13: Fixed (line 2)
    objects.push(geo_constraint(
        &[2],
        0x40,
        &[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01],
        [0x13, 0x01],
    ));
    // 14: Internal fixed ref axis (should be ignored silently)
    objects.push(geo_constraint(
        &[0],
        0x40,
        &[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01],
        [0x13, 0x01],
    ));
    // 15: Internal endpoint binding (0x0a, 0x01) (should be ignored silently)
    objects.push(geo_constraint(
        &[2, 4],
        0x40,
        &[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01],
        [0x0a, 0x01],
    ));
    // 16: Radius dim (circle 4, raw 2.0 * length_scale 25.4 = 50.8)
    objects.push(dim_constraint(
        &[4],
        0x40,
        &[0x02],
        [0x01, 0x01],
        [0x01, 0x08],
    ));
    // 17: Diameter dim (arc 5, raw 2.0 * 25.4 = 50.8)
    objects.push(dim_constraint(
        &[5],
        0x40,
        &[0x02],
        [0x01, 0x01],
        [0x09, 0x13],
    ));
    // 18: Angle dim (line 2 vs X ref 0, 0x50 0x54 0x00 0x00 => 20.0 degrees)
    objects.push(dim_constraint(
        &[2, 0],
        0x40,
        &[0x50, 0x54, 0x00, 0x00],
        [0x01, 0x01],
        [0x01, 0x04],
    ));
    // 19: Unknown dim code (must increment unread_count)
    objects.push(dim_constraint(
        &[2, 3],
        0x40,
        &[0x02],
        [0x01, 0x01],
        [0x01, 0x16],
    ));

    // 20: Sketch object referencing constraints 6..=19
    let mut sketch = vec![0xe0, 0x18, 0x01, 0x10, 0x81, 0x01, 15];
    for c_idx in 6u16..=19u16 {
        sketch.extend_from_slice(&abs_ref(c_idx));
    }
    let sketch_idx = objects.len();
    objects.push(sketch);

    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(sketch_idx).unwrap();
    let ref_entities = BTreeSet::from([0usize, 1usize]);
    let c_l2 = test_line(0.0, 0.0, 2.0, 0.0);
    let c_l3 = test_line(0.0, 0.0, 0.0, 2.0);
    let c_c4 = test_circle(0.0, 2.0, 2.0);
    let c_c5 = test_circle(5.0, 5.0, 2.0);
    let geom_entities = BTreeMap::from([
        (
            2usize,
            GeomEntityEntry {
                object_id: 102u32,
                kind: GeomEntityKind::Line,
                curve: &c_l2,
            },
        ),
        (
            3usize,
            GeomEntityEntry {
                object_id: 103u32,
                kind: GeomEntityKind::Line,
                curve: &c_l3,
            },
        ),
        (
            4usize,
            GeomEntityEntry {
                object_id: 104u32,
                kind: GeomEntityKind::Circular,
                curve: &c_c4,
            },
        ),
        (
            5usize,
            GeomEntityEntry {
                object_id: 105u32,
                kind: GeomEntityKind::Circular,
                curve: &c_c5,
            },
        ),
    ]);
    let basis = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let tolerances = Tolerances::default();

    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: sketch_idx,
            sketch_bytes,
            basis,
            ref_entities: &ref_entities,
            geom_entities: &geom_entities,
            length_scale: 25.4,
            tolerances: &tolerances,
        },
    );
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 1);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(kinds.len(), 11);
    assert_eq!(kinds[0], &ResolvedConstraintKind::Horizontal(102));
    assert_eq!(kinds[1], &ResolvedConstraintKind::Vertical(103));
    assert_eq!(kinds[2], &ResolvedConstraintKind::Parallel(102, 103));
    assert_eq!(kinds[3], &ResolvedConstraintKind::Perpendicular(102, 103));
    assert_eq!(kinds[4], &ResolvedConstraintKind::Collinear(102, 103));
    assert_eq!(kinds[5], &ResolvedConstraintKind::Tangent(102, 104));
    assert_eq!(kinds[6], &ResolvedConstraintKind::Equal(104, 105));
    assert_eq!(
        kinds[7],
        &ResolvedConstraintKind::Fixed(ResolvedConstraintOperand::Entity(102))
    );
    assert_eq!(
        kinds[8],
        &ResolvedConstraintKind::Radial {
            object_id: 104,
            diameter: false,
            value: PositiveLength::new(50.8).unwrap(),
        }
    );
    assert_eq!(
        kinds[9],
        &ResolvedConstraintKind::Radial {
            object_id: 105,
            diameter: true,
            value: PositiveLength::new(50.8).unwrap(),
        }
    );
    assert_eq!(
        kinds[10],
        &ResolvedConstraintKind::Angle {
            a: ResolvedConstraintOperand::Entity(102),
            b: ResolvedConstraintOperand::FrameXAxis,
            value: Angle::new(20.0_f64.to_radians()).unwrap(),
        }
    );
}

#[test]
fn rejects_mismatched_operand_kinds_and_non_positive_radii() {
    let objects = vec![
        // 0: X reference line
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: Y reference line
        line_obj([0x00, 0x00, 0x00], [0x00, 0x01, 0x00]),
        // 2: sketch line A (oid 102)
        line_obj([0x00, 0x00, 0x00], [0x02, 0x00, 0x00]),
        // 3: sketch circle C (oid 103)
        vec![0x00],
        // 4: Horizontal on Y reference line (wrong axis)
        geo_constraint(
            &[2, 1],
            0x45,
            &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
            [0x05, 0x03],
        ),
        // 5: Equal between line and circle (mismatched kinds)
        geo_constraint(
            &[2, 3],
            0x45,
            &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
            [0x11, 0x09],
        ),
        // 6: Radius dim with zero value
        dim_constraint(&[3], 0x40, &[0x00], [0x01, 0x01], [0x01, 0x08]),
        // 7: Angle dim between two frame axes
        dim_constraint(
            &[0, 1],
            0x40,
            &[0x50, 0x54, 0x00, 0x00],
            [0x01, 0x01],
            [0x01, 0x04],
        ),
        // 8: Parallel on same line twice
        geo_constraint(
            &[2, 2],
            0x40,
            &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
            [0x05, 0x05],
        ),
        // 9: Point entity (oid 109) and Tangent referencing point (must be unread)
        vec![0x00],
        geo_constraint(
            &[9, 3],
            0x45,
            &[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01],
            [0x0b, 0x11],
        ),
        // 11: Sketch referencing 4..=8 and 10 (plus duplicate 4)
        vec![
            0xe0,
            0x18,
            0x01,
            0x10,
            0x81,
            0x01,
            8,
            abs_ref(4)[0],
            abs_ref(4)[1],
            abs_ref(4)[0],
            abs_ref(4)[1],
            abs_ref(5)[0],
            abs_ref(5)[1],
            abs_ref(6)[0],
            abs_ref(6)[1],
            abs_ref(7)[0],
            abs_ref(7)[1],
            abs_ref(8)[0],
            abs_ref(8)[1],
            abs_ref(10)[0],
            abs_ref(10)[1],
        ],
    ];
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(11).unwrap();
    let ref_entities = BTreeSet::from([0usize, 1usize]);
    let c_l2 = test_line(0.0, 0.0, 2.0, 0.0);
    let c_c3 = test_circle(0.0, 0.0, 1.0);
    let c_p9 = test_point(1.0, 1.0);
    let geom_entities = BTreeMap::from([
        (
            2usize,
            GeomEntityEntry {
                object_id: 102u32,
                kind: GeomEntityKind::Line,
                curve: &c_l2,
            },
        ),
        (
            3usize,
            GeomEntityEntry {
                object_id: 103u32,
                kind: GeomEntityKind::Circular,
                curve: &c_c3,
            },
        ),
        (
            9usize,
            GeomEntityEntry {
                object_id: 109u32,
                kind: GeomEntityKind::Point,
                curve: &c_p9,
            },
        ),
    ]);
    let basis = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let tolerances = Tolerances::default();

    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 11,
            sketch_bytes,
            basis,
            ref_entities: &ref_entities,
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &tolerances,
        },
    );
    assert!(parsed.list_decoded);
    assert!(parsed.constraints.is_empty());
    // Duplicate target index 4 is deduplicated before counting.
    assert_eq!(parsed.unread_count, 6);
}

#[test]
fn decodes_widened_prefixes_concentric_coincident_and_distance_constraints() {
    let mut objects = vec![
        // 0: X reference line
        line_obj([0x00, 0x00, 0x00], [0x01, 0x00, 0x00]),
        // 1: Y reference line
        line_obj([0x00, 0x00, 0x00], [0x00, 0x01, 0x00]),
        // 2: line L1 (0,0) -> (2,0) (oid 102)
        line_obj([0x00, 0x00, 0x00], [0x02, 0x00, 0x00]),
        // 3: circle C1 center (0,0) r=1 (oid 103)
        vec![0x00],
        // 4: circle C2 center (0,0) r=2 (oid 104)
        vec![0x00],
        // 5: line L2 (0,2) -> (2,2) (oid 105)
        line_obj([0x00, 0x02, 0x00], [0x02, 0x02, 0x00]),
        // 6: vertex V_l1_start at (0,0) (oid 106)
        vertex_obj(0x00, 0x00),
        // 7: vertex V_l1_end at (2,0) (oid 107)
        vertex_obj(0x02, 0x00),
        // 8: vertex V_c1_center (no pos needed for 0x07,0x01!) (oid 108)
        vec![0x00],
        // 9: vertex V_l2_start at (0,2) (oid 109)
        vertex_obj(0x00, 0x02),
    ];
    // 10: bind V_l1_start (6) to L1 (2) with 0x00,0x00,0x03,0x02 prefix
    objects.push(geo_constraint(
        &[2, 6],
        0x40,
        &[0x00, 0x00, 0x03, 0x02, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 11: bind V_l1_end (7) to L1 (2)
    objects.push(geo_constraint(
        &[2, 7],
        0x40,
        &[0x00, 0x00, 0x03, 0x06, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 12: bind V_c1_center (8) to C1 (3)
    objects.push(geo_constraint(
        &[3, 8],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x07, 0x01],
    ));
    // 13: bind V_l2_start (9) to L2 (5)
    objects.push(geo_constraint(
        &[5, 9],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 14: Horizontal with widened 0x04,0x00,0x65,0x40 prefix
    objects.push(geo_constraint(
        &[2, 0],
        0x43,
        &[0x04, 0x00, 0x65, 0x40, 0x00, 0x00, 0x01],
        [0x05, 0x03],
    ));
    // 15: Concentric (C1, C2)
    objects.push(geo_constraint(
        &[3, 4],
        0x45,
        &[0x04, 0x00, 0x65, 0x42, 0x00, 0x00, 0x01],
        [0x07, 0x0d],
    ));
    // 16: Fixed with 0x00,0x00,0x01,0x02 prefix
    objects.push(geo_constraint(
        &[2],
        0x40,
        &[0x00, 0x00, 0x01, 0x02, 0x00, 0x00, 0x01, 0x01],
        [0x13, 0x01],
    ));
    // 17: Coincident (V_l1_start, V_c1_center)
    objects.push(geo_constraint(
        &[6, 8],
        0x40,
        &[0x04, 0x00, 0x65, 0x16, 0x00, 0x00, 0x01],
        [0x0a, 0x0c],
    ));
    // 18: PointOnCurve (V_l1_end on L1)
    objects.push(geo_constraint(
        &[7, 2],
        0x40,
        &[0x04, 0x00, 0x65, 0x07, 0x00, 0x00, 0x01],
        [0x0a, 0x0f],
    ));
    // 19: Distance pt-pt (V_l1_start, V_l1_end) = 2.0 via (0x01,0x01)+tag 0x16
    objects.push(dim_constraint_with_tag(
        &[6, 7],
        0x40,
        &[0x02],
        [0x00, 0x01],
        [0x01, 0x01],
        0x16,
    ));
    // 20: Distance ln-pt (L1, V_l2_start) = 2.0 via (0x01,0x17)
    objects.push(dim_constraint(
        &[2, 9],
        0x40,
        &[0x02],
        [0x00, 0x01],
        [0x01, 0x17],
    ));
    // 21: Horizontal distance (V_l1_start, V_l1_end, X ref) = 2.0 via (0x01,0x03)+tag 0x14
    objects.push(dim_constraint_with_tag(
        &[6, 7, 0],
        0x40,
        &[0x02],
        [0x00, 0x01],
        [0x01, 0x03],
        0x14,
    ));
    // 22: Vertical distance (V_l1_start, V_l2_start, Y ref) = 2.0 via (0x03,0x15)
    objects.push(dim_constraint(
        &[6, 9, 1],
        0x40,
        &[0x02],
        [0x00, 0x01],
        [0x03, 0x15],
    ));
    // 23: Rejected wrong distance (V_l1_start, V_l1_end) = 1.0 (must stay unread!)
    objects.push(dim_constraint(
        &[6, 7],
        0x40,
        &[0x01],
        [0x00, 0x01],
        [0x01, 0x16],
    ));
    // 24: Decoded Collinear under 0x04,0x00,0x80,0xd8 prefix
    objects.push(geo_constraint(
        &[2, 5],
        0x40,
        &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
        [0x0a, 0x07],
    ));
    // 25: Rejected non-coincident Concentric (C1 at (0,0) vs C3 at (5,0))
    let c3_idx = objects.len();
    objects.push(vec![0x00]);
    objects.push(geo_constraint(
        &[3, u16::try_from(c3_idx).unwrap()],
        0x45,
        &[0x04, 0x00, 0x65, 0x42, 0x00, 0x00, 0x01],
        [0x07, 0x0d],
    ));

    // Sketch referencing constraints 10..=24 and 26
    let mut sketch = vec![0xe0, 0x18, 0x01, 0x10, 0x81, 0x01, 17];
    for c_idx in 10u16..=24u16 {
        sketch.extend_from_slice(&abs_ref(c_idx));
    }
    sketch.extend_from_slice(&abs_ref(26));
    let sketch_idx = objects.len();
    objects.push(sketch);

    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(sketch_idx).unwrap();
    let ref_entities = BTreeSet::from([0usize, 1usize]);
    let c_l1 = test_line(0.0, 0.0, 2.0, 0.0);
    let c_c1 = test_circle(0.0, 0.0, 1.0);
    let c_c2 = test_circle(0.0, 0.0, 2.0);
    let c_l2 = test_line(0.0, 2.0, 2.0, 2.0);
    let c_c3 = test_circle(5.0, 0.0, 1.0);
    let geom_entities = BTreeMap::from([
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Line,
                curve: &c_l1,
            },
        ),
        (
            3usize,
            GeomEntityEntry {
                object_id: 103,
                kind: GeomEntityKind::Circular,
                curve: &c_c1,
            },
        ),
        (
            4usize,
            GeomEntityEntry {
                object_id: 104,
                kind: GeomEntityKind::Circular,
                curve: &c_c2,
            },
        ),
        (
            5usize,
            GeomEntityEntry {
                object_id: 105,
                kind: GeomEntityKind::Line,
                curve: &c_l2,
            },
        ),
        (
            c3_idx,
            GeomEntityEntry {
                object_id: 125,
                kind: GeomEntityKind::Circular,
                curve: &c_c3,
            },
        ),
    ]);
    let basis = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let tolerances = Tolerances::default();

    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: sketch_idx,
            sketch_bytes,
            basis,
            ref_entities: &ref_entities,
            geom_entities: &geom_entities,
            length_scale: 1.0,
            tolerances: &tolerances,
        },
    );
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 2);
    assert_eq!(parsed.vertices.len(), 4);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(kinds.len(), 10);
    assert_eq!(kinds[0], &ResolvedConstraintKind::Horizontal(102));
    assert_eq!(kinds[1], &ResolvedConstraintKind::Concentric(103, 104));
    assert_eq!(
        kinds[2],
        &ResolvedConstraintKind::Fixed(ResolvedConstraintOperand::Entity(102))
    );
    assert_eq!(
        kinds[3],
        &ResolvedConstraintKind::Coincident(
            ResolvedConstraintOperand::Vertex(106),
            ResolvedConstraintOperand::Vertex(108),
        )
    );
    assert_eq!(
        kinds[4],
        &ResolvedConstraintKind::Coincident(
            ResolvedConstraintOperand::Vertex(107),
            ResolvedConstraintOperand::Entity(102),
        )
    );
    assert_eq!(
        kinds[5],
        &ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Vertex(106),
            b: ResolvedConstraintOperand::Vertex(107),
            along: DistanceDirection::Aligned,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
    assert_eq!(
        kinds[6],
        &ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Entity(102),
            b: ResolvedConstraintOperand::Vertex(109),
            along: DistanceDirection::Aligned,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
    assert_eq!(
        kinds[7],
        &ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Vertex(106),
            b: ResolvedConstraintOperand::Vertex(107),
            along: DistanceDirection::Horizontal,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
    assert_eq!(
        kinds[8],
        &ResolvedConstraintKind::Distance {
            a: ResolvedConstraintOperand::Vertex(106),
            b: ResolvedConstraintOperand::Vertex(109),
            along: DistanceDirection::Vertical,
            value: NonNegativeLength::new(2.0).unwrap(),
        }
    );
}

#[test]
fn rigid_2d_transform_resolves_reoriented_sketch_vertices() {
    // Line L1 goes (0,0) -> (0,2) in sketch space; vertices stored rotated by -90 deg: (0,0) and (2,0).
    let mut objects = vec![
        // 0: line L1
        vec![0x00],
        // 1: vertex V_start in solver coords (0, 0)
        vertex_obj(0x00, 0x00),
        // 2: vertex V_end in solver coords (2, 0)
        vertex_obj(0x02, 0x00),
    ];
    // 3: bind V_start
    objects.push(geo_constraint(
        &[0, 1],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 4: bind V_end
    objects.push(geo_constraint(
        &[0, 2],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 5: Distance (V_start, V_end) = 2.0
    objects.push(dim_constraint(
        &[1, 2],
        0x40,
        &[0x02],
        [0x00, 0x01],
        [0x01, 0x16],
    ));
    // 6: Sketch referencing 3, 4, 5
    objects.push(vec![
        0xe0,
        0x18,
        0x01,
        0x10,
        0x81,
        0x01,
        4,
        abs_ref(3)[0],
        abs_ref(3)[1],
        abs_ref(4)[0],
        abs_ref(4)[1],
        abs_ref(5)[0],
        abs_ref(5)[1],
    ]);
    let section = build_model_table(&objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(6).unwrap();
    let c_l1 = test_line(0.0, 0.0, 0.0, 2.0);
    let geom_entities = BTreeMap::from([(
        0usize,
        GeomEntityEntry {
            object_id: 100,
            kind: GeomEntityKind::Line,
            curve: &c_l1,
        },
    )]);
    let parsed = parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index: 6,
            sketch_bytes,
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
    assert_eq!(parsed.unread_count, 0);
    assert_eq!(parsed.constraints.len(), 1);
    assert_eq!(parsed.vertices.len(), 2);
}

#[derive(Clone, Copy)]
struct DimTail<'a> {
    version: u8,
    prefix: &'a [u8],
    scalar: &'a [u8],
    flags: [u8; 2],
    code: [u8; 2],
}

fn dim_constraint_with_dim_ref(
    refs: &[u16],
    dim_ref: u16,
    gap: &[u8],
    tail: DimTail<'_>,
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
    b.extend_from_slice(&abs_ref(dim_ref));
    b.extend_from_slice(gap);
    b.extend_from_slice(&[0x04, 0x01, 0xc0, tail.version]);
    b.extend_from_slice(tail.prefix);
    b.extend_from_slice(tail.scalar);
    b.extend_from_slice(&tail.flags);
    b.extend_from_slice(&tail.code);
    b
}

fn dim_obj_with_value(scalar: &[u8]) -> Vec<u8> {
    let mut b = vec![0xaa, 0xbb];
    b.extend_from_slice(&DIM_OBJ_VALUE_MARKER);
    b.extend_from_slice(scalar);
    b.extend_from_slice(&[0xff, 0x00]);
    b
}

fn run_parse(
    objects: &[Vec<u8>],
    sketch_index: usize,
    geom_entities: &BTreeMap<usize, GeomEntityEntry<'_>>,
    ref_entities: &BTreeSet<usize>,
) -> ParsedSketchConstraints {
    let section = build_model_table(objects);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 0,
        bytes: &section,
    })
    .unwrap();
    let (sketch_bytes, _) = table.object(sketch_index).unwrap();
    parse_sketch_constraints(
        &table,
        &SketchConstraintInput {
            sketch_index,
            sketch_bytes,
            basis: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ],
            ref_entities,
            geom_entities,
            length_scale: 1.0,
            tolerances: &Tolerances::default(),
        },
    )
}

fn sketch_obj_listing(constraint_indices: &[u16]) -> Vec<u8> {
    let mut b = vec![
        0xe0,
        0x18,
        0x01,
        0x10,
        0x81,
        0x01,
        u8::try_from(constraint_indices.len() + 1).unwrap(),
    ];
    for &idx in constraint_indices {
        b.extend_from_slice(&abs_ref(idx));
    }
    b
}

#[test]
fn decodes_model_ref_0x91_packed_token() {
    let raw = [0x91_u8, 0x80, 0x17];
    let mut at = 0_usize;
    assert_eq!(
        read_model_ref(&raw, &mut at, 0),
        Some(ModelRef::Index(98_327))
    );
    assert_eq!(at, 3);
}

#[test]
fn decodes_equal_distance_fixed_vertex_p80d8_and_internal_triple_binding() {
    let mut objects = vec![
        // 0: line L1 (0,0)-(2,0)
        vec![0x00],
        // 1: line L2 (0,2)-(2,2)
        vec![0x00],
        // 2: line L3 (0,0)-(1,2)
        vec![0x00],
        // 3: v0 (0,0) on L1
        vertex_obj(0x00, 0x00),
        // 4: v1 (2,0) on L1
        vertex_obj(0x02, 0x00),
        // 5: v2 (0,2) on L2
        vertex_obj(0x00, 0x02),
        // 6: v3 (2,2) on L2
        vertex_obj(0x02, 0x02),
        // 7: v4 (1,2) on L3 — equidistant from v0 (0,0) and v1 (2,0), NOT midpoint
        vertex_obj(0x01, 0x02),
    ];
    // 8..=12: internal bindings
    objects.push(geo_constraint(
        &[0, 3],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    objects.push(geo_constraint(
        &[0, 4],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    objects.push(geo_constraint(
        &[1, 5],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    objects.push(geo_constraint(
        &[1, 6],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    objects.push(geo_constraint(
        &[2, 7],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 13: (0x16, 0x08) via 04 00 80 d8 02 00 00 01 01 — EqualDistance([v0,v1],[v2,v3])
    objects.push(geo_constraint(
        &[3, 4, 5, 6],
        0x40,
        &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01, 0x01],
        [0x16, 0x08],
    ));
    // 14: (0x15, 0x10) via 04 00 80 d8 02 00 00 01 — EqualDistance([v0,v4],[v1,v4])
    objects.push(geo_constraint(
        &[3, 4, 7],
        0x40,
        &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
        [0x15, 0x10],
    ));
    // 15: (0x13, 0x01) Fixed on resolved vertex v4 (oid 107)
    objects.push(geo_constraint(
        &[7],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x13, 0x01],
    ));
    // 16: (0x15, 0x01) with mismatched curve owners -> must remain unread
    objects.push(geo_constraint(
        &[3, 4, 7],
        0x40,
        &[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01],
        [0x15, 0x01],
    ));
    // 17: (0x0a, 0x07) Collinear via 04 00 80 d8 02 00 00 01
    objects.push(geo_constraint(
        &[0, 1],
        0x40,
        &[0x04, 0x00, 0x80, 0xd8, 0x02, 0x00, 0x00, 0x01],
        [0x0a, 0x07],
    ));
    // 18: v5 (1,0) bound to L1 for internal (0x15, 0x01) triple binding
    objects.push(vertex_obj(0x01, 0x00));
    objects.push(geo_constraint(
        &[0, 18],
        0x40,
        &[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01],
        [0x0a, 0x01],
    ));
    // 20: (0x15, 0x01) all three vertices share curve L1 -> Internal
    objects.push(geo_constraint(
        &[3, 4, 18],
        0x40,
        &[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01],
        [0x15, 0x01],
    ));
    // 21: Sketch
    objects.push(sketch_obj_listing(&[
        8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 20,
    ]));

    let c1 = test_line(0.0, 0.0, 2.0, 0.0);
    let c2 = test_line(0.0, 2.0, 2.0, 2.0);
    let c3 = test_line(0.0, 0.0, 1.0, 2.0);
    let geom_entities = BTreeMap::from([
        (
            0usize,
            GeomEntityEntry {
                object_id: 100,
                kind: GeomEntityKind::Line,
                curve: &c1,
            },
        ),
        (
            1usize,
            GeomEntityEntry {
                object_id: 101,
                kind: GeomEntityKind::Line,
                curve: &c2,
            },
        ),
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Line,
                curve: &c3,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 21, &geom_entities, &BTreeSet::new());
    assert!(parsed.list_decoded);
    // Only constraint 16 (mismatched (0x15, 0x01)) stays unread.
    assert_eq!(parsed.unread_count, 1);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &ResolvedConstraintKind::EqualDistance {
                first: [
                    ResolvedConstraintOperand::Vertex(103),
                    ResolvedConstraintOperand::Vertex(104),
                ],
                second: [
                    ResolvedConstraintOperand::Vertex(105),
                    ResolvedConstraintOperand::Vertex(106),
                ],
            },
            &ResolvedConstraintKind::EqualDistance {
                first: [
                    ResolvedConstraintOperand::Vertex(103),
                    ResolvedConstraintOperand::Vertex(107),
                ],
                second: [
                    ResolvedConstraintOperand::Vertex(104),
                    ResolvedConstraintOperand::Vertex(107),
                ],
            },
            &ResolvedConstraintKind::Fixed(ResolvedConstraintOperand::Vertex(107)),
            &ResolvedConstraintKind::Collinear(100, 101),
        ]
    );
    assert_eq!(parsed.vertices.len(), 5);
}

#[test]
fn decodes_alt_dim_prefixes_from_dim_object_value_and_rejects_bad_markers() {
    let mut objects = vec![
        // 0: circle radius = 1.0 (diameter = 2.0)
        vec![0x00],
        // 1: line L1 (0,0)-(2,0)
        vec![0x00],
        // 2: line L2 (0,0)-(0,2)
        vec![0x00],
        // 3: dim_obj with value 1.0 (radius)
        dim_obj_with_value(&[0x01]),
        // 4: dim_obj with value 2.0 (diameter)
        dim_obj_with_value(&[0x02]),
        // 5: dim_obj with value 90.0 degrees
        dim_obj_with_value(&[0x30, 0x76, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00]),
        // 6: dim_obj missing marker
        vec![0xaa, 0xbb, 0x01],
        // 7: dim_obj with duplicated marker
        {
            let mut d = dim_obj_with_value(&[0x01]);
            d.extend_from_slice(&DIM_OBJ_VALUE_MARKER);
            d.push(0x01);
            d
        },
        // 8: dim_obj with mismatched radius (0.5 != 1.0)
        dim_obj_with_value(&[0x03]),
    ];
    // 9: 00 00 03 01 radius with stale inline scalar (0.5) -> active 1.0 from dim_obj 3
    objects.push(dim_constraint_with_dim_ref(
        &[0],
        3,
        &[0x80, 0xf3, 0x04],
        DimTail {
            version: 0x45,
            prefix: &DIM_ALT_PREFIX_03,
            scalar: &[0x03],
            flags: [0x00, 0x01],
            code: [0x08, 0x12],
        },
    ));
    // 10: 00 00 65 01 diameter with stale inline scalar (0.5) -> active 2.0 from dim_obj 4
    objects.push(dim_constraint_with_dim_ref(
        &[0],
        4,
        &[0x80, 0xf3, 0x04],
        DimTail {
            version: 0x40,
            prefix: &DIM_ALT_PREFIX_65,
            scalar: &[0x03],
            flags: [0x00, 0x01],
            code: [0x09, 0x13],
        },
    ));
    // 11: 04 00 65 02 angle with 9-byte gap -> active 90 deg from dim_obj 5
    objects.push(dim_constraint_with_dim_ref(
        &[1, 2],
        5,
        &[0xa1, 0x8a, 0xa1, 0xf1, 0x01, 0x1d, 0x80, 0xf3, 0x04],
        DimTail {
            version: 0x43,
            prefix: &[0x04, 0x00, 0x65, 0x02],
            scalar: &[0x03],
            flags: [0x00, 0x01],
            code: [0x04, 0x18],
        },
    ));
    // 12: missing marker -> unread
    objects.push(dim_constraint_with_dim_ref(
        &[0],
        6,
        &[0x80, 0xf3, 0x04],
        DimTail {
            version: 0x45,
            prefix: &DIM_ALT_PREFIX_03,
            scalar: &[0x01],
            flags: [0x00, 0x01],
            code: [0x08, 0x12],
        },
    ));
    // 13: duplicated marker -> unread
    objects.push(dim_constraint_with_dim_ref(
        &[0],
        7,
        &[0x80, 0xf3, 0x04],
        DimTail {
            version: 0x45,
            prefix: &DIM_ALT_PREFIX_03,
            scalar: &[0x01],
            flags: [0x00, 0x01],
            code: [0x08, 0x12],
        },
    ));
    // 14: mismatched value -> unread
    objects.push(dim_constraint_with_dim_ref(
        &[0],
        8,
        &[0x80, 0xf3, 0x04],
        DimTail {
            version: 0x45,
            prefix: &DIM_ALT_PREFIX_03,
            scalar: &[0x01],
            flags: [0x00, 0x01],
            code: [0x08, 0x12],
        },
    ));
    // 15: Sketch
    objects.push(sketch_obj_listing(&[9, 10, 11, 12, 13, 14]));

    let c0 = test_circle(0.0, 0.0, 1.0);
    let c1 = test_line(0.0, 0.0, 2.0, 0.0);
    let c2 = test_line(0.0, 0.0, 0.0, 2.0);
    let geom_entities = BTreeMap::from([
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
                kind: GeomEntityKind::Line,
                curve: &c1,
            },
        ),
        (
            2usize,
            GeomEntityEntry {
                object_id: 102,
                kind: GeomEntityKind::Line,
                curve: &c2,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 15, &geom_entities, &BTreeSet::new());
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 3);
    let kinds: Vec<_> = parsed.constraints.iter().map(|c| &c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &ResolvedConstraintKind::Radial {
                object_id: 100,
                diameter: false,
                value: PositiveLength::new(1.0).unwrap(),
            },
            &ResolvedConstraintKind::Radial {
                object_id: 100,
                diameter: true,
                value: PositiveLength::new(2.0).unwrap(),
            },
            &ResolvedConstraintKind::Angle {
                a: ResolvedConstraintOperand::Entity(101),
                b: ResolvedConstraintOperand::Entity(102),
                value: Angle::new(90.0_f64.to_radians()).unwrap(),
            },
        ]
    );
}

#[test]
fn entity_refs_ignore_trailing_list_marker_and_reject_null_after_owner() {
    let geo_tail = [
        0x80, 0xf3, 0x03, 0x04, 0x01, 0xc0, 0x40, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01,
        0x13, 0x01,
    ];

    // Real ENT_ONE_MARKER sits immediately after OWNER_MARKER (target = line 0),
    // while ENT_LIST_MARKER bytes appear later in the payload tail (target = line 1).
    let mut after_owner_one = vec![0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00];
    after_owner_one.extend_from_slice(&ENT_ONE_MARKER);
    after_owner_one.extend_from_slice(&abs_ref(0));
    after_owner_one.extend_from_slice(&geo_tail);
    after_owner_one.extend_from_slice(&ENT_LIST_MARKER);
    after_owner_one.push(2);
    after_owner_one.extend_from_slice(&abs_ref(1));

    // No entity refs before or immediately after OWNER_MARKER; trailing marker is ignored.
    let mut trailing_only = vec![0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00];
    trailing_only.extend_from_slice(&geo_tail);
    trailing_only.extend_from_slice(&ENT_LIST_MARKER);
    trailing_only.push(2);
    trailing_only.extend_from_slice(&abs_ref(0));

    // Null model ref (0xff) immediately after OWNER_MARKER is rejected.
    let mut null_after_owner = vec![0xe0, 0x38, 0x01, 0x10, 0x81, 0x80, 0x00];
    null_after_owner.extend_from_slice(&ENT_LIST_MARKER);
    null_after_owner.extend_from_slice(&[2, 0xff]);
    null_after_owner.extend_from_slice(&geo_tail);

    let mut sketch = SKETCH_CONSTRAINTS_MARKER.to_vec();
    sketch.push(4);
    for idx in [2_u16, 3, 4] {
        sketch.extend_from_slice(&abs_ref(idx));
    }
    let objects = vec![
        line_obj([0, 0, 0], [1, 0, 0]),
        line_obj([0, 1, 0], [1, 1, 0]),
        after_owner_one,
        trailing_only,
        null_after_owner,
        sketch,
    ];
    let l0 = test_line(0.0, 0.0, 1.0, 0.0);
    let l1 = test_line(0.0, 1.0, 1.0, 1.0);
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
                kind: GeomEntityKind::Line,
                curve: &l1,
            },
        ),
    ]);
    let parsed = run_parse(&objects, 5, &geom_entities, &BTreeSet::new());
    assert!(parsed.list_decoded);
    assert_eq!(parsed.unread_count, 2);
    assert_eq!(parsed.constraints.len(), 1);
    assert_eq!(
        parsed.constraints[0].kind,
        ResolvedConstraintKind::Fixed(ResolvedConstraintOperand::Entity(100))
    );
}
