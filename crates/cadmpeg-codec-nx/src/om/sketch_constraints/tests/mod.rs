// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::*;
use crate::om::model_objects::OmSectionSpan;
mod extended;
mod point_vertices;
mod ref_vertices;
mod symmetric;
mod wave14;
mod world_vertices;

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
    vec![
        0x04, 0x01, 0xc0, 0x40, 0x04, 0x00, 0x80, 0x86, 0x01, x, y, 0x00,
    ]
}

fn vertex_obj_3d_tag(
    prefix: u8,
    ver: u8,
    lead: u8,
    schema: &[u8],
    x: &[u8],
    y: &[u8],
    z: &[u8],
) -> Vec<u8> {
    let mut b = vec![prefix, 0x01, 0xc0, ver, lead, 0x00];
    b.extend_from_slice(schema);
    b.push(0x01);
    b.extend_from_slice(x);
    b.extend_from_slice(y);
    b.extend_from_slice(z);
    b
}

fn vertex_obj_3d(ver: u8, lead: u8, schema: &[u8], x: &[u8], y: &[u8], z: &[u8]) -> Vec<u8> {
    vertex_obj_3d_tag(0x04, ver, lead, schema, x, y, z)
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
    // 4-byte zero sentinel at offset 16. The places count from byte 12.
    section.push(0);
    section.extend_from_slice(&0u32.to_le_bytes());

    let n = objects.len();
    let table_start = section.len();
    let table_bytes = (n + 1) * 4 + 4 + n * 4;
    section.resize(table_start + table_bytes, 0);

    let mut offsets = Vec::with_capacity(n + 1);
    for obj in objects {
        offsets.push(u32::try_from(section.len() - 12).unwrap());
        section.extend_from_slice(obj);
    }
    offsets.push(u32::try_from(section.len() - 12).unwrap());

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
            origin: Point3::new(0.0, 0.0, 0.0),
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
            origin: Point3::new(0.0, 0.0, 0.0),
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
