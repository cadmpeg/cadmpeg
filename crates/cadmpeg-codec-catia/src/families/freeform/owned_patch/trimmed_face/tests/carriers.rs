// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use crate::wire::bytes::AllocationReferenceEncoding;
use crate::wire::records::consolidated_records;

fn frame(bytes: &mut Vec<u8>, class: u8, payload: &[u8]) {
    bytes.extend([
        0xb2,
        0x03,
        class,
        u8::try_from(payload.len()).expect("short payload"),
        5,
    ]);
    bytes.extend_from_slice(payload);
}

fn chamfer_stream() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut plane = vec![0x84, 0x00];
    for value in [
        1.0_f64, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -2.0, 2.0, -3.0, 3.0,
    ] {
        plane.extend(value.to_le_bytes());
    }
    frame(&mut bytes, 0x27, &plane);
    for reference in [0x05, 0x09] {
        let mut offset = vec![reference, reference];
        offset.extend(0.0_f64.to_le_bytes());
        offset.push(0x15);
        for value in [-2.0_f64, 2.0, -3.0, 3.0] {
            offset.extend(value.to_le_bytes());
        }
        frame(&mut bytes, 0x30, &offset);
    }
    for _ in 0..2 {
        let mut line = vec![0x05, 0x0d];
        line.extend(0.0_f64.to_le_bytes());
        frame(&mut bytes, 0x18, &line);
    }
    let mut chamfer = vec![
        0x85, 0x15, 0x11, 0x0d, 0x09, 0x05, 0x09, 0x01, 0x01, 0x05, 0x05, 0x0d,
    ];
    chamfer.extend(1.0_f64.to_le_bytes());
    chamfer.extend(1.0_f64.to_le_bytes());
    frame(&mut bytes, 0x3b, &chamfer);
    bytes
}

/// The point of the surface of record `index` at the stored parameters `uv`.
fn carrier_point(bytes: &[u8], index: usize, uv: [f64; 2]) -> Option<Point3> {
    let records = consolidated_records(bytes);
    let source = Source {
        bytes,
        records: &records,
        resolve: |index: usize, reference: AllocationReference| {
            let value = usize::try_from(reference.value).ok()?;
            match reference.encoding {
                AllocationReferenceEncoding::OwnedChild => index.checked_add(1)?.checked_add(value),
                AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                _ => None,
            }
        },
        physical: Some,
        tensors: &BTreeMap::new(),
        rolling: RollingSupports::default(),
    };
    let ir = CadIr::empty();
    let carriers = BTreeMap::new();
    let mut refusal = LaneRefusals::new();
    let carrier = source.carrier(&ir, index, &carriers, &mut refusal)?;
    carrier.evaluate(carrier.point(uv))
}

const CHAMFER: usize = 5;
const CHAMFER_SITE: [f64; 2] = [0.5, 0.75];

#[test]
fn chamfer_retains_its_plane_result_with_offset_supports() {
    let bytes = chamfer_stream();
    assert_eq!(
        carrier_point(&bytes, CHAMFER, CHAMFER_SITE),
        Some(Point3::new(1.5, 2.75, 3.0))
    );
}

#[test]
fn chamfer_requires_matching_result_kind_and_resolved_support_types() {
    let bytes = chamfer_stream();
    let records = consolidated_records(&bytes);
    let start = records[5].payload().expect("chamfer payload").start;
    let mut wrong_result = bytes.clone();
    wrong_result[start + 6] = 0x05;
    assert_eq!(carrier_point(&wrong_result, CHAMFER, CHAMFER_SITE), None);
    let mut wrong_support = bytes.clone();
    wrong_support[records[1].range().expect("support frame").start + 2] = 0x18;
    assert_eq!(carrier_point(&wrong_support, CHAMFER, CHAMFER_SITE), None);
    let mut unresolved = bytes;
    unresolved[start + 2] = 0xfd;
    assert_eq!(carrier_point(&unresolved, CHAMFER, CHAMFER_SITE), None);
}

/// The stored U of a cylinder is an arc length. A line at a constant height is
/// an arc about the axis, and the sweep of it is a part of the cylinder. The
/// sweep has the parameter of the line, also over a part of the line.
#[test]
fn a_directrix_on_a_cylinder_turns_by_its_arc_length_over_the_radius() {
    let numbers = |values: &[f64]| {
        values
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let mut bytes = Vec::new();
    // Record 0 sweeps the curve of record 1 along Z.
    let mut extrusion = vec![0x03];
    extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0]));
    extrusion.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &extrusion);
    // Record 1 is the curve of record 2 over `0..2`.
    let mut wrapper = vec![0x81, 0x03, 0x0f];
    wrapper.extend(numbers(&[0.0, 2.0]));
    frame(&mut bytes, 0x24, &wrapper);
    // Record 2 is the line `V = 1` over `0..3` on the surface of record 3.
    let mut line = vec![0x03, 0x02, 0x00];
    line.extend(numbers(&[1.0, 0.0, 3.0]));
    frame(&mut bytes, 0x18, &line);
    // Record 3 is a cylinder of radius 2 about Z.
    let mut cylinder = numbers(&[0.0, 0.0, 0.0]);
    cylinder.push(0);
    cylinder.extend(numbers(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0, 12.0, -3.0, 3.0,
    ]));
    cylinder.push(7);
    frame(&mut bytes, 0x28, &cylinder);

    let end = carrier_point(&bytes, 0, [2.0, 0.5]).expect("a point of the sweep");

    let expected = Point3::new(2.0 * 1.0_f64.cos(), 2.0 * 1.0_f64.sin(), 1.5);
    assert!(end.distance(expected) < 1e-3, "{end:?}, not {expected:?}");
}

#[test]
fn cyclic_extrusion_and_surface_copy_returns_none_without_overflow() {
    let mut bytes = Vec::new();
    // Record 0: b2 03 2c extrusion referencing wrapper 1.
    let mut ext = vec![0x03]; // OwnedChild(0) -> record 1
    for value in [0.0_f64, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0] {
        ext.extend(value.to_le_bytes());
    }
    ext.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &ext);
    // Record 1: b2 03 24 wrapper referencing pcurve 2 over [0, 1].
    let mut wrapper = vec![0x81, 0x03, 0x0f];
    wrapper.extend(0.0_f64.to_le_bytes());
    wrapper.extend(1.0_f64.to_le_bytes());
    frame(&mut bytes, 0x24, &wrapper);
    // Record 2: b2 03 18 line pcurve referencing surface copy 3.
    let mut line = vec![0x03, 0x01, 0x00];
    for value in [0.0_f64, 0.0, 1.0] {
        line.extend(value.to_le_bytes());
    }
    frame(&mut bytes, 0x18, &line);
    // Record 3: b2 03 3d surface copy referencing extrusion 0.
    let mut copy = vec![0x0d]; // BackwardDistance(3) -> record 0
    for value in [0.0_f64, 0.0, 1.0, 1.0] {
        copy.extend(value.to_le_bytes());
    }
    for ord in [1_u32, 1, 1, 1] {
        copy.extend(ord.to_le_bytes());
    }
    for value in [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ] {
        copy.extend(value.to_le_bytes());
    }
    frame(&mut bytes, 0x3d, &copy);

    let records = consolidated_records(&bytes);
    let source = Source {
        bytes: &bytes,
        records: &records,
        resolve: |index: usize, reference: AllocationReference| {
            let value = usize::try_from(reference.value).ok()?;
            match reference.encoding {
                AllocationReferenceEncoding::OwnedChild => index.checked_add(1)?.checked_add(value),
                AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                _ => None,
            }
        },
        physical: Some,
        tensors: &BTreeMap::new(),
        rolling: RollingSupports::default(),
    };
    let ir = CadIr::empty();
    let carriers = BTreeMap::new();
    let mut refusal = LaneRefusals::new();
    assert!(source.carrier(&ir, 0, &carriers, &mut refusal).is_none());
}

#[test]
fn sphere_bridge_matches_construction_radius_not_geometric_radius() {
    let sphere_bytes = |radius: f64, construction_radius: f64| {
        let mut bytes = Vec::new();
        // Record 0: b2 03 2a sphere with distinct geometric and construction radii.
        let mut sphere = Vec::new();
        let chart_origin = construction_radius * (0.5 - std::f64::consts::PI);
        for value in [
            0.0_f64,
            0.0,
            0.0,
            radius,
            0.0,
            0.0,
            0.0,
            radius,
            0.0,
            0.0,
            0.0,
            radius,
            radius,
            0.0,
            1.0,
            -std::f64::consts::FRAC_PI_2,
            0.0,
            construction_radius,
            chart_origin,
        ] {
            sphere.extend(value.to_le_bytes());
        }
        frame(&mut bytes, 0x2a, &sphere);
        bytes
    };
    let with_bridge = |bridge_radius: f64| {
        let mut bytes = sphere_bytes(10.0, 7.0);
        let mut bridge = vec![0x85, 0x05, 0x05, 0x05, 0x05, 0x05];
        bridge.extend(3_u16.to_le_bytes());
        bridge.extend(1_u16.to_le_bytes());
        bridge.extend(bridge_radius.to_le_bytes());
        bridge.extend(1_i16.to_le_bytes());
        bridge.extend((-1_i16).to_le_bytes());
        bridge.extend([0; 8]);
        bridge.extend(0_u16.to_le_bytes());
        bridge.extend(4_u16.to_le_bytes());
        frame(&mut bytes, 0x37, &bridge);
        bytes
    };
    let resolve_bridge = |bytes: &[u8]| {
        let records = consolidated_records(bytes);
        let source = Source {
            bytes,
            records: &records,
            resolve: |index: usize, reference: AllocationReference| {
                let value = usize::try_from(reference.value).ok()?;
                match reference.encoding {
                    AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                    _ => None,
                }
            },
            physical: Some,
            tensors: &BTreeMap::new(),
            rolling: RollingSupports::default(),
        };
        let ir = CadIr::empty();
        let carriers = BTreeMap::new();
        let mut refusal = LaneRefusals::new();
        source.carrier(&ir, 1, &carriers, &mut refusal).map(|_| ())
    };
    assert!(resolve_bridge(&with_bridge(7.0)).is_some());
    assert!(resolve_bridge(&with_bridge(10.0)).is_none());
}

#[test]
fn affine_surface_copy_accepts_unequal_orthogonal_scales_and_reflections_and_rejects_singular() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};

    let base_surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::from_lanes(
            vec![
                vec![Point3::new(0.0, 0.0, 1.0), Point3::new(0.0, 1.0, 2.0)],
                vec![Point3::new(1.0, 0.0, 3.0), Point3::new(1.0, 1.0, 4.0)],
            ],
            None,
        )
        .expect("grid"),
        false,
    )
    .expect("surface");
    let build = |u0: f64, u1: f64, ords: [u32; 4], images: [[f64; 3]; 3]| {
        let mut bytes = vec![0xa5, 0x03, 0x34, 0, 0, 0, 0, 5];
        let mut copy = vec![0x05];
        for value in [u0, 0.0, u1, 1.0] {
            copy.extend(value.to_le_bytes());
        }
        for ord in ords {
            copy.extend(ord.to_le_bytes());
        }
        for value in images.into_iter().flatten().chain([10.0, 20.0, 30.0]) {
            copy.extend(value.to_le_bytes());
        }
        frame(&mut bytes, 0x3d, &copy);
        bytes
    };
    let check = |bytes: &[u8]| {
        let records = consolidated_records(bytes);
        let tensors = BTreeMap::from([(0usize, base_surface.clone())]);
        let source = Source {
            bytes,
            records: &records,
            resolve: |index: usize, reference: AllocationReference| {
                let value = usize::try_from(reference.value).ok()?;
                match reference.encoding {
                    AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                    _ => None,
                }
            },
            physical: Some,
            tensors: &tensors,
            rolling: RollingSupports::default(),
        };
        let ir = CadIr::empty();
        let carriers = BTreeMap::new();
        let mut refusal = LaneRefusals::new();
        source
            .affine_surface_copy(
                &ir,
                1,
                payload(bytes, &records[1]).expect("copy payload"),
                &carriers,
                &mut refusal,
                &mut BTreeSet::new(),
            )
            .map(|carrier| match carrier {
                Carrier::OwnedTensor(surface) => *surface,
                _ => panic!("expected owned tensor"),
            })
    };
    let scaled = check(&build(
        0.0,
        1.0,
        [1, 1, 1, 1],
        [[2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 4.0]],
    ))
    .expect("unequal positive orthogonal scales accepted");
    assert_eq!(
        scaled.pole(1, 1).expect("pole").get(),
        Point3::new(12.0, 23.0, 46.0)
    );
    let reflected = check(&build(
        0.0,
        1.0,
        [1, 1, 1, 1],
        [[-2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 4.0]],
    ))
    .expect("reflection accepted");
    assert_eq!(
        reflected.pole(1, 1).expect("pole").get(),
        Point3::new(8.0, 23.0, 46.0)
    );
    assert!(check(&build(
        0.0,
        1.0,
        [1, 1, 1, 1],
        [
            [1.0e150, 0.0, 0.0],
            [0.0, 1.0e150, 0.0],
            [0.0, 0.0, 1.0e150]
        ],
    ))
    .is_some());
    assert!(check(&build(
        0.0,
        1.0,
        [1, 1, 1, 1],
        [
            [1.0e-150, 0.0, 0.0],
            [0.0, 1.0e-150, 0.0],
            [0.0, 0.0, 1.0e-150],
        ],
    ))
    .is_some());
    assert!(check(&build(
        1.0,
        0.0,
        [1, 1, 1, 1],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    ))
    .is_none());
    assert!(check(&build(
        0.0,
        1.0,
        [0, 1, 1, 1],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    ))
    .is_none());
    assert!(check(&build(
        0.0,
        1.0,
        [1, 1, 1, 1],
        [[1.0, 0.0, 0.0], [0.5, 0.5, 0.0], [0.0, 0.0, 1.0]]
    ))
    .is_none());
    assert!(check(&build(
        0.0,
        1.0,
        [1, 1, 1, 1],
        [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    ))
    .is_none());
}
