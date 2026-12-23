// SPDX-License-Identifier: Apache-2.0
//! NURBS carrier decode tests over locally built fixed-record fixtures.

#![allow(clippy::unwrap_used)]
#![allow(clippy::default_trait_access)]

mod fixtures;
mod nodes;

use crate::test_support::encoded_xmt;
use crate::xt::lane::{
    array_record_at, curve_payload_at, inline_vertex_payload_at, surface_payload_at, ArrayValues,
};
use crate::xt::record::FixedLayout;
use crate::xt::topology::Graph;
use cadmpeg_ir::geometry::{
    pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3};

use self::fixtures::FIXTURE_LAYOUT;
use crate::test_support::fixed_record::{put_f64, put_ref, record};
use crate::test_support::fixed_streams::{
    bspline_partition_stream, extended_bspline_surface_stream,
};

use super::{CarrierRefusal, Curve, Pcurve, Surface};

const EPS_SHARED_NURBS_GEOMETRY: f64 = f64::EPSILON;

fn assert_same_f64s(actual: &[f64], expected: &[f64]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual - expected).abs() <= EPS_SHARED_NURBS_GEOMETRY);
    }
}

fn assert_same_points3(actual: &[Point3], expected: &[Point3]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual.x - expected.x).abs() <= EPS_SHARED_NURBS_GEOMETRY);
        assert!((actual.y - expected.y).abs() <= EPS_SHARED_NURBS_GEOMETRY);
        assert!((actual.z - expected.z).abs() <= EPS_SHARED_NURBS_GEOMETRY);
    }
}

fn assert_same_points2(actual: &[Point2], expected: &[Point2]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!((actual.u - expected.u).abs() <= EPS_SHARED_NURBS_GEOMETRY);
        assert!((actual.v - expected.v).abs() <= EPS_SHARED_NURBS_GEOMETRY);
    }
}

fn assert_same_weights(actual: Option<&[f64]>, expected: Option<&[f64]>) {
    match (actual, expected) {
        (Some(actual), Some(expected)) => assert_same_f64s(actual, expected),
        (None, None) => {}
        _ => panic!("shared and standalone NURBS weights differ"),
    }
}

fn assert_same_surfaces(actual: &[Surface], expected: &[Surface]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.pos, expected.pos);
        let (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(actual)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(expected)),
        ) = (&actual.geometry, &expected.geometry)
        else {
            panic!("shared and standalone surface kinds differ");
        };
        assert_eq!(actual.u_degree(), expected.u_degree());
        assert_eq!(actual.v_degree(), expected.v_degree());
        assert_eq!(actual.u_count(), expected.u_count());
        assert_eq!(actual.v_count(), expected.v_count());
        assert_eq!(actual.u_periodic(), expected.u_periodic());
        assert_eq!(actual.v_periodic(), expected.v_periodic());
        assert_eq!(actual.normal_reversed(), expected.normal_reversed());
        assert_same_f64s(actual.u_knots(), expected.u_knots());
        assert_same_f64s(actual.v_knots(), expected.v_knots());
        assert_same_points3(
            &actual.pole_grid().raw_points().concat(),
            &expected.pole_grid().raw_points().concat(),
        );
        assert_same_weights(
            actual
                .pole_grid()
                .weights()
                .map(|rows| rows.concat())
                .as_deref(),
            expected
                .pole_grid()
                .weights()
                .map(|rows| rows.concat())
                .as_deref(),
        );
    }
}

fn assert_same_curves(actual: &[Curve], expected: &[Curve]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.pos, expected.pos);
        let (
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(actual)),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(expected)),
        ) = (&actual.geometry, &expected.geometry)
        else {
            panic!("shared and standalone curve kinds differ");
        };
        assert_eq!(actual.degree(), expected.degree());
        assert_eq!(actual.periodic(), expected.periodic());
        assert_same_f64s(actual.knots(), expected.knots());
        assert_same_points3(
            &actual.pole_rows().raw_points(),
            &expected.pole_rows().raw_points(),
        );
        assert_same_weights(
            actual.pole_rows().weights().as_deref(),
            expected.pole_rows().weights().as_deref(),
        );
    }
}

fn assert_same_pcurves(actual: &[Pcurve], expected: &[Pcurve]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.pos, expected.pos);
        let (PcurveGeometry::Nurbs { nurbs: actual }, PcurveGeometry::Nurbs { nurbs: expected }) =
            (&actual.geometry, &expected.geometry)
        else {
            panic!("shared and standalone pcurve kinds differ");
        };
        assert_eq!(actual.degree(), expected.degree());
        assert_eq!(actual.periodic(), expected.periodic());
        assert_same_f64s(actual.knots(), expected.knots());
        assert_same_points2(
            &actual.pole_rows().raw_points(),
            &expected.pole_rows().raw_points(),
        );
        assert_same_weights(
            actual.pole_rows().weights().as_deref(),
            expected.pole_rows().weights().as_deref(),
        );
    }
}

/// The carriers that `decode` reads from the scanned lanes of `bytes`, with its
/// refusals.
fn scanned<T>(
    bytes: &[u8],
    decode: impl FnOnce(&Graph, &super::Lanes<'_>, &mut Vec<CarrierRefusal>) -> Vec<T>,
) -> (Vec<T>, Vec<CarrierRefusal>) {
    let graph = Graph::parse(bytes, &FIXTURE_LAYOUT);
    let lanes = super::scanned_lanes(&FIXTURE_LAYOUT.nurbs(), bytes, &graph);
    let mut refusals = Vec::new();
    let carriers = decode(&graph, &lanes, &mut refusals);
    (carriers, refusals)
}

fn surfaces(bytes: &[u8]) -> (Vec<Surface>, Vec<CarrierRefusal>) {
    scanned(bytes, |graph, lanes, refusals| {
        super::decode_surfaces(
            graph,
            &lanes.arrays,
            &lanes.surface_payloads,
            &lanes.surface_descriptors,
            refusals,
        )
    })
}

fn curves(bytes: &[u8]) -> (Vec<Curve>, Vec<CarrierRefusal>) {
    scanned(bytes, decode_curve_lanes)
}

fn pcurves(bytes: &[u8]) -> (Vec<Pcurve>, Vec<CarrierRefusal>) {
    scanned(bytes, decode_curve_lanes)
}

fn decode_curve_lanes<T: super::BCurveCarrier>(
    graph: &Graph,
    lanes: &super::Lanes<'_>,
    refusals: &mut Vec<CarrierRefusal>,
) -> Vec<T> {
    super::decode_b_curves(
        graph,
        &lanes.arrays,
        &lanes.curve_payloads,
        &lanes.curve_descriptors,
        refusals,
    )
}

fn assert_shared_parse_matches_standalone(stream: &[u8]) {
    let graph = Graph::parse(stream, &FIXTURE_LAYOUT);
    let shared = super::parse_with_graph(&FIXTURE_LAYOUT, stream, &graph);
    assert_same_surfaces(&shared.surfaces, &surfaces(stream).0);
    assert_same_curves(&shared.curves, &curves(stream).0);
    assert_same_pcurves(&shared.pcurves, &pcurves(stream).0);
}

#[test]
fn shared_nurbs_parse_matches_each_standalone_family_decoder() {
    assert_shared_parse_matches_standalone(&bspline_partition_stream());

    let mut pcurve_stream = bspline_partition_stream();
    let descriptor = pcurve_stream
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    put_ref(&mut pcurve_stream, descriptor + 10, 3);
    pcurve_stream[descriptor + 19] = 1;
    let payload = pcurve_stream
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("curve payload");
    for (index, value) in [0.0, 0.0, 1.0, 0.02, 0.0, 1.0].into_iter().enumerate() {
        put_f64(&mut pcurve_stream, payload + 15 + index * 8, value);
    }
    assert_shared_parse_matches_standalone(&pcurve_stream);
}

#[test]
fn nurbs_carriers_reject_nonfinite_millimeter_control_points() {
    let mut surface = bspline_partition_stream();
    let payload = surface
        .windows(4)
        .position(|window| window == [0, 125, 0, 21])
        .expect("surface payload");
    put_f64(&mut surface, payload + 97, f64::MAX);
    assert!(surfaces(&surface).0.is_empty());

    let mut curve = bspline_partition_stream();
    let payload = curve
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("curve payload");
    put_f64(&mut curve, payload + 15, f64::MAX);
    assert!(curves(&curve).0.is_empty());

    let descriptor = curve
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    put_ref(&mut curve, descriptor + 10, 3);
    curve[descriptor + 19] = 1;
    put_f64(&mut curve, payload + 15, f64::MAX);
    put_f64(&mut curve, payload + 31, f64::MIN_POSITIVE);
    assert!(pcurves(&curve).0.is_empty());
}

#[test]
fn nurbs_periodicity_uses_logical_flags_not_knot_types() {
    let mut surface = bspline_partition_stream();
    let surface_descriptor = surface
        .windows(4)
        .position(|window| window == [0, 126, 0, 20])
        .expect("surface descriptor");
    surface[surface_descriptor + 4] = 1;
    surface[surface_descriptor + 5] = 0;
    surface[surface_descriptor + 18] = 2;
    surface[surface_descriptor + 19] = 3;
    let [surface] = surfaces(&surface).0.try_into().expect("one surface");
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surface.geometry.solved() else {
        panic!("expected NURBS surface");
    };
    assert!(surface.u_periodic());
    assert!(!surface.v_periodic());

    let mut open_surface = bspline_partition_stream();
    let surface_descriptor = open_surface
        .windows(4)
        .position(|window| window == [0, 126, 0, 20])
        .expect("surface descriptor");
    open_surface[surface_descriptor + 4] = 0;
    open_surface[surface_descriptor + 18] = 6;
    let [open_surface] = surfaces(&open_surface).0.try_into().expect("one surface");
    let Some(SolvedSurfaceGeometry::Nurbs(open_surface)) = open_surface.geometry.solved() else {
        panic!("expected NURBS surface");
    };
    assert!(!open_surface.u_periodic());

    let mut curve = bspline_partition_stream();
    let curve_descriptor = curve
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    curve[curve_descriptor + 16] = 2;
    curve[curve_descriptor + 17] = 1;
    let [curve] = curves(&curve).0.try_into().expect("one curve");
    let Some(SolvedCurveGeometry::Nurbs(curve)) = curve.geometry.solved() else {
        panic!("expected NURBS curve");
    };
    assert!(curve.periodic());

    let mut open_curve = bspline_partition_stream();
    let curve_descriptor = open_curve
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    open_curve[curve_descriptor + 16] = 6;
    open_curve[curve_descriptor + 17] = 0;
    let [open_curve] = curves(&open_curve).0.try_into().expect("one curve");
    let Some(SolvedCurveGeometry::Nurbs(open_curve)) = open_curve.geometry.solved() else {
        panic!("expected NURBS curve");
    };
    assert!(!open_curve.periodic());

    let mut pcurve = bspline_partition_stream();
    let pcurve_descriptor = pcurve
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("pcurve descriptor");
    put_ref(&mut pcurve, pcurve_descriptor + 10, 3);
    pcurve[pcurve_descriptor + 19] = 1;
    pcurve[pcurve_descriptor + 16] = 6;
    pcurve[pcurve_descriptor + 17] = 0;
    let payload = pcurve
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("pcurve payload");
    for (index, value) in [0.0, 0.0, 1.0, 0.02, 0.0, 1.0].into_iter().enumerate() {
        put_f64(&mut pcurve, payload + 15 + index * 8, value);
    }
    let [pcurve] = pcurves(&pcurve).0.try_into().expect("one pcurve");
    let PcurveGeometry::Nurbs { nurbs } = pcurve.geometry else {
        panic!("expected NURBS pcurve");
    };
    assert!(!nurbs.periodic());
}

#[test]
fn nurbs_surface_retains_reversed_carrier_normal() {
    let mut stream = bspline_partition_stream();
    let surface = stream
        .windows(2)
        .position(|window| window == [0, 124])
        .expect("B_SURFACE record");
    stream[surface + 18] = b'-';

    let [surface] = surfaces(&stream).0.try_into().expect("one surface");
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surface.geometry.solved() else {
        panic!("expected NURBS surface");
    };

    assert!(surface.normal_reversed());
}

#[test]
fn nurbs_knot_type_values_do_not_select_periodicity_or_rationality() {
    for knot_type in 1u8..=6 {
        let mut surface = bspline_partition_stream();
        let surface_descriptor = surface
            .windows(4)
            .position(|window| window == [0, 126, 0, 20])
            .expect("surface descriptor");
        surface[surface_descriptor + 18] = knot_type;
        surface[surface_descriptor + 19] = knot_type;
        let [surface] = surfaces(&surface).0.try_into().expect("one surface");
        let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surface.geometry.solved() else {
            panic!("expected NURBS surface");
        };
        assert!(!surface.u_periodic() && !surface.v_periodic());

        let mut curve = bspline_partition_stream();
        let curve_descriptor = curve
            .windows(4)
            .position(|window| window == [0, 136, 0, 40])
            .expect("curve descriptor");
        curve[curve_descriptor + 16] = knot_type;
        let [curve] = curves(&curve).0.try_into().expect("one curve");
        let Some(SolvedCurveGeometry::Nurbs(curve)) = curve.geometry.solved() else {
            panic!("expected NURBS curve");
        };
        assert!(!curve.periodic());
        assert!(curve.weights().is_none());

        let mut pcurve = bspline_partition_stream();
        let pcurve_descriptor = pcurve
            .windows(4)
            .position(|window| window == [0, 136, 0, 40])
            .expect("curve descriptor");
        put_ref(&mut pcurve, pcurve_descriptor + 10, 3);
        pcurve[pcurve_descriptor + 19] = 1;
        pcurve[pcurve_descriptor + 16] = knot_type;
        let payload = pcurve
            .windows(4)
            .position(|window| window == [0, 135, 0, 41])
            .expect("pcurve payload");
        for (index, value) in [0.0, 0.0, 1.0, 0.02, 0.0, 1.0].into_iter().enumerate() {
            put_f64(&mut pcurve, payload + 15 + index * 8, value);
        }
        let [pcurve] = pcurves(&pcurve).0.try_into().expect("one pcurve");
        let PcurveGeometry::Nurbs { nurbs } = pcurve.geometry else {
            panic!("expected NURBS pcurve");
        };
        assert!(!nurbs.periodic());
        assert_eq!(nurbs.pole_rows().weights(), Some(vec![1.0, 1.0]));
    }
}

#[test]
fn nurbs_scanners_defer_unreferenced_lane_materialization() {
    const ARRAY_CANDIDATES: usize = 128;
    const ARRAY_COUNT: usize = 65_535;
    const PAYLOAD_CANDIDATES: usize = 64;
    const PAYLOAD_COUNT: usize = 32_768;
    let mut arrays = [0].repeat(ARRAY_CANDIDATES * 8 + 8 + ARRAY_COUNT * 2);
    for index in 0..ARRAY_CANDIDATES {
        let pos = index * 8;
        let reference = u16::try_from(index + 11).expect("fixture value fits u16");
        arrays[pos..pos + 2].copy_from_slice(&[0, 127]);
        arrays[pos + 4..pos + 6].copy_from_slice(
            &(u16::try_from(ARRAY_COUNT).expect("fixture value fits u16")).to_be_bytes(),
        );
        arrays[pos + 6..pos + 8].copy_from_slice(&reference.to_be_bytes());
    }
    let parsed_arrays = super::arrays(&arrays);
    assert_eq!(parsed_arrays.u16s.len(), ARRAY_CANDIDATES);
    assert!(curves(&arrays).0.is_empty());

    let mut payloads = [0].repeat(PAYLOAD_CANDIDATES * 16 + 15 + PAYLOAD_COUNT * 8);
    for index in 0..PAYLOAD_CANDIDATES {
        let pos = index * 16;
        let reference = u16::try_from(index + 11).expect("fixture value fits u16");
        payloads[pos..pos + 2].copy_from_slice(&[0, 135]);
        payloads[pos + 2..pos + 4].copy_from_slice(&reference.to_be_bytes());
        payloads[pos + 9..pos + 13].copy_from_slice(
            &(u32::try_from(PAYLOAD_COUNT).expect("fixture value fits u32")).to_be_bytes(),
        );
        payloads[pos + 13..pos + 15].copy_from_slice(&1u16.to_be_bytes());
    }
    let parsed_payloads = super::curve_payloads(&payloads);
    assert_eq!(parsed_payloads.len(), PAYLOAD_CANDIDATES);
    assert!(curves(&payloads).0.is_empty());
}

#[test]
fn nurbs_accepts_encoded_cardinality_without_arbitrary_ceiling() {
    fn curve_stream(degree: u16, poles: u16) -> Vec<u8> {
        assert!(poles > degree);
        let distinct = usize::from(poles) + 1;
        let mut stream = Vec::new();

        let mut wrapper = record(134, 23);
        put_ref(&mut wrapper, 2, 50);
        wrapper[18] = b'+';
        put_ref(&mut wrapper, 19, 40);
        put_ref(&mut wrapper, 21, 41);
        stream.extend(wrapper);

        let mut descriptor = record(136, 30);
        put_ref(&mut descriptor, 2, 40);
        put_ref(&mut descriptor, 4, degree);
        put_ref(&mut descriptor, 8, poles);
        put_ref(&mut descriptor, 10, 3);
        put_ref(
            &mut descriptor,
            14,
            u16::try_from(distinct).expect("fixture value fits u16"),
        );
        descriptor[16] = 2;
        descriptor[20] = 2;
        for (index, reference) in [44, 42, 43].into_iter().enumerate() {
            put_ref(&mut descriptor, 21 + index * 3, reference);
        }
        stream.extend(descriptor);

        let value_count = usize::from(poles) * 3;
        let mut payload = record(135, 15 + value_count * 8);
        put_ref(&mut payload, 2, 41);
        payload[9..13].copy_from_slice(
            &(u32::try_from(value_count).expect("fixture value fits u32")).to_be_bytes(),
        );
        put_ref(&mut payload, 13, 44);
        for pole in 0..usize::from(poles) {
            let at = 15 + pole * 24;
            put_f64(
                &mut payload,
                at,
                cadmpeg_core::convert::f64_from_index(pole)
                    .expect("fixture integer is exactly representable")
                    * 0.01,
            );
            put_f64(&mut payload, at + 8, 0.0);
            put_f64(&mut payload, at + 16, 0.0);
        }
        stream.extend(payload);

        let mut multiplicities = record(127, 8 + distinct * 2);
        multiplicities[4..6].copy_from_slice(
            &(u16::try_from(distinct).expect("fixture value fits u16")).to_be_bytes(),
        );
        put_ref(&mut multiplicities, 6, 42);
        put_ref(&mut multiplicities, 8, degree + 1);
        for index in 1..distinct {
            put_ref(&mut multiplicities, 8 + index * 2, 1);
        }
        stream.extend(multiplicities);

        let mut knots = record(128, 8 + distinct * 8);
        knots[4..6].copy_from_slice(
            &(u16::try_from(distinct).expect("fixture value fits u16")).to_be_bytes(),
        );
        put_ref(&mut knots, 6, 43);
        for index in 0..distinct {
            put_f64(
                &mut knots,
                8 + index * 8,
                cadmpeg_core::convert::f64_from_index(index)
                    .expect("fixture integer is exactly representable"),
            );
        }
        stream.extend(knots);
        stream
    }

    fn surface_stream(u_degree: u16, u_poles: u16, v_degree: u16, v_poles: u16) -> Vec<u8> {
        assert!(u_poles > u_degree && v_poles > v_degree);
        let u_distinct = usize::from(u_poles) + 1;
        let v_distinct = usize::from(v_poles) + 1;
        let poles = usize::from(u_poles) * usize::from(v_poles);
        let mut stream = Vec::new();

        let mut wrapper = record(124, 23);
        put_ref(&mut wrapper, 2, 10);
        wrapper[18] = b'+';
        put_ref(&mut wrapper, 19, 20);
        put_ref(&mut wrapper, 21, 21);
        stream.extend(wrapper);

        let mut descriptor = record(126, 49);
        put_ref(&mut descriptor, 2, 20);
        put_ref(&mut descriptor, 6, u_degree);
        put_ref(&mut descriptor, 8, v_degree);
        put_ref(&mut descriptor, 12, u_poles);
        put_ref(&mut descriptor, 16, v_poles);
        descriptor[18] = 2;
        descriptor[19] = 2;
        descriptor[20..24].copy_from_slice(
            &(u32::try_from(u_distinct).expect("fixture value fits u32")).to_be_bytes(),
        );
        descriptor[24..28].copy_from_slice(
            &(u32::try_from(v_distinct).expect("fixture value fits u32")).to_be_bytes(),
        );
        put_ref(&mut descriptor, 32, 3);
        for (index, reference) in [22, 30, 31, 32, 33].into_iter().enumerate() {
            put_ref(&mut descriptor, 34 + index * 3, reference);
        }
        stream.extend(descriptor);

        let value_count = poles * 3;
        let mut payload = record(125, 97 + value_count * 8);
        put_ref(&mut payload, 2, 21);
        payload[90] = b'+';
        payload[91..95].copy_from_slice(
            &(u32::try_from(value_count).expect("fixture value fits u32")).to_be_bytes(),
        );
        put_ref(&mut payload, 95, 22);
        for v in 0..usize::from(v_poles) {
            for u in 0..usize::from(u_poles) {
                let at = 97 + (v * usize::from(u_poles) + u) * 24;
                put_f64(
                    &mut payload,
                    at,
                    cadmpeg_core::convert::f64_from_index(u)
                        .expect("fixture integer is exactly representable")
                        * 0.001,
                );
                put_f64(
                    &mut payload,
                    at + 8,
                    cadmpeg_core::convert::f64_from_index(v)
                        .expect("fixture integer is exactly representable")
                        * 0.001,
                );
                put_f64(&mut payload, at + 16, 0.0);
            }
        }
        stream.extend(payload);

        for (reference, degree, distinct) in
            [(30, u_degree, u_distinct), (31, v_degree, v_distinct)]
        {
            let mut multiplicities = record(127, 8 + distinct * 2);
            multiplicities[4..6].copy_from_slice(
                &(u16::try_from(distinct).expect("fixture value fits u16")).to_be_bytes(),
            );
            put_ref(&mut multiplicities, 6, reference);
            put_ref(&mut multiplicities, 8, degree + 1);
            for index in 1..distinct {
                put_ref(&mut multiplicities, 8 + index * 2, 1);
            }
            stream.extend(multiplicities);
        }
        for (reference, distinct) in [(32, u_distinct), (33, v_distinct)] {
            let mut knots = record(128, 8 + distinct * 8);
            knots[4..6].copy_from_slice(
                &(u16::try_from(distinct).expect("fixture value fits u16")).to_be_bytes(),
            );
            put_ref(&mut knots, 6, reference);
            for index in 0..distinct {
                put_f64(
                    &mut knots,
                    8 + index * 8,
                    cadmpeg_core::convert::f64_from_index(index)
                        .expect("fixture integer is exactly representable"),
                );
            }
            stream.extend(knots);
        }
        stream
    }

    let [high_degree] = curves(&curve_stream(11, 12))
        .0
        .try_into()
        .expect("one high-degree curve");
    let Some(SolvedCurveGeometry::Nurbs(high_degree)) = high_degree.geometry.solved() else {
        panic!("expected high-degree NURBS curve");
    };
    assert_eq!(high_degree.degree(), 11);
    assert_eq!(high_degree.control_points().len(), 12);
    assert_eq!(high_degree.knots().len(), 24);

    let [wide_curve] = curves(&curve_stream(1, 5000))
        .0
        .try_into()
        .expect("one wide curve");
    let Some(SolvedCurveGeometry::Nurbs(wide_curve)) = wide_curve.geometry.solved() else {
        panic!("expected wide NURBS curve");
    };
    assert_eq!(wide_curve.control_points().len(), 5000);
    assert_eq!(wide_curve.knots().len(), 5002);

    let [wide_surface] = surfaces(&surface_stream(1, 2001, 1, 2))
        .0
        .try_into()
        .expect("one wide surface");
    let Some(SolvedSurfaceGeometry::Nurbs(wide_surface)) = wide_surface.geometry.solved() else {
        panic!("expected wide NURBS surface");
    };
    assert_eq!(wide_surface.poles().len(), 4002);
    assert_eq!(wide_surface.u_knots().len(), 2003);
    assert_eq!(wide_surface.v_knots().len(), 4);

    let mut wide_curve_pole_count = curve_stream(1, 12);
    let curve_descriptor = wide_curve_pole_count
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    wide_curve_pole_count[curve_descriptor + 6] = 1;
    assert!(curves(&wide_curve_pole_count).0.is_empty());

    let mut wide_curve_distinct_count = curve_stream(1, 12);
    wide_curve_distinct_count[curve_descriptor + 12] = 1;
    assert!(curves(&wide_curve_distinct_count).0.is_empty());

    let mut wide_surface_pole_count = surface_stream(1, 2, 1, 2);
    let surface_descriptor = wide_surface_pole_count
        .windows(4)
        .position(|window| window == [0, 126, 0, 20])
        .expect("surface descriptor");
    wide_surface_pole_count[surface_descriptor + 10] = 1;
    assert!(surfaces(&wide_surface_pole_count).0.is_empty());

    let mut wide_surface_distinct_count = surface_stream(1, 2, 1, 2);
    wide_surface_distinct_count[surface_descriptor + 20] = 1;
    assert!(surfaces(&wide_surface_distinct_count).0.is_empty());
}

#[test]
fn nurbs_carriers_reject_invalid_basis_cardinality() {
    let mut surface = bspline_partition_stream();
    let descriptor = surface
        .windows(4)
        .position(|window| window == [0, 126, 0, 20])
        .expect("surface descriptor");
    put_ref(&mut surface, descriptor + 6, 2);
    assert!(surfaces(&surface).0.is_empty());

    let mut curve = bspline_partition_stream();
    let descriptor = curve
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    put_ref(&mut curve, descriptor + 4, 2);
    assert!(curves(&curve).0.is_empty());

    put_ref(&mut curve, descriptor + 10, 3);
    curve[descriptor + 19] = 1;
    assert!(pcurves(&curve).0.is_empty());

    let mut short_knots = bspline_partition_stream();
    let multiplicities = short_knots
        .windows(12)
        .position(|record| record[..2] == [0, 127] && record[6..8] == 42u16.to_be_bytes())
        .expect("curve multiplicities");
    put_ref(&mut short_knots, multiplicities + 10, 1);
    assert!(curves(&short_knots).0.is_empty());
}

#[test]
fn nurbs_surface_rejects_mismatched_descriptor_payload_reference() {
    let mut stream = extended_bspline_surface_stream();
    assert_eq!(surfaces(&stream).0.len(), 1);
    let payload = encoded_xmt(40_001);
    let mut marked = 125u16.to_be_bytes().to_vec();
    marked.extend(&payload);
    let at = stream
        .windows(marked.len())
        .position(|window| window == marked)
        .expect("descriptor payload reference")
        + 2;
    stream.splice(at..at + payload.len(), encoded_xmt(40_002));
    assert!(surfaces(&stream).0.is_empty());
}

#[test]
fn nurbs_carriers_reject_duplicate_support_identities() {
    fn duplicate_record(stream: &mut Vec<u8>, tag: u8, xmt_offset: usize, xmt: u16, len: usize) {
        let start = stream
            .windows(len)
            .rposition(|record| {
                record[..2] == [0, tag] && record[xmt_offset..xmt_offset + 2] == xmt.to_be_bytes()
            })
            .expect("support record");
        let duplicate = stream[start..start + len].to_vec();
        stream.extend(duplicate);
    }

    for (tag, xmt_offset, xmt, len) in [
        (126, 2, 20, 49),
        (125, 2, 21, 193),
        (127, 6, 30, 12),
        (128, 6, 32, 24),
    ] {
        let mut stream = bspline_partition_stream();
        duplicate_record(&mut stream, tag, xmt_offset, xmt, len);
        assert!(surfaces(&stream).0.is_empty(), "duplicate type {tag}");
    }

    for (tag, xmt_offset, xmt, len) in [
        (136, 2, 40, 30),
        (135, 2, 41, 63),
        (127, 6, 42, 12),
        (128, 6, 43, 24),
    ] {
        let mut stream = bspline_partition_stream();
        duplicate_record(&mut stream, tag, xmt_offset, xmt, len);
        assert!(curves(&stream).0.is_empty(), "duplicate type {tag}");
    }
}

#[test]
fn nurbs_decodes_descriptors_at_the_stream_boundary() {
    fn move_record_to_end(stream: &mut Vec<u8>, tag: u8, xmt: u16, len: usize) {
        let start = stream
            .windows(len)
            .position(|record| record[..2] == [0, tag] && record[2..4] == xmt.to_be_bytes())
            .expect("descriptor record");
        let record = stream.drain(start..start + len).collect::<Vec<_>>();
        stream.extend(record);
    }

    let mut surface = bspline_partition_stream();
    move_record_to_end(&mut surface, 126, 20, 49);
    assert_eq!(surfaces(&surface).0.len(), 1);

    let mut curve = bspline_partition_stream();
    move_record_to_end(&mut curve, 136, 40, 30);
    assert_eq!(curves(&curve).0.len(), 1);
}

#[test]
fn nurbs_decodes_extended_xmt_arrays_payload_and_long_surface_descriptor() {
    let surfaces = surfaces(&extended_bspline_surface_stream()).0;
    assert_eq!(surfaces.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surfaces[0].geometry.solved() else {
        panic!("expected NURBS surface");
    };
    assert_eq!(surface.u_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(surface.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    let poles = surface.poles();
    assert_eq!(poles.len(), 4);
    assert_eq!(poles[3].y, 20.0);
}

#[test]
fn nurbs_decodes_escaped_surface_payload_envelope() {
    let mut stream = bspline_partition_stream();
    let payload = stream
        .windows(4)
        .position(|window| window == [0, 125, 0, 21])
        .expect("surface payload");
    stream.insert(payload + 2, 0xff);

    let surfaces = surfaces(&stream).0;
    assert_eq!(surfaces.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surfaces[0].geometry.solved() else {
        panic!("expected NURBS surface");
    };
    let poles = surface.poles();
    assert_eq!(poles.len(), 4);
    assert_eq!(poles[3].y, 20.0);
}

#[test]
fn nurbs_mixed_surface_layouts_do_not_prove_coalescence() {
    let mut stream = bspline_partition_stream();
    stream.extend(short_surface_descriptor());

    let surfaces = surfaces(&stream).0;
    assert!(surfaces.is_empty());
}

#[test]
fn nurbs_mixed_curve_layouts_do_not_prove_coalescence() {
    let mut stream = bspline_partition_stream();
    stream.extend(compact_curve_descriptor([0, 0, 0, 0]));

    let curves = curves(&stream).0;
    assert!(curves.is_empty());
}

#[test]
fn nurbs_decodes_escaped_curve_descriptor_and_payload_count() {
    let mut stream = bspline_partition_stream();
    let descriptor = stream
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    stream.insert(descriptor + 2, 0xff);
    let payload = stream
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("curve payload");
    stream.insert(payload + 2, 0xff);
    stream.insert(payload + 10, 0xff);

    let curves = curves(&stream).0;
    assert_eq!(curves.len(), 1);
    let Some(SolvedCurveGeometry::Nurbs(curve)) = curves[0].geometry.solved() else {
        panic!("expected NURBS curve");
    };
    assert_eq!(curve.control_points().len(), 2);
    assert_eq!(curve.control_points()[1].x, 20.0);
}

#[test]
fn nurbs_compact_curve_descriptor_survives_a_status_prefix_collision() {
    let stream = replace_descriptor(
        [0, 136, 0, 40],
        30,
        &[compact_curve_descriptor([0, 0, 0, 1])],
    );
    let descriptor = stream
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    let (_, parsed, _) =
        super::curve_descriptor_at(&FIXTURE_LAYOUT.nurbs(), &stream, descriptor, true).unwrap();
    assert!(matches!(
        parsed.references,
        super::CurveDescriptorReferences::Compact(_)
    ));
}

#[test]
fn compact_and_short_control_references_leave_carriers_unresolved() {
    let surface = replace_descriptor([0, 126, 0, 20], 49, &[short_surface_descriptor()]);
    assert!(surfaces(&surface).0.is_empty());
    assert_eq!(unresolved_families(&surface), ["B_SURFACE"]);

    let curve = replace_descriptor(
        [0, 136, 0, 40],
        30,
        &[compact_curve_descriptor([0, 0, 0, 0])],
    );
    assert!(curves(&curve).0.is_empty());
    assert!(pcurves(&curve).0.is_empty());
    assert_eq!(unresolved_families(&curve), ["B_CURVE"]);
}

/// The short type-126 layout: two-byte references at `+34` and a type-125
/// payload reference.
fn short_surface_descriptor() -> Vec<u8> {
    let mut descriptor = record(126, 48);
    put_ref(&mut descriptor, 2, 20);
    put_ref(&mut descriptor, 6, 1);
    put_ref(&mut descriptor, 8, 1);
    put_ref(&mut descriptor, 12, 2);
    put_ref(&mut descriptor, 16, 2);
    descriptor[18] = 5;
    descriptor[19] = 5;
    descriptor[20..24].copy_from_slice(&2u32.to_be_bytes());
    descriptor[24..28].copy_from_slice(&2u32.to_be_bytes());
    for (index, reference) in [22, 30, 31, 32, 33, 125, 21].into_iter().enumerate() {
        put_ref(&mut descriptor, 34 + index * 2, reference);
    }
    descriptor
}

/// The compact type-136 layout with the flag bytes `flags`: two-byte
/// references at `+21`.
fn compact_curve_descriptor(flags: [u8; 4]) -> Vec<u8> {
    let mut descriptor = record(136, 27);
    put_ref(&mut descriptor, 2, 40);
    put_ref(&mut descriptor, 4, 1);
    put_ref(&mut descriptor, 8, 2);
    put_ref(&mut descriptor, 10, 3);
    put_ref(&mut descriptor, 14, 2);
    descriptor[16] = 5;
    descriptor[17..21].copy_from_slice(&flags);
    for (index, reference) in [44, 42, 43].into_iter().enumerate() {
        put_ref(&mut descriptor, 21 + index * 2, reference);
    }
    descriptor
}

#[test]
fn nurbs_decodes_dimension_four_rational_curve() {
    let mut stream = bspline_partition_stream();
    let descriptor = stream
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    put_ref(&mut stream, descriptor + 10, 4);
    stream[descriptor + 19] = 1;

    let payload = stream
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("curve payload");
    let old_payload_len = 15 + 6 * 8;
    let mut rational_payload = record(135, 15 + 8 * 8);
    put_ref(&mut rational_payload, 2, 41);
    rational_payload[9..13].copy_from_slice(&8u32.to_be_bytes());
    put_ref(&mut rational_payload, 13, 44);
    for (index, value) in [0.0, 0.0, 0.0, 1.0, 0.04, 0.0, 0.0, 2.0]
        .into_iter()
        .enumerate()
    {
        put_f64(&mut rational_payload, 15 + index * 8, value);
    }
    stream.splice(payload..payload + old_payload_len, rational_payload);

    let curves = curves(&stream).0;
    assert_eq!(curves.len(), 1);
    let Some(SolvedCurveGeometry::Nurbs(curve)) = curves[0].geometry.solved() else {
        panic!("expected NURBS curve");
    };
    assert_eq!(curve.pole_rows().weights(), Some(vec![1.0, 2.0]));
    assert_eq!(curve.control_points()[1].x, 20.0);
}

#[test]
fn a_refused_curve_carrier_is_stated_not_dropped() {
    let mut stream = bspline_partition_stream();
    let knots = (0..stream.len() - 8)
        .find(|position| {
            stream[*position] == 0
                && stream[position + 1] == 128
                && stream[position + 6] == 0
                && stream[position + 7] == 43
        })
        .expect("curve knot array");
    // State the distinct knots in decreasing order. The count still agrees
    // with the degree and the pole count, so the record is a curve record of
    // the right kind and the carrier is the reader that refuses it.
    put_f64(&mut stream, knots + 8, 1.0);
    put_f64(&mut stream, knots + 16, 0.0);
    let (curves, refusals) = curves(&stream);
    assert!(curves.is_empty(), "the refused record states no curve");
    let [refusal] = refusals.as_slice() else {
        panic!("the refusal is stated once, got {refusals:?}");
    };
    assert_eq!(refusal.family, "B_CURVE");
    assert!(
        matches!(
            &refusal.refusal,
            crate::geometry::nurbs::Refusal::Lanes(error) if !error.to_string().is_empty()
        ),
        "the refusal carries the carrier's own text"
    );
}

#[test]
fn nurbs_surface_reads_sense_after_extended_common_header_reference() {
    let mut stream = bspline_partition_stream();
    let at = stream
        .windows(4)
        .position(|bytes| bytes == [0, 124, 0, 10])
        .unwrap();
    stream[at + 18] = b'-';
    stream.splice(at + 8..at + 10, [0xff, 0xfe, 0, 2]);
    let decoded = surfaces(&stream).0;
    assert_eq!(decoded.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = decoded[0].geometry.solved() else {
        panic!("expected NURBS surface");
    };
    assert!(surface.normal_reversed());
}

#[test]
fn nurbs_low_nonnull_identities_resolve_owned_carriers() {
    let mut bytes = bspline_partition_stream();
    let find = |bytes: &[u8], tag: u8, identity: u16| {
        let [high, low] = identity.to_be_bytes();
        bytes
            .windows(4)
            .position(|lane| lane == [0, tag, high, low])
            .unwrap()
    };
    let surface = find(&bytes, 124, 10);
    let surface_desc = find(&bytes, 126, 20);
    let surface_data = surface_desc + 49;
    assert_eq!(&bytes[surface_data..surface_data + 4], &[0, 125, 0, 21]);
    let curve = find(&bytes, 134, 50);
    let curve_desc = find(&bytes, 136, 40);
    let curve_data = find(&bytes, 135, 41);
    put_ref(&mut bytes, surface + 19, 2);
    put_ref(&mut bytes, surface + 21, 3);
    put_ref(&mut bytes, surface_desc + 2, 2);
    put_ref(&mut bytes, surface_data + 2, 3);
    put_ref(&mut bytes, curve + 19, 4);
    put_ref(&mut bytes, curve + 21, 5);
    put_ref(&mut bytes, curve_desc + 2, 4);
    put_ref(&mut bytes, curve_data + 2, 5);
    let find_array = |tag, identity: u16| {
        let [high, low] = identity.to_be_bytes();
        bytes
            .windows(8)
            .position(|lane| lane[0..2] == [0, tag] && lane[6..8] == [high, low])
            .unwrap()
    };
    let mult = find_array(127, 42);
    let knot = find_array(128, 43);
    put_ref(&mut bytes, mult + 6, 6);
    put_ref(&mut bytes, knot + 6, 7);
    put_ref(&mut bytes, curve_desc + 24, 6);
    put_ref(&mut bytes, curve_desc + 27, 7);
    assert!(surface_payload_at(&bytes, surface_data).is_some());
    assert!(super::surface_descriptor_at(&FIXTURE_LAYOUT.nurbs(), &bytes, surface_desc).is_some());
    assert!(curve_payload_at(&bytes, curve_data).is_some());
    assert!(
        super::curve_descriptor_at(&FIXTURE_LAYOUT.nurbs(), &bytes, curve_desc, true).is_some()
    );
    assert_eq!(surfaces(&bytes).0.len(), 1);
    assert_eq!(curves(&bytes).0.len(), 1);
}

#[test]
fn nurbs_curve_payloads_admit_every_low_nonnull_identity() {
    let payload_for = |identity: u16| {
        let mut bytes = vec![0, 135];
        bytes.extend_from_slice(&identity.to_be_bytes());
        bytes.extend_from_slice(&[0; 5]);
        bytes.extend_from_slice(&1_u32.to_be_bytes());
        bytes.extend_from_slice(&1_u16.to_be_bytes());
        bytes.extend_from_slice(&0.0_f64.to_be_bytes());
        bytes
    };
    for identity in 2..=10_u16 {
        let bytes = payload_for(identity);
        let (xmt, payload, lanes) =
            curve_payload_at(&bytes, 0).expect("a low non-null identity is admitted");
        assert_eq!(xmt, u32::from(identity));
        assert_eq!(payload.value_count(), 1);
        assert_eq!(lanes.end, bytes.len());
    }
    for identity in [0_u16, 1] {
        assert!(curve_payload_at(&payload_for(identity), 0).is_none());
    }
}

#[test]
fn nurbs_singleton_arrays_admit_low_nonnull_identities() {
    for (tag, identity) in [(127, 2_u16), (128, 5)] {
        let mut bytes = vec![0, tag, 0, 0, 0, 1];
        bytes.extend_from_slice(&identity.to_be_bytes());
        if tag == 127 {
            bytes.extend_from_slice(&1_u16.to_be_bytes());
        } else {
            bytes.extend_from_slice(&0.0_f64.to_be_bytes());
        }
        let array = array_record_at(&bytes, 0).unwrap();
        assert_eq!(array.reference, u32::from(identity));
        let raw = match array.values {
            ArrayValues::U16(raw) | ArrayValues::F64(raw) => raw,
        };
        assert_eq!(raw.as_ptr_range().end, bytes.as_ptr_range().end);
    }
}

#[test]
fn nurbs_surface_payloads_admit_low_nonnull_identity() {
    for identity in [0_u16, 1, 2, 10] {
        let mut bytes = vec![0, 125];
        bytes.extend_from_slice(&identity.to_be_bytes());
        bytes.extend_from_slice(&[0; 87]);
        bytes.extend_from_slice(&1_u32.to_be_bytes());
        bytes.extend_from_slice(&1_u16.to_be_bytes());
        bytes.extend_from_slice(&0.0_f64.to_be_bytes());
        let result = surface_payload_at(&bytes, 0).map(|(xmt, _, lanes)| (xmt, lanes.end));
        assert_eq!(
            result,
            (identity > 1).then_some((u32::from(identity), bytes.len()))
        );
    }
}

#[test]
fn nurbs_arrays_admit_u32_counts_and_preserve_requested_prefixes() {
    for (tag, width) in [(127, 2), (128, 8)] {
        for escaped in [false, true] {
            for count in [65_536_u32, 65_537] {
                let mut bytes = vec![0, tag];
                if escaped {
                    bytes.push(0xff);
                }
                bytes.extend_from_slice(&count.to_be_bytes());
                bytes.extend_from_slice(&42_u16.to_be_bytes());
                let values_at = bytes.len();
                for _ in 0..count {
                    if width == 2 {
                        bytes.extend_from_slice(&3_u16.to_be_bytes());
                    } else {
                        bytes.extend_from_slice(&2.5_f64.to_be_bytes());
                    }
                }
                crate::test_support::with_decode_context(|_ctx| {
                    let array = array_record_at(&bytes, 0).unwrap();
                    assert_eq!(array.reference, 42);
                    let raw = match array.values {
                        ArrayValues::U16(raw) | ArrayValues::F64(raw) => raw,
                    };
                    assert_eq!(
                        raw.as_ptr_range(),
                        bytes[values_at..values_at + usize::try_from(count).unwrap() * width]
                            .as_ptr_range()
                    );
                    if width == 2 {
                        assert_eq!(array.values.u16_prefix(2).unwrap(), vec![3, 3]);
                    } else {
                        assert_eq!(array.values.f64_prefix(2).unwrap(), vec![2.5, 2.5]);
                    }
                    let indexed = super::arrays(&bytes);
                    let values = if width == 2 {
                        indexed.u16s.get(&42)
                    } else {
                        indexed.f64s.get(&42)
                    }
                    .unwrap()
                    .unwrap();
                    let raw = match values {
                        ArrayValues::U16(raw) | ArrayValues::F64(raw) => raw,
                    };
                    assert_eq!(raw.len(), usize::try_from(count).unwrap() * width);
                    assert!(array_record_at(&bytes[..bytes.len() - 1], 0).is_none());
                });
            }
        }
    }
}

#[test]
fn nurbs_array_count_requires_nonempty_complete_storage_and_nonnull_identity() {
    for tag in [127, 128] {
        for count in [0_u32, 65_536, u32::MAX] {
            let mut bytes = vec![0, tag];
            bytes.extend_from_slice(&count.to_be_bytes());
            bytes.extend_from_slice(&42_u16.to_be_bytes());
            crate::test_support::with_decode_context(|_ctx| {
                assert!(array_record_at(&bytes, 0).is_none());
            });
        }
        for identity in [0_u16, 1] {
            let mut bytes = vec![0, tag];
            bytes.extend_from_slice(&1_u32.to_be_bytes());
            bytes.extend_from_slice(&identity.to_be_bytes());
            bytes.extend_from_slice(&[0; 8][..if tag == 127 { 2 } else { 8 }]);
            crate::test_support::with_decode_context(|_ctx| {
                assert!(array_record_at(&bytes, 0).is_none());
            });
        }
    }
}

#[test]
fn declared_rational_dimension_three_controls_are_uv_not_model_xyz() {
    let stream = declared_curve(3, true, &[2.0, 4.0, 2.0, 9.0, 12.0, 3.0]);
    assert!(curves(&stream).0.is_empty());
    let curves = pcurves(&stream).0;
    assert_eq!(curves.len(), 1);
    let PcurveGeometry::Nurbs { nurbs: curve } = &curves[0].geometry else {
        panic!("expected parameter-space NURBS");
    };
    assert_eq!(
        curve.pole_rows().raw_points(),
        vec![Point2 { u: 1.0, v: 2.0 }, Point2 { u: 3.0, v: 4.0 }]
    );
}

#[test]
fn declared_curve_dimension_rational_and_count_must_agree() {
    let xyz = declared_curve(3, false, &[0.0, 0.0, 0.0, 0.02, 0.0, 0.0]);
    assert_eq!(curves(&xyz).0.len(), 1);
    assert!(pcurves(&xyz).0.is_empty());
    let homogeneous = declared_curve(4, false, &[0.0, 0.0, 0.0, 1.0, 0.02, 0.0, 0.0, 1.0]);
    assert_eq!(curves(&homogeneous).0.len(), 1);
    assert!(pcurves(&homogeneous).0.is_empty());
    for (dimension, rational, values) in [
        (4, true, vec![0.0, 0.0, 1.0, 0.02, 0.0, 1.0]),
        (3, true, vec![0.0, 0.0, -1.0, 0.02, 0.0, 1.0]),
        (3, true, vec![0.0, 0.0, 0.0, 0.02, 0.0, 1.0]),
    ] {
        let stream = declared_curve(dimension, rational, &values);
        assert!(curves(&stream).0.is_empty());
        assert!(pcurves(&stream).0.is_empty());
    }
}

#[test]
fn a_refused_model_space_curve_is_refused_once() {
    let stream = declared_curve(3, false, &[f64::MAX, 0.0, 0.0, 0.02, 0.0, 0.0]);
    let (curves, curve_refusals) = curves(&stream);
    let (pcurves, pcurve_refusals) = pcurves(&stream);
    assert!(curves.is_empty() && pcurves.is_empty());
    assert_eq!(curve_refusals.len(), 1);
    assert!(pcurve_refusals.is_empty());
}

fn declared_curve(dimension: u16, rational: bool, values: &[f64]) -> Vec<u8> {
    let mut stream = bspline_partition_stream();
    let at = stream
        .windows(4)
        .position(|w| w == [0, 136, 0, 40])
        .unwrap();
    let mut descriptor = vec![0, 136, 0, 40, 0, 1];
    descriptor.extend_from_slice(&2u32.to_be_bytes());
    descriptor.extend_from_slice(&dimension.to_be_bytes());
    descriptor.extend_from_slice(&2u32.to_be_bytes());
    descriptor.extend_from_slice(&[5, 0, 0, u8::from(rational), 1]);
    for reference in [44u16, 42, 43] {
        descriptor.extend_from_slice(&reference.to_be_bytes());
        descriptor.push(0);
    }
    stream.splice(at..at + 30, descriptor);
    let at = stream
        .windows(4)
        .position(|w| w == [0, 135, 0, 41])
        .unwrap();
    let mut payload = record(135, 15 + values.len() * 8);
    put_ref(&mut payload, 2, 41);
    payload[9..13].copy_from_slice(&u32::try_from(values.len()).unwrap().to_be_bytes());
    put_ref(&mut payload, 13, 44);
    for (index, value) in values.iter().enumerate() {
        put_f64(&mut payload, 15 + index * 8, *value);
    }
    stream.splice(at..at + 15 + 6 * 8, payload);
    stream
}

#[test]
fn declared_surface_dimension_rational_and_count_constrain_the_grid() {
    let weighted = [
        0.0, 0.0, 0.0, 1.0, 0.0, 0.04, 0.0, 2.0, 0.03, 0.0, 0.0, 3.0, 0.04, 0.08, 0.0, 4.0,
    ];
    let stream = declared_surface(4, true, &weighted);
    let surfaces = surfaces(&stream).0;
    assert_eq!(surfaces.len(), 1);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surfaces[0].geometry.solved() else {
        panic!("expected weighted NURBS surface");
    };
    assert_same_points3(
        &surface.pole_grid().raw_points().concat(),
        &[
            Point3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Point3 {
                x: 0.0,
                y: 20.0,
                z: 0.0,
            },
            Point3 {
                x: 10.0,
                y: 0.0,
                z: 0.0,
            },
            Point3 {
                x: 10.0,
                y: 20.0,
                z: 0.0,
            },
        ],
    );
    assert!(self::surfaces(&declared_surface(3, false, &weighted))
        .0
        .is_empty());
    assert!(self::surfaces(&declared_surface(4, false, &weighted))
        .0
        .is_empty());
    for weight in [0.0, -1.0] {
        let mut invalid = weighted;
        invalid[3] = weight;
        assert!(self::surfaces(&declared_surface(4, true, &invalid))
            .0
            .is_empty());
    }
}

fn declared_surface(dimension: u16, rational: bool, values: &[f64]) -> Vec<u8> {
    let mut stream = bspline_partition_stream();
    let at = stream
        .windows(4)
        .position(|w| w == [0, 126, 0, 20])
        .unwrap();
    let mut descriptor = vec![0, 126, 0, 20, 0, 0, 0, 1, 0, 1];
    descriptor.extend_from_slice(&2u32.to_be_bytes());
    descriptor.extend_from_slice(&2u32.to_be_bytes());
    descriptor.extend_from_slice(&[5, 5]);
    descriptor.extend_from_slice(&2u32.to_be_bytes());
    descriptor.extend_from_slice(&2u32.to_be_bytes());
    descriptor.extend_from_slice(&[u8::from(rational), 0, 0, 1]);
    descriptor.extend_from_slice(&dimension.to_be_bytes());
    for reference in [22u16, 30, 31, 32, 33] {
        descriptor.extend_from_slice(&reference.to_be_bytes());
        descriptor.push(0);
    }
    stream.splice(at..at + 49, descriptor);
    let at = stream
        .windows(4)
        .position(|w| w == [0, 125, 0, 21])
        .unwrap();
    let mut payload = record(125, 97 + values.len() * 8);
    put_ref(&mut payload, 2, 21);
    payload[90] = b'+';
    payload[91..95].copy_from_slice(&u32::try_from(values.len()).unwrap().to_be_bytes());
    put_ref(&mut payload, 95, 22);
    for (index, value) in values.iter().enumerate() {
        put_f64(&mut payload, 97 + index * 8, *value);
    }
    stream.splice(at..at + 97 + 12 * 8, payload);
    stream
}

fn unresolved_families(stream: &[u8]) -> Vec<&'static str> {
    let graph = Graph::parse(stream, &FIXTURE_LAYOUT);
    super::parse_with_graph(&FIXTURE_LAYOUT, stream, &graph)
        .unresolved_controls
        .iter()
        .map(|carrier| carrier.family)
        .collect()
}

#[test]
fn scanned_control_values_require_the_descriptor_reference() {
    let mut surface = bspline_partition_stream();
    let payload = surface
        .windows(4)
        .rposition(|window| window == [0, 125, 0, 21])
        .expect("surface payload");
    put_ref(&mut surface, payload + 95, 99);
    assert!(surfaces(&surface).0.is_empty());
    assert_eq!(unresolved_families(&surface), ["B_SURFACE"]);

    let mut curve = bspline_partition_stream();
    let payload = curve
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("curve payload");
    put_ref(&mut curve, payload + 13, 99);
    assert!(curves(&curve).0.is_empty());
    assert_eq!(unresolved_families(&curve), ["B_CURVE"]);
}

#[test]
fn scanned_control_values_skip_an_intervening_unrelated_node() {
    let mut stream = bspline_partition_stream();
    let payload = stream
        .windows(4)
        .rposition(|window| window == [0, 125, 0, 21])
        .expect("surface payload");
    let mut unrelated = vec![0, 45];
    unrelated.extend_from_slice(&12u32.to_be_bytes());
    unrelated.extend_from_slice(&99u16.to_be_bytes());
    for value in [
        0.0, 0.0, 0.0, 0.0, 0.05, 0.0, 0.05, 0.0, 0.0, 0.05, 0.05, 0.0,
    ] {
        unrelated.extend_from_slice(&f64::to_be_bytes(value));
    }
    stream.splice(payload + 89..payload + 89, unrelated);
    assert!(surfaces(&stream).0.is_empty());
    assert_eq!(unresolved_families(&stream), ["B_SURFACE"]);
}

fn status_surface_descriptor(vertices: u16) -> Vec<u8> {
    let mut descriptor = record(126, 49);
    put_ref(&mut descriptor, 2, 20);
    put_ref(&mut descriptor, 6, 1);
    put_ref(&mut descriptor, 8, 1);
    put_ref(&mut descriptor, 12, 2);
    put_ref(&mut descriptor, 16, 2);
    descriptor[18] = 5;
    descriptor[19] = 5;
    descriptor[20..24].copy_from_slice(&2u32.to_be_bytes());
    descriptor[24..28].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut descriptor, 32, 3);
    for (index, reference) in [vertices, 30, 31, 32, 33].into_iter().enumerate() {
        put_ref(&mut descriptor, 34 + index * 3, reference);
    }
    descriptor
}

fn status_curve_descriptor(vertices: u16) -> Vec<u8> {
    let mut descriptor = record(136, 30);
    put_ref(&mut descriptor, 2, 40);
    put_ref(&mut descriptor, 4, 1);
    put_ref(&mut descriptor, 8, 2);
    put_ref(&mut descriptor, 10, 3);
    put_ref(&mut descriptor, 14, 2);
    descriptor[16] = 5;
    for (index, reference) in [vertices, 42, 43].into_iter().enumerate() {
        put_ref(&mut descriptor, 21 + index * 3, reference);
    }
    descriptor
}

/// The partition stream with one descriptor replaced by `replacements`.
fn replace_descriptor(prefix: [u8; 4], len: usize, replacements: &[Vec<u8>]) -> Vec<u8> {
    let mut stream = bspline_partition_stream();
    let at = stream
        .windows(4)
        .position(|window| window == prefix)
        .expect("descriptor");
    stream.splice(at..at + len, replacements.concat());
    stream
}

#[test]
fn duplicate_descriptors_differing_in_control_reference_reject() {
    let surface = [0, 126, 0, 20];
    let single = replace_descriptor(surface, 49, &[status_surface_descriptor(22)]);
    assert_eq!(surfaces(&single).0.len(), 1);
    let pair = replace_descriptor(
        surface,
        49,
        &[status_surface_descriptor(22), status_surface_descriptor(23)],
    );
    assert!(surfaces(&pair).0.is_empty());

    let curve = [0, 136, 0, 40];
    let single = replace_descriptor(curve, 30, &[status_curve_descriptor(44)]);
    assert_eq!(curves(&single).0.len(), 1);
    let pair = replace_descriptor(
        curve,
        30,
        &[status_curve_descriptor(44), status_curve_descriptor(45)],
    );
    assert!(curves(&pair).0.is_empty());
}

#[test]
fn nurbs_surface_reads_an_inline_control_value_node() {
    let mut bytes = [0u8; 100].to_vec();
    bytes[0..2].copy_from_slice(&[0, 126]);
    bytes[2..4].copy_from_slice(&20_u16.to_be_bytes());
    bytes[6..8].copy_from_slice(&2_u16.to_be_bytes());
    bytes[8..10].copy_from_slice(&1_u16.to_be_bytes());
    bytes[10..14].copy_from_slice(&2_u32.to_be_bytes());
    bytes[14..18].copy_from_slice(&1_u32.to_be_bytes());
    bytes[18] = 1;
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&2_u32.to_be_bytes());
    bytes[24..28].copy_from_slice(&1_u32.to_be_bytes());
    bytes[32..34].copy_from_slice(&3_u16.to_be_bytes());
    for (at, reference) in (34..44).step_by(2).zip([21_u16, 22, 23, 24, 25]) {
        bytes[at..at + 2].copy_from_slice(&reference.to_be_bytes());
    }
    bytes[44..46].copy_from_slice(&[0, 45]);
    bytes[46..50].copy_from_slice(&6_u32.to_be_bytes());
    bytes[50..52].copy_from_slice(&21_u16.to_be_bytes());
    for (index, value) in [0.0_f64, 1.0, 2.0, 3.0, 4.0, 5.0].into_iter().enumerate() {
        put_f64(&mut bytes, 52 + index * 8, value);
    }

    let (xmt, descriptor, inline, end) =
        super::surface_descriptor_at(&FIXTURE_LAYOUT.nurbs(), &bytes, 0)
            .expect("the descriptor is admitted");
    assert_eq!(xmt, 20);
    assert_eq!(descriptor.vertices, Some(21));
    assert_eq!(descriptor.payload, None);
    assert_eq!(descriptor.vertex_layout, Some((3, false)));
    let payload = inline.expect("the inline node carries the control values");
    assert_eq!(payload.vertices, 21);
    assert_eq!(payload.value_count(), 6);
    assert_eq!(end, bytes.len());
    assert_eq!(
        inline_vertex_payload_at(&bytes, 44)
            .map(|(vertices, payload, lane)| { (vertices, payload.value_count(), lane.end) }),
        Some((21, 6, bytes.len()))
    );
}

#[test]
fn topology_rejects_ownership_records_inside_counted_lanes() {
    // The 12-value surface lane count ends in `00 0c`, and the lane's node
    // identity 22 follows it.
    let mut stream = bspline_partition_stream();
    assert_eq!(
        Graph::parse(&stream, &crate::xt::layout_profile::ParasolidFixedLayout)
            .kind_count(crate::xt::node_kind::NodeKind::Body),
        0
    );

    let mut body = record(12, 24);
    put_ref(&mut body, 2, 22);
    stream.extend(body);
    let graph = Graph::parse(&stream, &crate::xt::layout_profile::ParasolidFixedLayout);
    assert_eq!(graph.kind_count(crate::xt::node_kind::NodeKind::Body), 1);
    assert_eq!(
        graph
            .get(crate::xt::node_kind::NodeKind::Body, 22)
            .map(crate::xt::topology::Node::pos),
        Some(stream.len() - 24)
    );
}
