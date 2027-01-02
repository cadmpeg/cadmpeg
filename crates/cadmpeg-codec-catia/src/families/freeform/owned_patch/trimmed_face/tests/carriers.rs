// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use super::by_address;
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

fn numbers(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn cylinder_payload() -> Vec<u8> {
    let mut cylinder = numbers(&[0.0, 0.0, 0.0]);
    cylinder.push(0);
    cylinder.extend(numbers(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0, 0.0, 12.0, -3.0, 3.0,
    ]));
    cylinder.push(7);
    cylinder
}

fn carrier_point(bytes: &[u8], index: usize, uv: [f64; 2]) -> Option<Point3> {
    with_carrier(bytes, index, &BTreeMap::new(), |carrier, _, _| {
        let carrier = carrier?;
        carrier.evaluate(carrier.point(uv))
    })
}

fn with_carrier<T>(
    bytes: &[u8],
    index: usize,
    tensors: &BTreeMap<usize, NurbsSurface>,
    check: impl FnOnce(Option<Carrier<'_>>, &mut LaneRefusals, &BTreeSet<usize>) -> T,
) -> T {
    let records = consolidated_records(bytes);
    let source = Source {
        bytes,
        records: &records,
        resolve: by_address(&records),
        physical: Some,
        tensors,
        referenced_tensors: RefCell::default(),
        rolling: RollingSupports::default(),
    };
    let ir = CadIr::empty();
    let carriers = BTreeMap::new();
    let mut refusal = LaneRefusals::new();
    let carrier = source.carrier(&ir, index, &carriers, &mut refusal);
    let referenced = source.referenced_tensors.borrow();
    check(carrier, &mut refusal, &referenced)
}

#[test]
fn an_offset_without_a_readable_result_is_the_offset_of_its_support() {
    let mut bytes = Vec::new();
    let mut offset = vec![0x09, 0x03];
    offset.extend(numbers(&[0.5]));
    offset.push(0x05);
    offset.extend(numbers(&[0.0, 12.0, -3.0, 3.0]));
    frame(&mut bytes, 0x30, &offset);
    frame(&mut bytes, 0x28, &cylinder_payload());

    let point = carrier_point(&bytes, 0, [2.0, 1.0]).expect("a point of the offset cylinder");

    let expected = Point3::new(2.5 * 1.0_f64.cos(), 2.5 * 1.0_f64.sin(), 1.0);
    assert!(point.distance(expected) < 1e-12, "{point:?}");
}

fn turned_payload(class: u8, handed: f64) -> Vec<u8> {
    use std::f64::consts::{PI, TAU};
    let frame = [
        1.0, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, handed, 0.0, 0.0, 0.0, 1.0,
    ];
    let shape: &[f64] = match class {
        0x29 => &[0.6, 4.0, 0.0, 2.0, -1.0, 3.0, 4.0, 1.0, 0.0, 0.0, TAU],
        _ => &[
            5.0, 2.0, 0.0, TAU, 0.0, TAU, -PI, PI, -PI, PI, 5.0, 2.0, 0.0,
        ],
    };
    numbers(&[&frame, shape].concat())
}

#[test]
fn a_cone_or_torus_offset_lies_along_the_normal_of_the_stored_chart() {
    for (class, handed) in [(0x29, 1.0), (0x29, -1.0), (0x2b, 1.0), (0x2b, -1.0)] {
        let mut bytes = Vec::new();
        let mut offset = vec![0x09, 0x03];
        offset.extend(numbers(&[0.5]));
        offset.push(0x05);
        offset.extend(numbers(&[0.0, 2.0, 0.0, 3.0]));
        frame(&mut bytes, 0x30, &offset);
        frame(&mut bytes, class, &turned_payload(class, handed));
        let point = |index, u, v| carrier_point(&bytes, index, [u, v]).expect("carrier point");

        let [u, v, step] = [1.5, 0.75, 1.0e-5];
        let along_u = point(1, u + step, v).vector_from(point(1, u - step, v));
        let along_v = point(1, u, v + step).vector_from(point(1, u, v - step));
        let normal = along_u.cross(along_v);
        let expected = point(1, u, v).translated(normal, 0.5 / normal.norm());

        let found = point(0, u, v);
        assert!(
            found.distance(expected) < 1.0e-8,
            "{class:x} {handed}: {found:?}"
        );
    }
}

#[test]
fn an_offset_whose_result_has_another_class_is_the_reported_offset_of_its_support() {
    let mut bytes = Vec::new();
    let mut offset = vec![0x07, 0x03];
    offset.extend(numbers(&[0.5]));
    offset.push(0x05);
    offset.extend(numbers(&[0.0, 12.0, -3.0, 3.0]));
    frame(&mut bytes, 0x30, &offset);
    frame(&mut bytes, 0x28, &cylinder_payload());
    frame(&mut bytes, 0x2b, &turned_payload(0x2b, 1.0));

    let (point, codes) = with_carrier(&bytes, 0, &BTreeMap::new(), |carrier, refusal, _| {
        let carrier = carrier.expect("the offset of the support");
        let notes = refusal.take_notes().into_iter();
        (
            carrier.evaluate(carrier.point([2.0, 1.0])),
            notes.map(|note| note.code).collect::<Vec<_>>(),
        )
    });

    let expected = Point3::new(2.5 * 1.0_f64.cos(), 2.5 * 1.0_f64.sin(), 1.0);
    assert!(point.expect("a point of the offset").distance(expected) < 1e-12);
    assert_eq!(
        codes,
        [crate::loss::CatiaLossCode::GeometryOffsetResultClassDisagrees.kind()]
    );
}

#[test]
fn a_copy_of_a_base_that_is_not_a_spline_is_reported() {
    let mut bytes = Vec::new();
    frame(&mut bytes, 0x28, &cylinder_payload());
    let mut copy = vec![0x05];
    copy.extend(numbers(&[0.0, 0.0, 1.0, 1.0]));
    copy.extend([1_u32; 4].map(u32::to_le_bytes).concat());
    copy.extend(numbers(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 5.0,
    ]));
    frame(&mut bytes, 0x3d, &copy);

    let codes = with_carrier(&bytes, 1, &BTreeMap::new(), |carrier, refusal, _| {
        assert!(carrier.is_none());
        let notes = refusal.take_notes().into_iter();
        notes.map(|note| note.code).collect::<Vec<_>>()
    });

    assert_eq!(
        codes,
        [crate::loss::CatiaLossCode::GeometrySurfaceCopyUnresolved.kind()]
    );
}

#[test]
fn a_directrix_along_a_spline_parameter_is_exact() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
    let mut bytes = Vec::new();
    let mut extrusion = vec![0x03];
    extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0]));
    extrusion.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &extrusion);
    let mut wrapper = vec![0x81, 0x03, 0x0f];
    wrapper.extend(numbers(&[0.0, 2.0]));
    frame(&mut bytes, 0x24, &wrapper);
    let mut line = vec![0x03, 0x02, 0x00];
    line.extend(numbers(&[1.0, 0.0, 3.0]));
    frame(&mut bytes, 0x18, &line);
    let tensor_at = bytes.len();
    bytes.extend([0xa5, 0x03, 0x34, 0, 0, 0, 0, 5]);
    let rows = [0.0, 1.0, 2.0, 3.0].map(|x: f64| {
        [0.0, 2.0]
            .map(|z| Point3::new(x, x * (3.0 - x), z))
            .to_vec()
    });
    let tensor = NurbsSurface::new(
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 3.0, 3.0, 3.0, 3.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 2.0, 2.0], false),
        NurbsPoleGrid::from_lanes(rows.to_vec(), None).expect("grid"),
        false,
    )
    .expect("surface");

    let tensors = BTreeMap::from([(tensor_at, tensor.clone())]);
    with_carrier(&bytes, 0, &tensors, |carrier, refusal, referenced| {
        let carrier = carrier.expect("sweep");
        assert_eq!(*referenced, BTreeSet::from([tensor_at]));
        assert!(matches!(carrier, Carrier::OwnedTensor(_)));
        assert!(refusal.take_notes().is_empty());
        let point = carrier.evaluate(carrier.point([1.25, 0.5])).expect("point");
        let on_curve =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &tensor, 1.25, 1.0)
                .expect("curve point")
                .get();
        let expected = on_curve.translated(cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0), 0.5);
        assert!(point.distance(expected) < 1e-12, "{point:?}");
    });
}

#[test]
fn a_directrix_on_a_cylinder_turns_by_its_arc_length_over_the_radius() {
    let mut bytes = Vec::new();
    let mut extrusion = vec![0x03];
    extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0]));
    extrusion.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &extrusion);
    let mut wrapper = vec![0x81, 0x03, 0x0f];
    wrapper.extend(numbers(&[0.0, 2.0]));
    frame(&mut bytes, 0x24, &wrapper);
    let mut line = vec![0x03, 0x02, 0x00];
    line.extend(numbers(&[1.0, 0.0, 3.0]));
    frame(&mut bytes, 0x18, &line);
    frame(&mut bytes, 0x28, &cylinder_payload());

    let end = carrier_point(&bytes, 0, [2.0, 0.5]).expect("a point of the sweep");

    let expected = Point3::new(2.0 * 1.0_f64.cos(), 2.0 * 1.0_f64.sin(), 1.5);
    assert!(end.distance(expected) < 1e-3, "{end:?}, not {expected:?}");
}

#[test]
fn cyclic_extrusion_and_surface_copy_returns_none_without_overflow() {
    let mut bytes = Vec::new();
    let mut ext = vec![0x03];
    for value in [0.0_f64, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0] {
        ext.extend(value.to_le_bytes());
    }
    ext.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &ext);
    let mut wrapper = vec![0x81, 0x03, 0x0f];
    wrapper.extend(0.0_f64.to_le_bytes());
    wrapper.extend(1.0_f64.to_le_bytes());
    frame(&mut bytes, 0x24, &wrapper);
    let mut line = vec![0x03, 0x01, 0x00];
    for value in [0.0_f64, 0.0, 1.0] {
        line.extend(value.to_le_bytes());
    }
    frame(&mut bytes, 0x18, &line);
    let mut copy = vec![0x0d];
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
        resolve: by_address(&records),
        physical: Some,
        tensors: &BTreeMap::new(),
        referenced_tensors: RefCell::default(),
        rolling: RollingSupports::default(),
    };
    let ir = CadIr::empty();
    let carriers = BTreeMap::new();
    let mut refusal = LaneRefusals::new();
    assert!(source.carrier(&ir, 0, &carriers, &mut refusal).is_none());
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
            resolve: by_address(&records),
            physical: Some,
            tensors: &tensors,
            referenced_tensors: RefCell::default(),
            rolling: RollingSupports::default(),
        };
        let ir = CadIr::empty();
        let carriers = BTreeMap::new();
        let mut refusal = LaneRefusals::new();
        let copy = source.affine_surface_copy(
            &ir,
            1,
            payload(bytes, &records[1]).expect("copy payload"),
            &carriers,
            &mut refusal,
            &mut BTreeSet::new(),
        );
        assert_eq!(
            copy.is_some(),
            source.referenced_tensors.borrow().contains(&0)
        );
        copy.map(|carrier| match carrier {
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

#[test]
fn ring_tail_accepts_u16_count_token_above_255() {
    let mut tail = vec![0x18, 0x2c, 0x01, 0x41];
    tail.resize(tail.len() + (3 * 300usize).div_ceil(8), 0);
    tail.push(0x01);
    assert_eq!(ring_tail(&tail, 300, false), Some(RingTail::Unbounded));
}

#[test]
fn moved_preserves_fitted_extrusion_and_revolution_markers() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::from_lanes(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        )
        .expect("grid"),
        false,
    )
    .expect("surface");
    let identity = cadmpeg_ir::transform::Transform::identity();
    for carrier in [
        Carrier::Extrusion(Box::new(surface.clone())),
        Carrier::Revolution {
            surface: Box::new(surface),
            turn: crate::nurbs::bounded_arc([0.0, 1.0], [0.0, 1.0]).expect("arc"),
            fitted: true,
        },
    ] {
        let moved = carrier.moved(&identity).expect("moved carrier");
        assert!(matches!(
            moved.surface_fit(),
            Some(super::super::super::SheetSurfaceFit::Extrusion)
        ));
        assert!(moved.roster_sense_inferred());
    }
}

#[test]
fn affine_surface_copy_of_a_copy_composes_both_transforms() {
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
    let mut bytes = vec![0xa5, 0x03, 0x34, 0, 0, 0, 0, 5];
    for dz in [5.0_f64, 3.0] {
        let mut copy = vec![0x05];
        for value in [0.0_f64, 0.0, 1.0, 1.0] {
            copy.extend(value.to_le_bytes());
        }
        for ord in [1_u32; 4] {
            copy.extend(ord.to_le_bytes());
        }
        for value in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, dz] {
            copy.extend(value.to_le_bytes());
        }
        frame(&mut bytes, 0x3d, &copy);
    }
    let tensors = BTreeMap::from([(0usize, base_surface)]);
    let moved = with_carrier(&bytes, 2, &tensors, |carrier, _, _| match carrier {
        Some(Carrier::OwnedTensor(surface)) => *surface,
        _ => panic!("expected composed affine surface copy"),
    });
    assert_eq!(
        moved.pole(1, 1).expect("pole").get(),
        Point3::new(1.0, 1.0, 12.0)
    );
}

#[test]
fn axial_directrix_on_a_plane_reports_assumed_sign() {
    let mut bytes = Vec::new();
    let mut extrusion = vec![0x03];
    extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0]));
    extrusion.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &extrusion);
    let wrapper = vec![0x81, 0x03, 0x0f, 0x87];
    frame(&mut bytes, 0x24, &wrapper);
    let mut line = vec![0x03, 0x40];
    line.extend(numbers(&[2.0, 6.0, 0.0, 0.0]));
    frame(&mut bytes, 0x18, &line);
    let mut plane = numbers(&[0.0, 0.0, 0.0]);
    plane.push(0xc0);
    plane.extend(numbers(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    frame(&mut bytes, 0x27, &plane);

    let notes = with_carrier(&bytes, 0, &BTreeMap::new(), |carrier, refusal, _| {
        assert!(carrier.is_some(), "expected plane extrusion carrier");
        refusal.take_notes()
    });
    assert!(
        !notes.is_empty(),
        "axial line on an unbounded plane silently assumed a sign"
    );
}

#[test]
fn compact_class_18_directrix_without_wrapper_range_uses_stored_limits() {
    let mut bytes = Vec::new();
    let mut extrusion = vec![0x03];
    extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0]));
    extrusion.extend([0x05, 0x05]);
    frame(&mut bytes, 0x2c, &extrusion);
    let wrapper = vec![0x81, 0x03, 0x0f, 0x87];
    frame(&mut bytes, 0x24, &wrapper);
    let mut line = vec![0x03, 0x02, 0x00];
    line.extend(numbers(&[1.0, 1.0, 3.0]));
    frame(&mut bytes, 0x18, &line);
    frame(&mut bytes, 0x28, &cylinder_payload());

    let start = carrier_point(&bytes, 0, [1.0, 0.5]).expect("start point of the sweep");
    let end = carrier_point(&bytes, 0, [3.0, 0.5]).expect("end point of the sweep");

    let expected_start = Point3::new(2.0 * 0.5_f64.cos(), 2.0 * 0.5_f64.sin(), 1.5);
    let expected_end = Point3::new(2.0 * 1.5_f64.cos(), 2.0 * 1.5_f64.sin(), 1.5);
    assert!(
        start.distance(expected_start) < 1e-3,
        "{start:?}, not {expected_start:?}"
    );
    assert!(
        end.distance(expected_end) < 1e-3,
        "{end:?}, not {expected_end:?}"
    );
}

#[test]
fn unverified_surface_wrapper_follows_first_ref_and_reports_assumed() {
    for (class, payload) in [
        (0x37, vec![0x81, 0x03]),
        (0x38, vec![0x82, 0x03, 0x03, 0x05]),
        (0x3b, vec![0x82, 0x03, 0x03, 0x05]),
    ] {
        let mut bytes = Vec::new();
        frame(&mut bytes, class, &payload);
        frame(&mut bytes, 0x28, &cylinder_payload());
        let (has_carrier, codes) =
            with_carrier(&bytes, 0, &BTreeMap::new(), |carrier, refusal, _| {
                (
                    carrier.is_some(),
                    refusal
                        .take_notes()
                        .into_iter()
                        .map(|note| note.code)
                        .collect::<Vec<_>>(),
                )
            });
        assert!(
            has_carrier,
            "wrapper class 0x{class:02x} dropped its target"
        );
        assert_eq!(
            codes,
            [crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed.kind()],
            "wrapper class 0x{class:02x} must report GeometrySurfaceWrapperAssumed"
        );
    }
}

#[test]
fn axial_directrix_with_neither_sign_fitting_reports_assumed_sign() {
    let trim = LineTrim::axial([0.0, 0.0], 0, [10.0, 12.0], [-1.0, 1.0]);
    assert!(
        trim.sign_assumed,
        "LineTrim::axial must set sign_assumed when neither sign fits"
    );
}

#[test]
fn extrusion_ring_carrier_accepts_b_family_08_and_wide_18_counts() {
    let fwd = |delta: u8| delta * 4 + 3;
    for count_prefix in [vec![0x08, 0x05], vec![0x18, 0x05, 0x00]] {
        let mut bytes = Vec::new();
        // Record 0: class 0x30 offset bridge (result -> 1, support -> 6, class B:0x2c).
        let mut offset = vec![fwd(0), fwd(5)];
        offset.extend(numbers(&[0.5]));
        offset.extend(8_u16.to_le_bytes());
        offset.extend(numbers(&[1.0, 3.0, 0.0, 2.0]));
        frame(&mut bytes, 0x30, &offset);
        // Record 1: class 0x2c extrusion (directrix -> 2, v_bounds = [0.0, 2.0]).
        let mut extrusion = vec![fwd(0)];
        extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 2.0, 1.0, 0.0, 0.0, 2.0]));
        extrusion.extend([0x05, 0x05]);
        frame(&mut bytes, 0x2c, &extrusion);
        // Record 2: class 0x14 directrix offset (source -> 3, from = [1.0, 3.0], result = [1.0, 3.0]).
        let mut directrix = vec![fwd(0)];
        directrix.extend(numbers(&[1.0, 3.0]));
        directrix.push(0x05);
        directrix.extend(numbers(&[0.5, 0.0, 0.0, 1.0, 1.0, 3.0]));
        frame(&mut bytes, 0x14, &directrix);
        // Record 3: class 0x23 identity parameter map (target/source -> 5).
        let mut map = vec![0x82, fwd(1), fwd(1), 0x0a];
        map.extend(0x0003_u16.to_le_bytes());
        // target_range=[1,3], signed=0, source_range=[1,3], scale=1, offset=0, sites=[1,3], fit=0.
        map.extend(numbers(&[1.0, 3.0, 0.0, 1.0, 3.0, 1.0, 0.0, 1.0, 3.0, 0.0]));
        frame(&mut bytes, 0x23, &map);
        // Record 4: class 0x30 base bridge (result/support -> 6, class B:0x31, bounds contain jet u=[0.5, 1.5]).
        let mut base = vec![fwd(1), fwd(1)];
        base.extend(numbers(&[0.0]));
        base.extend(0_u16.to_le_bytes());
        base.extend(numbers(&[0.0, 4.0, -2.0, 4.0]));
        frame(&mut bytes, 0x30, &base);
        // Record 5: A-family class 0x20 owned pcurve jet (0x05 = compact 1 and BackwardDistance(1) -> 4).
        let mut jet = vec![0x05, 0x15, 0x09, 0x0c];
        jet.extend(numbers(&[1.0, 3.0]));
        jet.extend([0x09, 0]);
        jet.extend(numbers(&[0.5, 1.5, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0]));
        jet.push(5);
        jet.extend(numbers(&[0.0, 0.0, 0.0, 0.0, 1.0, 3.0]));
        jet.push(7);
        bytes.extend([0xa5, 0x03, 0x20]);
        bytes.extend(u32::try_from(jet.len()).expect("jet len").to_le_bytes());
        bytes.push(5);
        bytes.extend(jet);
        // Record 6: class 0x28 cylinder support.
        frame(&mut bytes, 0x28, &cylinder_payload());
        // Record 7: class 0x62 ring owner with 5 refs using 0x08 or 0x18 count form.
        let mut ring = count_prefix.clone();
        ring.extend([0x03; 5]);
        ring.extend([0x82, 0x41, 0x00, 0x0d]);
        ring.extend(numbers(&[1.0, -1.0, 3.0, 3.0]));
        ring.push(0x01);
        for axis in [-10.0_f32, 10.0, -10.0, 10.0, -10.0, 10.0] {
            ring.extend(axis.to_le_bytes());
        }
        frame(&mut bytes, 0x62, &ring);

        let records = consolidated_records(&bytes);
        let source = Source {
            bytes: &bytes,
            records: &records,
            resolve: by_address(&records),
            physical: Some,
            tensors: &BTreeMap::new(),
            referenced_tensors: RefCell::default(),
            rolling: RollingSupports::default(),
        };
        let ir = CadIr::empty();
        let mut refusal = LaneRefusals::new();
        let carrier = source.extrusion_ring_carrier(
            &ir,
            0,
            7,
            [[1.0, 3.0], [0.0, 2.0]],
            &BTreeMap::new(),
            &mut refusal,
        );
        assert!(
            matches!(carrier, Some(Carrier::Extrusion(_))),
            "count prefix {count_prefix:x?} was not accepted by extrusion_ring_carrier"
        );
    }
}

#[test]
fn wrapper_classes_validate_good_and_report_damaged_on_sheet_route() {
    let mut plane = numbers(&[0.0, 0.0, 0.0]);
    plane.push(0xc0);
    plane.extend(numbers(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    let sphere = numbers(&[
        0.0,
        0.0,
        0.0,
        2.0,
        0.0,
        0.0,
        0.0,
        2.0,
        0.0,
        0.0,
        0.0,
        2.0,
        2.0,
        0.0,
        std::f64::consts::TAU,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
        2.0,
        0.0,
    ]);
    let assumed = crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed.kind();
    let check = |label: &str, bytes: &[u8], wrapper_idx: usize, expect_assumed: bool| {
        let (has_carrier, saw) = with_carrier(
            bytes,
            wrapper_idx,
            &BTreeMap::new(),
            |carrier, refusal, _| {
                (
                    carrier.is_some(),
                    refusal.take_notes().iter().any(|n| n.code == assumed),
                )
            },
        );
        assert!(has_carrier, "{label}: dropped target");
        assert_eq!(saw, expect_assumed, "{label}: assumed={saw}");
    };

    // 0x2e good / damaged (leading 0x81).
    let mut good_2e = Vec::new();
    frame(&mut good_2e, 0x28, &cylinder_payload());
    frame(&mut good_2e, 0x2e, &[0x05]);
    check("0x2e good", &good_2e, 1, false);
    let mut bad_2e = Vec::new();
    frame(&mut bad_2e, 0x28, &cylinder_payload());
    frame(&mut bad_2e, 0x2e, &[0x81, 0x05]);
    check("0x2e bad", &bad_2e, 1, true);

    // 0x37 0x85 analytic cylinder bridge good / damaged (wrong radius).
    let mut b37_85_good = vec![0x85, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05];
    b37_85_good.extend(numbers(&[2.0]));
    b37_85_good.extend([0x01, 0x03]);
    b37_85_good.extend([0; 8]);
    b37_85_good.extend([0x01, 0x05]);
    let mut b37_85_bad = b37_85_good.clone();
    b37_85_bad[8..16].copy_from_slice(&99.0_f64.to_le_bytes());
    let mut good_85 = Vec::new();
    frame(&mut good_85, 0x28, &cylinder_payload());
    frame(&mut good_85, 0x37, &b37_85_good);
    check("0x37 0x85 good", &good_85, 1, false);
    let mut bad_85 = Vec::new();
    frame(&mut bad_85, 0x28, &cylinder_payload());
    frame(&mut bad_85, 0x37, &b37_85_bad);
    check("0x37 0x85 bad", &bad_85, 1, true);

    // 0x37 0x87 extended rolling good / damaged (nonzero byte in zero lane).
    let mut a32 = crate::test_support::test_a5a8::a5_freeform_curve_stream();
    let tail = a32.len() - 79;
    for offset in [24, 49] {
        a32[tail + offset..tail + offset + 8].copy_from_slice(&4.0_f64.to_le_bytes());
    }
    a32[tail + 57] = 1;
    a32.extend(2.0_f64.to_le_bytes());
    a32.extend([0, 0]);
    let len = u32::try_from(a32.len() - 8).expect("short jet");
    a32[3..7].copy_from_slice(&len.to_le_bytes());
    for class in [0x2e, 0x27, 0x18, 0x18, 0x2e, 0x18] {
        frame(&mut a32, class, &[0]);
    }
    let mut b37_87_good = vec![0x87, 29, 25, 21, 17, 13, 9, 5, 0x11, 0x0d, 3, 5, 3];
    b37_87_good.extend([0; 8]);
    b37_87_good.extend([1, 5]);
    let mut b37_87_bad = b37_87_good.clone();
    b37_87_bad[13] = 1;
    let mut good_87 = a32.clone();
    frame(&mut good_87, 0x37, &b37_87_good);
    check("0x37 0x87 good", &good_87, 7, false);
    let mut bad_87 = a32;
    frame(&mut bad_87, 0x37, &b37_87_bad);
    // Standalone A:0x32 has no cached sheet carrier; verify parse_surface_wrapper flags it directly.
    let records_bad = consolidated_records(&bad_87);
    let resolve_bad_by = by_address(&records_bad);
    let resolve_bad = |reference: AllocationReference| {
        resolve_bad_by(7, reference).and_then(|index| records_bad.get(index))
    };
    let prev_bad = |reference: AllocationReference| {
        crate::families::consolidated::allocation::prev_contiguous_record(
            &records_bad,
            7,
            reference,
            resolve_bad(reference),
        )
    };
    let lookup_bad = WrapperLookup {
        data: &bad_87,
        sources: &[],
        resolve: &resolve_bad,
        prev_contiguous: &prev_bad,
    };
    assert!(matches!(
        parse_surface_wrapper(0x37, &b37_87_bad, &lookup_bad),
        Some(SurfaceWrapper::UnverifiedFirstRef { class: 0x37, .. })
    ));

    // 0x37 0x88 mapped sphere good / damaged (bad terminal).
    let mut b37_88_good = vec![0x88, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05];
    b37_88_good.extend([0x0d, 0x09, 3, 3]);
    b37_88_good.extend([0; 8]);
    b37_88_good.extend([5, 9]);
    let mut b37_88_bad = b37_88_good.clone();
    let tail_at = b37_88_bad.len() - 1;
    b37_88_bad[tail_at] = 1;
    let mut good_88 = Vec::new();
    frame(&mut good_88, 0x2a, &sphere);
    frame(&mut good_88, 0x37, &b37_88_good);
    check("0x37 0x88 good", &good_88, 1, false);
    let mut bad_88 = Vec::new();
    frame(&mut bad_88, 0x2a, &sphere);
    frame(&mut bad_88, 0x37, &b37_88_bad);
    check("0x37 0x88 bad", &bad_88, 1, true);

    // 0x38 0x81 analytic class good (cone) / damaged (cylinder instead of cone).
    let mut good_38 = Vec::new();
    frame(&mut good_38, 0x29, &turned_payload(0x29, 1.0));
    frame(&mut good_38, 0x38, &[0x81, 0x05, 0x05, 0x01, 0x09]);
    check("0x38 good", &good_38, 1, false);
    let mut bad_38 = Vec::new();
    frame(&mut bad_38, 0x28, &cylinder_payload());
    frame(&mut bad_38, 0x38, &[0x81, 0x05, 0x05, 0x01, 0x09]);
    check("0x38 bad", &bad_38, 1, true);

    // 0x3b 0x85 chamfer bridge good / damaged (surface class in curve slot).
    let mut b3b_good = vec![0x85, 0x05, 0x05, 0x05, 0x09, 0x09];
    b3b_good.extend(2_u16.to_le_bytes()); // 0x27 plane
    b3b_good.extend(0_u16.to_le_bytes());
    b3b_good.push(1);
    b3b_good.extend(1_i16.to_le_bytes());
    b3b_good.extend(1_i16.to_le_bytes());
    b3b_good.extend(4_u32.to_le_bytes());
    b3b_good.extend(numbers(&[1.0, 2.0]));
    let mut b3b_bad = b3b_good.clone();
    b3b_bad[4] = 0x05;
    let mut good_3b = Vec::new();
    frame(&mut good_3b, 0x18, &[0]);
    frame(&mut good_3b, 0x27, &plane);
    frame(&mut good_3b, 0x3b, &b3b_good);
    check("0x3b good", &good_3b, 2, false);
    let mut bad_3b = Vec::new();
    frame(&mut bad_3b, 0x18, &[0]);
    frame(&mut bad_3b, 0x27, &plane);
    frame(&mut bad_3b, 0x3b, &b3b_bad);
    check("0x3b bad", &bad_3b, 2, true);
}

#[test]
fn rolling_extended_and_prev_contiguous_checks_on_sheet_route() {
    let extended_a32 = |matching_v_end: bool| {
        let mut bytes = crate::test_support::test_a5a8::a5_freeform_curve_stream();
        let tail = bytes.len() - 79;
        for offset in [24, 49] {
            bytes[tail + offset..tail + offset + 8].copy_from_slice(&4.0_f64.to_le_bytes());
        }
        if matching_v_end {
            // Mapped-sheet extended form: chart_v_end = 4.0 and extended_v_end = Some(4.0).
            bytes.truncate(tail + 57);
            bytes.extend([1, 1]);
            for scalar in [0.0_f64, 1.0, 1.0, 1.0, 0.0, 0.0] {
                bytes.extend(scalar.to_le_bytes());
            }
            bytes.extend(0_u32.to_le_bytes());
            bytes.extend(0.0_f64.to_le_bytes());
            bytes.extend(1.0_f64.to_le_bytes());
            bytes.extend(4.0_f64.to_le_bytes());
        } else {
            // Unmapped doubled-span form: chart_v_end = 2.0 and extended_v_end = Some(4.0).
            bytes[tail + 57] = 1;
            bytes.extend(2.0_f64.to_le_bytes());
        }
        bytes.extend([0, 0]);
        let len = u32::try_from(bytes.len() - 8).expect("short jet");
        bytes[3..7].copy_from_slice(&len.to_le_bytes());
        bytes
    };
    let assumed = crate::loss::CatiaLossCode::GeometrySurfaceWrapperAssumed.kind();

    // 0x37 0x87 targeting non-extended A:0x32 returns UnverifiedFirstRef (matches journal route).
    let mut non_ext = crate::test_support::test_a5a8::a5_freeform_curve_stream();
    for class in [0x2e, 0x27, 0x18, 0x18, 0x2e, 0x18] {
        frame(&mut non_ext, class, &[0]);
    }
    let mut w87 = vec![0x87, 29, 25, 21, 17, 13, 9, 5, 0x11, 0x0d, 3, 5, 3];
    w87.extend([0; 8]);
    w87.extend([1, 5]);
    frame(&mut non_ext, 0x37, &w87);
    let recs_87 = consolidated_records(&non_ext);
    let resolve_87_by = by_address(&recs_87);
    let resolve_87 = |reference: AllocationReference| {
        resolve_87_by(7, reference).and_then(|index| recs_87.get(index))
    };
    let prev_87 = |r: AllocationReference| {
        crate::families::consolidated::allocation::prev_contiguous_record(
            &recs_87,
            7,
            r,
            resolve_87(r),
        )
    };
    assert!(matches!(
        parse_surface_wrapper(
            0x37,
            &w87,
            &WrapperLookup {
                data: &non_ext,
                sources: &[],
                resolve: &resolve_87,
                prev_contiguous: &prev_87,
            },
        ),
        Some(SurfaceWrapper::UnverifiedFirstRef { class: 0x37, .. })
    ));

    // 0x37 0x88 mapped rolling with extended_v_end != chart_v_end returns UnverifiedFirstRef.
    let mut w88 = vec![0x88, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05, 0x05];
    w88.extend([0x11, 0x09, 3, 3]);
    w88.extend([0; 8]);
    w88.extend([1, 5]);
    let mut mismatch = extended_a32(false);
    frame(&mut mismatch, 0x37, &w88);
    let recs_mm = consolidated_records(&mismatch);
    let resolve_mm_by = by_address(&recs_mm);
    let resolve_mm = |reference: AllocationReference| {
        resolve_mm_by(1, reference).and_then(|index| recs_mm.get(index))
    };
    let prev_mm = |r: AllocationReference| {
        crate::families::consolidated::allocation::prev_contiguous_record(
            &recs_mm,
            1,
            r,
            resolve_mm(r),
        )
    };
    assert!(matches!(
        parse_surface_wrapper(
            0x37,
            &w88,
            &WrapperLookup {
                data: &mismatch,
                sources: &[],
                resolve: &resolve_mm,
                prev_contiguous: &prev_mm,
            },
        ),
        Some(SurfaceWrapper::UnverifiedFirstRef { class: 0x37, .. })
    ));

    // Sheet-route prev_contiguous must reject when resolve(support, BackwardDistance(1)) != support - 1.
    let mut bytes = Vec::new();
    frame(&mut bytes, 0x28, &cylinder_payload());
    bytes.extend(extended_a32(true));
    frame(&mut bytes, 0x37, &w88);
    let recs = consolidated_records(&bytes);
    let source = Source {
        bytes: &bytes,
        records: &recs,
        resolve: |_index: usize, _reference: AllocationReference| Some(0),
        physical: Some,
        tensors: &BTreeMap::new(),
        referenced_tensors: RefCell::default(),
        rolling: RollingSupports::default(),
    };
    let ir = CadIr::empty();
    let mut refusal = LaneRefusals::new();
    let carrier = source.carrier(&ir, 2, &BTreeMap::new(), &mut refusal);
    assert!(matches!(carrier, Some(Carrier::Cylinder(_))));
    assert!(
        refusal.take_notes().iter().any(|n| n.code == assumed),
        "mismatched BackwardDistance(1) must fall back to UnverifiedFirstRef and report assumed"
    );
}

/// A class-`2d` revolution about z with its compact limit `ordinals`, followed
/// by the circle that it sweeps.
fn frame_revolution_of_a_circle(bytes: &mut Vec<u8>, ordinals: [u8; 2]) {
    use std::f64::consts::PI;
    let mut revolution = vec![0x03];
    revolution.extend(numbers(&[
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, PI, 0.0, PI,
    ]));
    revolution.extend(ordinals);
    revolution.extend(numbers(&[1.0, 1.0, 1.0, 0.0]));
    revolution.push(0x01);
    revolution.extend(numbers(&[0.5 * PI]));
    frame(bytes, 0x2d, &revolution);
    let circle = numbers(&[
        8.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, PI, 1.0, 0.0,
    ]);
    frame(bytes, 0x0f, &circle);
}

#[test]
fn an_offset_whose_stated_result_is_a_revolution_takes_the_revolution() {
    let mut bytes = Vec::new();
    let mut offset = vec![0x07, 0x03];
    offset.extend(numbers(&[0.5]));
    offset.push(0x1d);
    offset.extend(numbers(&[0.0, 12.0, -3.0, 3.0]));
    frame(&mut bytes, 0x30, &offset);
    frame(&mut bytes, 0x28, &cylinder_payload());
    frame_revolution_of_a_circle(&mut bytes, [0x05, 0x05]);

    let stated = carrier_point(&bytes, 0, [1.0, 1.0]).expect("the stated result");
    let revolution = carrier_point(&bytes, 2, [1.0, 1.0]).expect("the revolution");

    assert_eq!(stated, revolution);
}

#[test]
fn a_class_39_record_is_a_plane_on_the_sheet_route() {
    let mut bytes = Vec::new();
    let mut plane = numbers(&[0.0, 0.0, 5.0]);
    plane.push(0xc0);
    plane.extend(numbers(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    frame(&mut bytes, 0x39, &plane);

    let point = carrier_point(&bytes, 0, [2.0, 3.0]).expect("a point of the plane");

    assert_eq!(point, Point3::new(2.0, 3.0, 5.0));
}

#[test]
fn an_offset_without_scalars_is_its_result() {
    let mut bytes = Vec::new();
    frame(&mut bytes, 0x30, &[0x03, 0x07]);
    frame(&mut bytes, 0x28, &cylinder_payload());

    let point = carrier_point(&bytes, 0, [2.0, 1.0]).expect("a point of the result");

    let expected = Point3::new(2.0 * 1.0_f64.cos(), 2.0 * 1.0_f64.sin(), 1.0);
    assert!(point.distance(expected) < 1e-12, "{point:?}");
}

#[test]
fn a_circle_swept_between_other_limit_ordinals_is_reported() {
    let mut bytes = Vec::new();
    frame_revolution_of_a_circle(&mut bytes, [0x09, 0x05]);
    let unread = crate::loss::CatiaLossCode::GeometryProfileLimitOrdinalsUnread.kind();

    with_carrier(&bytes, 0, &BTreeMap::new(), |carrier, refusal, _| {
        assert!(carrier.is_none());
        assert!(refusal.take_notes().iter().any(|note| note.code == unread));
    });
}

#[test]
fn a_guide_and_the_ruled_record_over_it_are_ruled_surfaces_on_the_sheet_route() {
    let mut bytes = crate::test_support::test_a5a8::a5_guide_curve_stream();
    // The last six numbers are the parameter, profile and guide limits.
    let limits = bytes.len() - 48;
    bytes[limits..].copy_from_slice(&numbers(&[0.0, 1.0, 0.0, 1.0, 0.0, 1.0]));
    // Guide and profile lie one and two records back; the lanes are empty.
    frame(&mut bytes, 0x18, &[0]);
    let mut ruled = vec![0x82, 0x09, 0x05, 0x05];
    ruled.extend(numbers(&[0.0, 1.0, 0.0, 1.0]));
    ruled.extend([0x01, 0x01]);
    frame(&mut bytes, 0x40, &ruled);

    let guide = carrier_point(&bytes, 0, [0.5, 0.0]).expect("a point of the guide surface");
    let record = carrier_point(&bytes, 2, [0.5, 0.0]).expect("a point of the ruled record");

    assert_eq!(record, guide);
}

#[test]
fn a_spline_profile_is_the_span_that_its_limit_ordinals_name() {
    let mut curve = vec![0x05, 0x0d, 0x0c];
    curve.extend(numbers(&[0.0, 4.0, 10.0]));
    curve.push(0x01);
    curve.extend(numbers(&[2.0, 0.0, 0.0, 6.0, 0.0, 0.0, 12.0, 0.0, 0.0]));
    curve.extend([0x05, 0x09]);
    curve.extend(numbers(&[0.0, 6.0, 1.0, 0.0]));
    curve.extend([0x00, 0x07]);
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut revolution = vec![0x05];
    revolution.extend(numbers(&[
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, quarter, 1.0, 0.5,
    ]));
    // The limits are one past the first knot and a half past the second.
    revolution.extend([0x05, 0x09]);
    revolution.extend(numbers(&[1.0, 1.0, 1.0, 0.0]));
    revolution.push(0x01);
    revolution.extend(numbers(&[0.5 * quarter]));
    let mut bytes = Vec::new();
    frame(&mut bytes, 0x16, &curve);
    frame(&mut bytes, 0x2d, &revolution);

    let bounds = with_carrier(&bytes, 1, &BTreeMap::new(), |carrier, _, _| {
        carrier.and_then(|carrier| carrier.bounds())
    });

    assert_eq!(bounds.map(|bounds| bounds[0]), Some([1.0, 4.5]));
}

#[test]
fn a_sweep_with_unread_limit_ordinals_takes_the_wrapper_range_and_reports_them() {
    let mut bytes = Vec::new();
    let mut extrusion = vec![0x03];
    extrusion.extend(numbers(&[0.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0]));
    // A line has one span, so the ordinals 2, 2 name nothing.
    extrusion.extend([0x09, 0x09]);
    frame(&mut bytes, 0x2c, &extrusion);
    let mut wrapper = vec![0x81, 0x03, 0x0f, 0x84];
    wrapper.extend(numbers(&[1.0, 3.0]));
    frame(&mut bytes, 0x24, &wrapper);
    let mut line = vec![0x03, 0x02, 0x00];
    line.extend(numbers(&[1.0, 1.0, 3.0]));
    frame(&mut bytes, 0x18, &line);
    frame(&mut bytes, 0x28, &cylinder_payload());
    let unread = crate::loss::CatiaLossCode::GeometryProfileLimitOrdinalsUnread.kind();

    with_carrier(&bytes, 0, &BTreeMap::new(), |carrier, refusal, _| {
        assert!(carrier.is_some());
        assert!(refusal.take_notes().iter().any(|note| note.code == unread));
    });
}
