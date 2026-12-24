// SPDX-License-Identifier: Apache-2.0

use crate::families::b5::graph::controls::{B5FramingControl, B5VertexIncidenceControl};
use crate::families::b5::graph::tests::extended_loop_metadata;
use crate::families::b5::graph::tests::test_pcurve;
use crate::families::b5::graph::typed_face_records_from_records;
use crate::families::b5::graph::typed_loop_records_from_records;
use crate::families::b5::graph::vertex_refs::B5VertexRef;
use crate::families::b5::graph::{
    canonical_point, canonical_surface_id, counted_references, distance_squared,
    edge_pcurve_parameter_values, edge_support_pcurve_references, face_surface_references,
    incidence_vertex_coordinates, interval_end, loop_chain_closes,
    loop_metadata as parse_loop_metadata, loop_references, loop_references_and_metadata,
    parameter_incidence, parse_face_record, parse_loop, pcurve_parameter_domain,
    sphere_great_circle_point, B5FaceRecord, B5IncidenceLane, B5LogicalVertex, B5Loop,
    B5LoopMetadata, B5LoopMetadataExtension, B5OpaquePcurve, B5ParameterIncidence, B5Pcurve,
    B5PcurveContext, B5PcurveParameterization, B5Record, B5SphereGreatCirclePcurve, B5Surface,
    B5VertexIncidenceLink,
};
use crate::families::b5::tests::test_loop_members;
use crate::families::b5::tests::test_loop_metadata;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use std::collections::{BTreeMap, HashMap, HashSet};

#[test]
fn endpoint_parameter_duplicates_require_the_same_arc_and_local_parameter() {
    let start = crate::test_support::test_b5::finite(0.25);
    let end = crate::test_support::test_b5::finite(0.75);
    let lane = B5IncidenceLane {
        curve: 2,
        parameter: start,
        control: 6,
    };
    let edge_incidences = BTreeMap::from([(3, [20, 21])]);
    let mut incidences = BTreeMap::from([
        (
            20,
            B5ParameterIncidence {
                object_id: 20,
                lanes: vec![lane, lane],
            },
        ),
        (
            21,
            B5ParameterIncidence {
                object_id: 21,
                lanes: vec![B5IncidenceLane {
                    parameter: end,
                    ..lane
                }],
            },
        ),
    ]);
    assert_eq!(
        edge_pcurve_parameter_values(&BTreeMap::new(), &edge_incidences, &incidences, 3, 2),
        Some([start, end])
    );
    incidences.get_mut(&20).expect("start incidence").lanes[1].control = 7;
    assert_eq!(
        edge_pcurve_parameter_values(&BTreeMap::new(), &edge_incidences, &incidences, 3, 2),
        None
    );
    incidences.get_mut(&20).expect("start incidence").lanes[1] = lane;
    incidences.get_mut(&20).expect("start incidence").lanes[1].parameter = end;
    assert_eq!(
        edge_pcurve_parameter_values(&BTreeMap::new(), &edge_incidences, &incidences, 3, 2),
        None
    );
}

use super::super::parse_face;

fn evaluate_pcurve(pcurve: &B5Pcurve, parameter: f64) -> Option<[f64; 2]> {
    crate::test_support::with_service_context(|ctx| {
        super::super::evaluate_pcurve(ctx, pcurve, parameter)
    })
    .expect("evaluate pcurve")
}

use super::super::pcurve_nurbs_knots;

fn pcurve_endpoints(
    pcurve_id: u32,
    edge_id: u32,
    geometry: &B5PcurveContext<'_>,
) -> Option<[cadmpeg_ir::units::FinitePoint3; 2]> {
    crate::test_support::with_service_context(|ctx| {
        super::super::pcurve_endpoints(ctx, pcurve_id, edge_id, geometry)
    })
    .expect("compute the pcurve endpoints")
}

fn lift_parameter_incidence(
    pcurve_id: u32,
    parameter: cadmpeg_ir::scalar::FiniteReal,
    geometry: &B5PcurveContext<'_>,
) -> Option<cadmpeg_ir::units::FinitePoint3> {
    crate::test_support::with_service_context(|ctx| {
        let lane = B5IncidenceLane {
            curve: pcurve_id,
            parameter,
            control: 1,
        };
        super::super::lift_parameter_incidence(ctx, &lane, geometry)
    })
    .expect("lift parameter incidence")
}

fn bind_edge_vertices(
    loops: &BTreeMap<u32, B5Loop>,
    geometry: &B5PcurveContext<'_>,
    points: &[cadmpeg_ir::units::FinitePoint3],
) -> BTreeMap<u32, [usize; 2]> {
    crate::test_support::with_service_context(|ctx| {
        let endpoints = super::super::member_endpoints(ctx, loops, geometry)?;
        super::super::bind_edge_vertices(loops, &endpoints, points)
    })
    .expect("bind edge vertices")
}

fn bind_native_vertices(
    loops: &BTreeMap<u32, B5Loop>,
    geometry: &B5PcurveContext<'_>,
    native_edges: &BTreeMap<u32, [u32; 2]>,
    geometric_edges: &BTreeMap<u32, [usize; 2]>,
    native_coordinates: &BTreeMap<u32, cadmpeg_ir::units::FinitePoint3>,
    points: &[cadmpeg_ir::units::FinitePoint3],
) -> super::super::BoundVertices {
    let endpoints = crate::test_support::with_service_context(|ctx| {
        super::super::member_endpoints(ctx, loops, geometry)
    })
    .expect("lift the member endpoints");
    super::super::bind_native_vertices(
        loops,
        &endpoints,
        native_edges,
        geometric_edges,
        native_coordinates,
        points.to_vec(),
    )
}

fn point_index(points: &[cadmpeg_ir::units::FinitePoint3]) -> HashMap<[i64; 3], Vec<usize>> {
    super::super::point_index(points).expect("compute the point index")
}

use super::super::merge_pcurve_candidate;
use super::super::merge_surface_candidate;
use super::super::SurfaceMerge;

fn resolve_surface_aliases(
    records: &[B5Record],
    by_id: &HashMap<u32, &B5Record>,
    surfaces: &mut BTreeMap<u32, B5Surface>,
    conflicts: &mut HashSet<u32>,
) -> bool {
    super::super::resolve_surface_aliases(records, by_id, surfaces, conflicts)
        .expect("resolve surface aliases")
}

fn surface_alias_carrier(
    object_id: u32,
    by_id: &HashMap<u32, &B5Record>,
    surfaces: &BTreeMap<u32, B5Surface>,
) -> Option<B5Surface> {
    super::super::surface_alias_carrier(object_id, by_id, surfaces)
        .expect("compute the surface alias carrier")
}

fn resolve_targeted_surface(
    object_id: u32,
    records: &HashMap<u32, Option<B5Record>>,
    headers: &HashMap<u32, crate::families::a5a8::records::A8SurfaceHeader>,
    resolved: &HashMap<u32, Option<B5Surface>>,
    rolling: &HashMap<u32, Option<B5Surface>>,
) -> Option<B5Surface> {
    super::super::resolve_targeted_surface(
        object_id,
        records,
        headers,
        resolved,
        rolling,
        &cadmpeg_core::decode::WorkBudget::new(super::super::MAX_TARGETED_SURFACE_RESOLUTION_STEPS),
    )
    .expect("resolve targeted surface")
}

#[test]
fn loop_metadata_accepts_exact_base_and_extended_forms() {
    let base = [
        0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0xff, 0xff,
        0x01,
    ];
    assert_eq!(
        parse_loop_metadata(&base, 2),
        Some((
            B5LoopMetadata {
                framing_controls: [B5FramingControl::Control05; 2],
                extension: None,
            },
            vec![[1, -1, 1], [-1, 1, -1]],
        ))
    );

    for metadata_control in [0x05, 0x09, 0x21, 0x41, 0x71] {
        let extended = extended_loop_metadata(metadata_control);
        let (metadata, edge_controls) =
            parse_loop_metadata(&extended, 1).expect("complete extended metadata");
        assert_eq!(
            metadata.framing_controls.map(B5FramingControl::as_byte),
            [0x03, 0x05]
        );
        assert_eq!(edge_controls, [[1, -1, 1]]);
        assert_eq!(
            metadata.extension,
            Some(B5LoopMetadataExtension {
                scalars: [
                    crate::test_support::test_b5::finite(1.0),
                    crate::test_support::test_b5::finite(-2.0),
                    crate::test_support::test_b5::finite(3.5),
                    crate::test_support::test_b5::finite(4.25)
                ],
                controls: [0x0d, 0x05, 0x05, metadata_control, 0x05, 0x01],
                floats: [-2.0, 1.0, 3.5, 4.25, -6.75, 5.5],
            })
        );
    }

    let alternate_framing_control = [
        0x05, 0x03, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00, 0xff, 0xff,
        0x01,
    ];
    let (metadata, edge_controls) =
        parse_loop_metadata(&alternate_framing_control, 2).expect("alternate framing control");
    assert_eq!(
        metadata.framing_controls.map(B5FramingControl::as_byte),
        [0x05, 0x03]
    );
    assert_eq!(edge_controls, [[1, -1, 1], [-1, 1, -1]]);
    assert_eq!(metadata.extension, None);
}

#[test]
fn loop_references_require_exact_matching_edge_count_and_metadata() {
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x62,
        object_id: 400,
        payload: vec![
            0x83, 0x89, 0x8a, 0x8b, 0x81, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00,
            0x01,
        ],
    };
    let (references, _, edge_controls) =
        loop_references_and_metadata(&record).expect("exact loop payload");
    assert_eq!(references, [9, 10, 11]);
    assert_eq!(edge_controls, [[1, -1, 1]]);

    let mut mismatched = record.clone();
    mismatched.payload[4] = 0x82;
    assert!(loop_references(&mismatched).is_none());

    let mut residual = record;
    residual.payload.push(0);
    assert!(loop_references(&residual).is_none());
}

#[test]
fn loop_metadata_rejects_every_malformed_boundary_and_numeric_domain() {
    assert!(parse_loop_metadata(&[], 0).is_none());
    assert!(parse_loop_metadata(&[0x05, 0x05, 0x03], 0).is_none());
    assert!(parse_loop_metadata(&[0x05, 0x05, 0x03, 0x01, 0x00, 0x01], 0).is_none());
    assert!(parse_loop_metadata(&[0x09, 0x05, 0x03, 0x01], 0).is_none());
    assert!(parse_loop_metadata(&[0x05, 0x03, 0x05, 0x01], 0).is_none());
    assert!(parse_loop_metadata(
        &[0x05, 0x05, 0x03, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x01],
        1
    )
    .is_none());

    for metadata_control in [0x00, 0x03, 0x04, 0x07, 0x20, 0x70, 0xff] {
        assert!(parse_loop_metadata(&extended_loop_metadata(metadata_control), 1).is_none());
    }

    let mut non_finite_scalar = extended_loop_metadata(0x05);
    non_finite_scalar[10..18].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(parse_loop_metadata(&non_finite_scalar, 1).is_none());

    let mut non_finite_float = extended_loop_metadata(0x05);
    non_finite_float[47..51].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert!(parse_loop_metadata(&non_finite_float, 1).is_none());
}

#[test]
fn loop_numeric_terminal_retains_all_six_canonical_controls() {
    for controls in [
        [0x0d, 0x05, 0x05, 0x09, 0x09, 0x01],
        [0x05, 0x05, 0x05, 0x05, 0x05, 0x01],
        [0x01, 0x15, 0x09, 0xfd, 0x21, 0x01],
    ] {
        let mut bytes = extended_loop_metadata(0x05);
        let positions = [9, 42, 43, 44, 45, 46];
        for (position, control) in positions.into_iter().zip(controls) {
            bytes[position] = control;
        }
        let (metadata, edge_controls) =
            parse_loop_metadata(&bytes, 1).expect("complete numeric terminal");
        assert_eq!(
            metadata.extension.expect("numeric terminal").controls,
            controls
        );
        assert_eq!(edge_controls, [[1, -1, 1]]);
        for position in positions {
            for invalid in [0, 2, 3, 4, 255] {
                let mut malformed = bytes.clone();
                malformed[position] = invalid;
                assert!(parse_loop_metadata(&malformed, 1).is_none());
            }
        }
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(parse_loop_metadata(&truncated, 1).is_none());
        bytes.push(0x01);
        assert!(parse_loop_metadata(&bytes, 1).is_none());
    }
}

#[test]
fn loop_numeric_terminal_orders_patch_coordinates_and_cartesian_axis_pairs() {
    let mut bytes = extended_loop_metadata(0x09);
    bytes[10..18].copy_from_slice(&4.0_f64.to_le_bytes());
    bytes[26..34].copy_from_slice(&1.0_f64.to_le_bytes());
    assert!(
        parse_loop_metadata(&bytes, 1).is_some(),
        "later U patch permits local reset"
    );
    bytes[44] = 0x05;
    assert!(
        parse_loop_metadata(&bytes, 1).is_none(),
        "same U patch rejects local reset"
    );
    bytes[42] = 0x09;
    assert!(
        parse_loop_metadata(&bytes, 1).is_none(),
        "U patch must not decrease"
    );

    let mut bytes = extended_loop_metadata(0x05);
    bytes[18..26].copy_from_slice(&5.0_f64.to_le_bytes());
    bytes[34..42].copy_from_slice(&1.0_f64.to_le_bytes());
    assert!(
        parse_loop_metadata(&bytes, 1).is_none(),
        "same V patch rejects local reset"
    );
    bytes[45] = 0x09;
    assert!(
        parse_loop_metadata(&bytes, 1).is_some(),
        "later V patch permits local reset"
    );
    bytes[43] = 0x0d;
    assert!(
        parse_loop_metadata(&bytes, 1).is_none(),
        "V patch must not decrease"
    );

    for offset in [47, 55, 63] {
        let mut bytes = extended_loop_metadata(0x05);
        bytes[offset..offset + 4].copy_from_slice(&10.0_f32.to_le_bytes());
        assert!(
            parse_loop_metadata(&bytes, 1).is_none(),
            "Cartesian low exceeds high"
        );
    }
    let mut bytes = extended_loop_metadata(0x05);
    bytes[46] = 0x05;
    assert!(
        parse_loop_metadata(&bytes, 1).is_none(),
        "terminal compact value must be zero"
    );
}

#[test]
fn pcurve_candidate_merge_collapses_repeats_and_permanently_rejects_conflicts() {
    let mut pcurves = BTreeMap::new();
    let mut conflicts = HashSet::new();
    merge_pcurve_candidate(&mut pcurves, &mut conflicts, test_pcurve(1, 10));
    merge_pcurve_candidate(&mut pcurves, &mut conflicts, test_pcurve(1, 10));
    assert_eq!(pcurves.get(&1), Some(&test_pcurve(1, 10)));

    merge_pcurve_candidate(&mut pcurves, &mut conflicts, test_pcurve(1, 11));
    merge_pcurve_candidate(&mut pcurves, &mut conflicts, test_pcurve(1, 10));
    assert!(!pcurves.contains_key(&1));
    assert!(conflicts.contains(&1));
}

#[test]
fn loop_rejects_a_pcurve_bound_to_another_surface() {
    let loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[2], &[3]),
        metadata: test_loop_metadata(),
        surface: 10,
    };
    let edge = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x5e,
        object_id: 3,
        payload: Vec::new(),
    };
    let records = HashMap::from([(3, &edge)]);
    let pcurves = BTreeMap::from([(2, test_pcurve(2, 11))]);
    let surfaces = BTreeMap::from([(
        10,
        B5Surface::Unknown {
            family: 0xb5,
            class: 0x27,
            payload: Vec::new(),
        },
    )]);

    assert!(parse_loop(
        &loop_,
        &records,
        &pcurves,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &surfaces,
    )
    .is_none());
}

#[test]
fn pcurve_requires_one_complete_clamped_bezier_frame() {
    let payload = crate::test_support::test_b5::b5_linear_pcurve_payload(1, [0.0, 0.0], [1.0, 0.0]);
    let record = |payload| B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x21,
        object_id: 2,
        payload,
    };
    let parse_pcurve = |record: &B5Record| super::super::spline_pcurve::parse(record);
    assert_eq!(
        parse_pcurve(&record(payload.clone()))
            .expect("complete class-21 pcurve")
            .class_21_suffix_scalar,
        Some(crate::test_support::test_b5::positive(1.0))
    );
    let tail = payload.len() - 36;
    let mut alternate_scalar = payload.clone();
    alternate_scalar[tail + 10..tail + 18].copy_from_slice(&2.5_f64.to_le_bytes());
    assert!(parse_pcurve(&record(alternate_scalar.clone())).is_none());
    let base = parse_pcurve(&record(payload.clone())).expect("base pcurve");
    for parameter in [0.0, 0.25, 0.5, 1.0] {
        assert_eq!(
            evaluate_pcurve(&base, parameter),
            Some([parameter, 0.0]),
            "zero-origin class-21 pcurve evaluates at its local station {parameter}"
        );
    }
    let mut wrong_family = record(payload.clone());
    wrong_family.family = 0xa5;
    assert!(parse_pcurve(&wrong_family).is_none());

    for (offset, value) in [(6, 0), (7, 0), (8, 0x0d), (9, 0x08), (26, 0x0d)] {
        let mut malformed = payload.clone();
        malformed[offset] = value;
        assert!(parse_pcurve(&record(malformed)).is_none());
    }

    let mut truncated = payload.clone();
    truncated.pop();
    assert!(parse_pcurve(&record(truncated)).is_none());

    let mut residual = payload.clone();
    residual.push(0);
    assert!(parse_pcurve(&record(residual)).is_none());

    for (offset, value) in [
        (tail + 2, 1.0_f64),
        (tail + 10, 0.0),
        (tail + 18, 0.0),
        (tail + 26, 1.0),
    ] {
        let mut malformed = payload.clone();
        malformed[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        assert!(parse_pcurve(&record(malformed)).is_none());
    }

    let mut non_finite = payload;
    non_finite[tail + 10..tail + 18].copy_from_slice(&f64::INFINITY.to_le_bytes());
    assert!(parse_pcurve(&record(non_finite)).is_none());
}

#[test]
fn class21_pcurve_reads_arc_local_stations_from_its_first_knot() {
    let parse_pcurve = |record: &B5Record| super::super::spline_pcurve::parse(record);
    let payload = crate::test_support::test_b5::b5_linear_pcurve_payload_with_knots(
        7,
        [10.0, 20.0],
        [0.0, 0.0],
        [1.0, 0.0],
    );
    let pcurve = parse_pcurve(&B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x21,
        object_id: 2,
        payload,
    })
    .expect("translated class-21 pcurve");

    assert_eq!(
        pcurve.parameterization,
        B5PcurveParameterization::Arcs { origin: 0 }
    );
    assert_eq!(
        pcurve.distinct_knots,
        crate::test_support::test_b5::finite_lane(&[10.0, 20.0])
    );
    assert_eq!(
        pcurve.class_21_suffix_scalar,
        Some(crate::test_support::test_b5::positive(10.0))
    );
    assert_eq!(
        pcurve_parameter_domain(&pcurve),
        Some(crate::test_support::test_b5::finite_pair([10.0, 20.0]))
    );
    assert_eq!(
        pcurve_nurbs_knots(&pcurve),
        Some(crate::test_support::test_b5::finite_lane(&[
            10.0, 10.0, 20.0, 20.0
        ]))
    );
    assert_eq!(evaluate_pcurve(&pcurve, 10.0), Some([0.0, 0.0]));
    assert_eq!(evaluate_pcurve(&pcurve, 20.0), Some([1.0, 0.0]));

    let pcurves = BTreeMap::from([(2, pcurve)]);
    let surfaces = BTreeMap::from([(
        7,
        B5Surface::Plane {
            origin: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
            frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
            u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
            v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        },
    )]);
    let opaque_pcurves = BTreeMap::new();
    let profiles = BTreeMap::new();
    let edge_parameter_incidences = BTreeMap::new();
    let parameter_incidences = BTreeMap::new();
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    assert_eq!(
        lift_parameter_incidence(2, crate::test_support::test_b5::finite(0.0), &geometry),
        Some(crate::test_support::test_b5::point([0.0, 0.0, 0.0]))
    );
    assert_eq!(
        lift_parameter_incidence(2, crate::test_support::test_b5::finite(10.0), &geometry),
        Some(crate::test_support::test_b5::point([1.0, 0.0, 0.0]))
    );
}

#[test]
fn surface_candidate_merge_refines_opaque_wrappers_and_rejects_exact_conflicts() {
    let unknown = B5Surface::Unknown {
        family: 0xb5,
        class: 0x2e,
        payload: vec![0x81, 0x82],
    };
    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let cylinder = B5Surface::Cylinder {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(1.0),
        u_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        angular_scale: crate::test_support::test_b5::finite(1.0),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    let mut surfaces = BTreeMap::from([(1, unknown)]);
    let mut conflicts = HashSet::new();
    assert_eq!(
        merge_surface_candidate(&mut surfaces, &mut conflicts, 1, plane.clone()),
        SurfaceMerge::Stored
    );
    assert_eq!(surfaces.get(&1), Some(&plane));

    assert_eq!(
        merge_surface_candidate(&mut surfaces, &mut conflicts, 1, cylinder),
        SurfaceMerge::Conflict
    );
    assert_eq!(
        merge_surface_candidate(&mut surfaces, &mut conflicts, 1, plane),
        SurfaceMerge::Conflict
    );
    assert!(!surfaces.contains_key(&1));
    assert!(conflicts.contains(&1));
}

#[test]
fn full_surface_alias_closure_is_order_independent_unbounded_and_cycle_safe() {
    let alias = |object_id: u32, target: u32| B5Record {
        offset: usize::try_from(object_id).expect("small object id"),
        family: 0xb5,
        class: 0x2e,
        object_id,
        payload: vec![0x81, 0x80 + u8::try_from(target).expect("compact target")],
    };
    let mut records = (1..30)
        .rev()
        .map(|object_id| alias(object_id, object_id + 1))
        .collect::<Vec<_>>();
    let cycle_start = records.len();
    records.push(alias(40, 41));
    records.push(alias(41, 40));
    let by_id = records
        .iter()
        .map(|record| (record.object_id, record))
        .collect::<HashMap<_, _>>();
    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let mut surfaces = BTreeMap::from([(30, plane.clone())]);
    let mut conflicts = HashSet::new();
    assert!(resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));
    assert_eq!(surfaces.get(&1), Some(&plane));
    assert_eq!(surfaces.get(&29), Some(&plane));
    assert_eq!(
        surface_alias_carrier(records[cycle_start].object_id, &by_id, &surfaces),
        None
    );
    assert!(!surfaces.contains_key(&40));
    assert!(!surfaces.contains_key(&41));
}

#[test]
fn canonical_surface_identity_follows_unbounded_aliases_and_rejects_cycles() {
    let aliases = (1..30)
        .map(|object_id| (object_id, object_id + 1))
        .chain([(40, 41), (41, 40)])
        .collect();

    assert_eq!(canonical_surface_id(&aliases, 1), Some(30));
    assert_eq!(canonical_surface_id(&aliases, 29), Some(30));
    assert_eq!(canonical_surface_id(&aliases, 30), Some(30));
    assert_eq!(canonical_surface_id(&aliases, 40), None);
    assert_eq!(canonical_surface_id(&aliases, 41), None);
}

#[test]
fn surface_alias_closes_after_its_terminal_construction_resolves() {
    let records = vec![B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 1,
        payload: vec![0x81, 0x82],
    }];
    let by_id = HashMap::from([(1, &records[0])]);
    let mut surfaces = BTreeMap::new();
    let mut conflicts = HashSet::new();
    assert!(!resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));

    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    surfaces.insert(2, plane.clone());
    assert!(resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));
    assert_eq!(surfaces.get(&1), Some(&plane));
}

#[test]
fn surface_alias_chain_and_offset_support_chain_memoize_each_record() {
    const LEN: u32 = 4_000;
    let mut records = (1..=LEN)
        .map(|object_id| {
            let mut payload = vec![0x81, 0x38];
            payload.extend_from_slice(&(object_id - 1).to_le_bytes()[..3]);
            B5Record {
                offset: 0,
                family: 0xb5,
                class: 0x2e,
                object_id,
                payload,
            }
        })
        .collect::<Vec<_>>();
    // A second disjoint cycle must not block the chain or loop.
    records.push(B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 10_000,
        payload: vec![0x81, 0x38, 0x11, 0x27, 0x00],
    });
    records.push(B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 10_001,
        payload: vec![0x81, 0x38, 0x10, 0x27, 0x00],
    });
    let by_id = records
        .iter()
        .map(|record| (record.object_id, record))
        .collect::<HashMap<_, _>>();
    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let mut surfaces = BTreeMap::from([(0, plane.clone())]);
    let mut conflicts = HashSet::new();
    assert!(resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));
    assert_eq!(surfaces.get(&LEN), Some(&plane));
    assert_eq!(surfaces.get(&1), Some(&plane));
    assert!(!surfaces.contains_key(&10_000));
    assert!(!resolve_surface_aliases(
        &records,
        &by_id,
        &mut surfaces,
        &mut conflicts,
    ));

    let mut offsets = HashMap::new();
    let offset_records = (1..=LEN)
        .map(|object_id| {
            let mut payload = vec![0x82, 0x82, 0x38];
            payload.extend_from_slice(&(object_id - 1).to_le_bytes()[..3]);
            payload.extend_from_slice(&0.5_f64.to_le_bytes());
            payload.push(0x01);
            for value in [0.0_f64, 1.0, 0.0, 1.0] {
                payload.extend_from_slice(&value.to_le_bytes());
            }
            B5Record {
                offset: 0,
                family: 0xb5,
                class: 0x30,
                object_id,
                payload,
            }
        })
        .collect::<Vec<_>>();
    let offset_by_id = offset_records
        .iter()
        .map(|record| (record.object_id, record))
        .collect::<HashMap<_, _>>();
    assert_eq!(
        super::super::first_offset_support(
            LEN,
            crate::test_support::test_b5::finite(1.0),
            &offset_by_id,
            &mut offsets,
        ),
        Some((0, crate::test_support::test_b5::finite(2_001.0)))
    );
    assert_eq!(offsets.len(), usize::try_from(LEN + 1).expect("len"));

    let aliases = (1..=LEN)
        .map(|object_id| (object_id, object_id - 1))
        .chain([(10_000, 10_001), (10_001, 10_000)])
        .collect::<BTreeMap<_, _>>();
    let mut canonical = HashMap::new();
    assert_eq!(
        super::super::canonical_surface_id_cached(&aliases, LEN, &mut canonical),
        Some(0)
    );
    assert_eq!(
        super::super::canonical_surface_id_cached(&aliases, 1, &mut canonical),
        Some(0)
    );
    assert_eq!(
        super::super::canonical_surface_id_cached(&aliases, 10_000, &mut canonical),
        None
    );
    assert_eq!(canonical.len(), usize::try_from(LEN + 3).expect("len"));
}

#[test]
fn targeted_surface_resolution_follows_a_supported_surface_to_a_rolling_ball_carrier() {
    let mut payload = vec![0x85];
    for reference in 1u16..=5 {
        payload.push(0x18);
        payload.extend_from_slice(&reference.to_le_bytes());
    }
    payload.extend_from_slice(&[0x11, 0x05]);
    payload.extend_from_slice(&2.0f64.to_le_bytes());
    payload.extend_from_slice(&[0x03, 0x05]);
    payload.extend_from_slice(&0.0f64.to_le_bytes());
    payload.extend_from_slice(&[0x05, 0x05]);
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x37,
        object_id: 10,
        payload,
    };
    let mut records = HashMap::from([(10, Some(record))]);
    let rolling = HashMap::from([(
        1,
        Some(B5Surface::RollingBall {
            carrier_object_id: 1,
            definition: Box::new(ProceduralSurfaceDefinition::Unknown {
                record: None,
                cache: None,
            }),
        }),
    )]);
    assert_eq!(
        resolve_targeted_surface(10, &records, &HashMap::new(), &HashMap::new(), &rolling),
        rolling.get(&1).cloned().flatten()
    );
    let record = records
        .get_mut(&10)
        .and_then(Option::as_mut)
        .expect("construction");
    record.payload[16] = 0x05; // Cylinder selector contradicts the rolling-ball carrier.
    assert_eq!(
        resolve_targeted_surface(10, &records, &HashMap::new(), &HashMap::new(), &rolling),
        None
    );
}

#[test]
fn targeted_surface_resolution_validates_an_analytic_offset_carrier() {
    let carrier = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let source = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0, 0.0, 0.5]),
        frame: crate::test_support::test_b5::plane_frame([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([-1.0, 0.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let mut payload = vec![0x82, 0x82, 0x83];
    payload.extend_from_slice(&(-0.5f64).to_le_bytes());
    payload.push(0x15);
    for value in [-2.0f64, 3.0, -4.0, 5.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let offset = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x30,
        object_id: 9,
        payload,
    };
    let records = HashMap::from([(9, Some(offset.clone()))]);
    let resolved = HashMap::from([(2, Some(carrier.clone())), (3, Some(source))]);

    assert_eq!(
        resolve_targeted_surface(9, &records, &HashMap::new(), &resolved, &HashMap::new(),),
        Some(carrier)
    );

    let mut wrong_distance = offset.clone();
    wrong_distance.payload[3..11].copy_from_slice(&(-0.25f64).to_le_bytes());
    assert!(resolve_targeted_surface(
        9,
        &HashMap::from([(9, Some(wrong_distance))]),
        &HashMap::new(),
        &resolved,
        &HashMap::new(),
    )
    .is_none());
    let mut wrong_kind = offset;
    wrong_kind.payload[11] = 0x05;
    assert!(resolve_targeted_surface(
        9,
        &HashMap::from([(9, Some(wrong_kind))]),
        &HashMap::new(),
        &resolved,
        &HashMap::new(),
    )
    .is_none());
}

#[test]
fn targeted_surface_resolution_stops_a_deep_offset_chain_at_its_own_bound() {
    let depth =
        u16::try_from(super::super::MAX_TARGETED_SURFACE_OFFSET_DEPTH + 44).expect("fixture depth");
    let records = (1..=depth)
        .map(|object_id| {
            let next = (object_id + 1).to_le_bytes();
            let mut payload = vec![0x82, 0x18, next[0], next[1], 0x18, next[0], next[1]];
            payload.extend_from_slice(&(-0.5f64).to_le_bytes());
            // A cylinder carrier and the four parameter bounds.
            payload.push(0x05);
            for bound in [0.0f64, 1.0, 0.0, 1.0] {
                payload.extend_from_slice(&bound.to_le_bytes());
            }
            (
                u32::from(object_id),
                Some(B5Record {
                    offset: usize::from(object_id),
                    family: 0xb5,
                    class: 0x30,
                    object_id: u32::from(object_id),
                    payload,
                }),
            )
        })
        .collect::<HashMap<_, _>>();
    let budget =
        cadmpeg_core::decode::WorkBudget::new(super::super::MAX_TARGETED_SURFACE_RESOLUTION_STEPS);
    let surface = super::super::resolve_targeted_surface(
        1,
        &records,
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &budget,
    )
    .expect("a deep offset chain is not a session refusal");
    assert!(surface.is_none());
    assert!(budget.exhausted());
}

#[test]
fn targeted_surface_resolution_has_no_alias_depth_limit() {
    let records = (1u32..=20)
        .map(|object_id| {
            (
                object_id,
                Some(B5Record {
                    offset: usize::try_from(object_id).expect("small object id"),
                    family: 0xb5,
                    class: 0x2e,
                    object_id,
                    payload: vec![
                        0x81,
                        0x80 + u8::try_from(object_id + 1).expect("compact target"),
                    ],
                }),
            )
        })
        .collect();
    let rolling = HashMap::from([(
        21,
        Some(B5Surface::RollingBall {
            carrier_object_id: 21,
            definition: Box::new(ProceduralSurfaceDefinition::Unknown {
                record: None,
                cache: None,
            }),
        }),
    )]);
    assert_eq!(
        resolve_targeted_surface(1, &records, &HashMap::new(), &HashMap::new(), &rolling),
        rolling.get(&21).cloned().flatten()
    );
}

#[test]
fn targeted_surface_resolution_rejects_alias_cycles() {
    let alias = |object_id, target| {
        Some(B5Record {
            offset: usize::try_from(object_id).expect("small object id"),
            family: 0xb5,
            class: 0x2e,
            object_id,
            payload: vec![0x81, 0x80 + u8::try_from(target).expect("compact target")],
        })
    };
    let records = HashMap::from([(1, alias(1, 2)), (2, alias(2, 1))]);
    assert!(resolve_targeted_surface(
        1,
        &records,
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
    )
    .is_none());
}

#[test]
fn targeted_surface_resolution_rejects_conflicting_exact_carriers() {
    let rolling = HashMap::from([(
        1,
        Some(B5Surface::RollingBall {
            carrier_object_id: 1,
            definition: Box::new(ProceduralSurfaceDefinition::Unknown {
                record: None,
                cache: None,
            }),
        }),
    )]);
    let resolved = HashMap::from([(
        1,
        Some(B5Surface::Nurbs(
            NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    [cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0); 4]
                        .chunks(2_usize)
                        .map(<[_]>::to_vec)
                        .collect(),
                    None,
                ),
                false,
            )
            .expect("valid bilinear NURBS"),
        )),
    )]);
    assert!(
        resolve_targeted_surface(1, &HashMap::new(), &HashMap::new(), &resolved, &rolling,)
            .is_none()
    );
}

#[test]
fn requested_edge_support_scan_closes_through_its_unique_wrapper() {
    let mut bytes = Vec::new();
    let append = |bytes: &mut Vec<u8>, class, object_id: u32, payload: &[u8]| {
        bytes.extend_from_slice(&[
            0xb5,
            0x03,
            class,
            u8::try_from(payload.len()).expect("fixture value fits u8"),
        ]);
        bytes.extend_from_slice(&object_id.to_le_bytes());
        bytes.extend_from_slice(payload);
    };
    append(
        &mut bytes,
        0x23,
        20,
        &[0x82, 0x18, 30, 0, 0x18, 31, 0, 0x01],
    );
    append(
        &mut bytes,
        0x5e,
        40,
        &[
            0x85, 0x18, 20, 0, 0x18, 1, 0, 0x18, 2, 0, 0x18, 3, 0, 0x18, 4, 0, 0x22,
        ],
    );
    assert_eq!(
        edge_support_pcurve_references(&bytes, &HashSet::from([40])),
        BTreeMap::from([(40, [30, 31])])
    );
    assert!(edge_support_pcurve_references(&bytes, &HashSet::from([41])).is_empty());
}

#[test]
fn face_surface_references_do_not_require_resolved_loops() {
    let mut bytes = Vec::new();
    for (object_id, surface_id) in [(500u32, 100u8), (501, 100), (500, 101)] {
        bytes.extend_from_slice(&[0xb5, 0x03, 0x5f, 5]);
        bytes.extend_from_slice(&object_id.to_le_bytes());
        bytes.extend_from_slice(&[0x82, 0x08, surface_id, 0x00, 0x05]);
    }
    assert_eq!(
        face_surface_references(&bytes),
        vec![(500, 100), (501, 100), (500, 101)]
    );
}

#[test]
fn counted_face_references_accept_both_exact_terminal_controls() {
    for terminal_control in [0x03, 0x05] {
        let record = B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x5f,
            object_id: 3,
            payload: vec![0x82, 0x81, 0x82, terminal_control],
        };
        assert_eq!(
            parse_face_record(&record),
            Some(B5FaceRecord {
                object_id: 3,
                references: vec![1, 2],
                terminal_control: Some(
                    B5FramingControl::from_byte(terminal_control)
                        .expect("declared terminal control")
                ),
            })
        );

        let mut overlong = record;
        overlong.payload.push(terminal_control);
        assert_eq!(parse_face_record(&overlong), None);
    }
}

#[test]
fn counted_face_references_reject_unknown_terminal_controls() {
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x5f,
        object_id: 3,
        payload: vec![0x82, 0x81, 0x82, 0x04],
    };
    assert_eq!(parse_face_record(&record), None);

    let mut empty = record;
    empty.payload.clear();
    assert_eq!(parse_face_record(&empty), None);
    empty.payload.extend_from_slice(&[0x80, 0x03]);
    assert_eq!(parse_face_record(&empty), None);
}

#[test]
fn one_edge_loop_closes_on_one_native_vertex() {
    let loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[2], &[3]),
        metadata: test_loop_metadata(),
        surface: 4,
    };

    assert!(loop_chain_closes(
        &loop_,
        &BTreeMap::from([(3, [B5VertexRef::Raw(0); 2])])
    ));
    assert!(!loop_chain_closes(
        &loop_,
        &BTreeMap::from([(3, [B5VertexRef::Raw(0), B5VertexRef::Raw(1)])])
    ));
}

#[test]
fn loop_chain_requires_each_source_native_edge_sense() {
    let mut loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[4, 5, 6], &[1, 2, 3]),
        metadata: test_loop_metadata(),
        surface: 7,
    };
    loop_.members[1].controls[0] = -1;
    let edge_vertices = BTreeMap::from(
        [(1, [0, 1]), (2, [2, 1]), (3, [2, 0])]
            .map(|(edge, vertices)| (edge, vertices.map(B5VertexRef::Raw))),
    );
    assert!(loop_chain_closes(&loop_, &edge_vertices));

    loop_.members[1].controls[0] = 1;
    assert!(!loop_chain_closes(&loop_, &edge_vertices));
}

#[test]
fn opaque_pcurve_occurrences_defer_endpoint_binding_to_native_edges() {
    let loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[2], &[3]),
        metadata: test_loop_metadata(),
        surface: 4,
    };
    let pcurves = BTreeMap::new();
    let opaque_pcurves = BTreeMap::new();
    let surfaces = BTreeMap::new();
    let profiles = BTreeMap::new();
    let edge_parameter_incidences = BTreeMap::new();
    let parameter_incidences = BTreeMap::new();
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    assert_eq!(
        bind_edge_vertices(&BTreeMap::from([(1, loop_)]), &geometry, &[],),
        BTreeMap::new()
    );
}

#[test]
fn sphere_great_circle_pcurve_binds_endpoint_rows() {
    let chart_scale = 8.0;
    let parameter_end = chart_scale * std::f64::consts::FRAC_PI_2;
    let pcurve = B5OpaquePcurve {
        object_id: 2,
        surface: 4,
        class: 0x1d,
        payload: Vec::new(),
        sphere_great_circle: Some(B5SphereGreatCirclePcurve {
            u_bounds: crate::test_support::test_b5::increasing([0.0, parameter_end]),
            v_bounds: crate::test_support::test_b5::finite_pair([
                0.0,
                chart_scale * std::f64::consts::TAU,
            ]),
            chart_shift: crate::test_support::test_b5::finite(0.0),
            chart_scale: crate::test_support::test_b5::positive(chart_scale),
            slope: crate::test_support::test_b5::finite(0.0),
            phase: crate::test_support::test_b5::finite(0.0),
            reflected: None,
        }),
    };
    let loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[2], &[3]),
        metadata: test_loop_metadata(),
        surface: 4,
    };
    let surface = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0, 0.0, 0.0]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(5.0),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        latitude_range: crate::test_support::test_b5::increasing([
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        ]),
        construction_radius: crate::test_support::test_b5::positive_length(chart_scale),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    let opaque_pcurves = BTreeMap::from([(2, pcurve.clone())]);
    let surfaces = BTreeMap::from([(4, surface)]);
    let pcurves = BTreeMap::new();
    let profiles = BTreeMap::new();
    let edge_parameter_incidences = BTreeMap::new();
    let parameter_incidences = BTreeMap::new();
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    let endpoints = pcurve_endpoints(2, 3, &geometry)
        .expect("validated sphere pcurve endpoints")
        .map(crate::test_support::test_b5::coordinates);
    assert!(distance_squared(endpoints[0], [5.0, 0.0, 0.0]) < 1e-24);
    assert!(distance_squared(endpoints[1], [0.0, 5.0, 0.0]) < 1e-24);

    assert_eq!(
        bind_edge_vertices(
            &BTreeMap::from([(1, loop_.clone())]),
            &geometry,
            &crate::test_support::test_b5::points([[5.0, 0.0, 0.0], [0.0, 5.0, 0.0]]),
        ),
        BTreeMap::from([(3, [0, 1])])
    );

    let trimmed_start = parameter_end * 0.25;
    let trimmed_end = parameter_end * 0.75;
    let edge_parameter_incidences = BTreeMap::from([(3, [20, 21])]);
    let parameter_incidences = BTreeMap::from([
        (
            20,
            B5ParameterIncidence {
                object_id: 20,
                lanes: vec![B5IncidenceLane {
                    curve: 2,
                    parameter: crate::test_support::test_b5::finite(trimmed_start),
                    control: 1,
                }],
            },
        ),
        (
            21,
            B5ParameterIncidence {
                object_id: 21,
                lanes: vec![B5IncidenceLane {
                    curve: 2,
                    parameter: crate::test_support::test_b5::finite(trimmed_end),
                    control: 1,
                }],
            },
        ),
    ]);
    let trimmed_geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    let trimmed_points = [
        sphere_great_circle_point(
            opaque_pcurves[&2]
                .sphere_great_circle
                .as_ref()
                .expect("great circle"),
            &surfaces[&4],
            crate::test_support::test_b5::finite(trimmed_start),
        )
        .expect("trimmed start"),
        sphere_great_circle_point(
            opaque_pcurves[&2]
                .sphere_great_circle
                .as_ref()
                .expect("great circle"),
            &surfaces[&4],
            crate::test_support::test_b5::finite(trimmed_end),
        )
        .expect("trimmed end"),
    ];
    assert_eq!(
        pcurve_endpoints(2, 3, &trimmed_geometry),
        Some(trimmed_points)
    );
    assert_eq!(
        bind_edge_vertices(
            &BTreeMap::from([(1, loop_)]),
            &trimmed_geometry,
            &trimmed_points,
        ),
        BTreeMap::from([(3, [0, 1])])
    );
}

#[test]
fn native_vertex_identity_retains_finite_separated_lifts_with_tolerance() {
    let endpoints = [[1.0e8, 2.0e8, 3.0e8], [1.0e8 + 5.0, 2.0e8, 3.0e8]];
    let pcurves = BTreeMap::from([(
        2,
        B5Pcurve {
            object_id: 2,
            surface: 4,
            degree: 1,
            distinct_knots: crate::test_support::test_b5::finite_lane(&[0.0, 1.0]),
            multiplicities: vec![2, 2],
            control_points: vec![
                crate::test_support::test_b5::finite_vector([0.0, 0.0]),
                crate::test_support::test_b5::finite_vector([1.0, 0.0]),
            ],
            weights: None,
            parameter_range: None,
            parameterization: B5PcurveParameterization::Native,
            class_21_suffix_scalar: None,
            lifted_endpoints: Some(crate::test_support::test_b5::points(endpoints)),
        },
    )]);
    let opaque_pcurves = BTreeMap::new();
    let surfaces = BTreeMap::new();
    let profiles = BTreeMap::new();
    let edge_parameter_incidences = BTreeMap::new();
    let parameter_incidences = BTreeMap::new();
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    let loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[2], &[3]),
        metadata: test_loop_metadata(),
        surface: 4,
    };

    let bound = bind_native_vertices(
        &BTreeMap::from([(1, loop_.clone())]),
        &geometry,
        &BTreeMap::from([(3, [10, 11])]),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &[],
    );

    assert_eq!(
        bound.edges,
        BTreeMap::from([(3, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)])])
    );
    assert_eq!(
        bound.vertices,
        vec![
            B5LogicalVertex {
                object_id: 10,
                point: crate::test_support::test_b5::point(endpoints[0]),
            },
            B5LogicalVertex {
                object_id: 11,
                point: crate::test_support::test_b5::point(endpoints[1]),
            },
        ]
    );
    assert!(bound.tolerances.is_empty());

    let mismatched = bind_native_vertices(
        &BTreeMap::from([(1, loop_)]),
        &geometry,
        &BTreeMap::from([(3, [10, 11])]),
        &BTreeMap::new(),
        &BTreeMap::from([(10, crate::test_support::test_b5::point(endpoints[1]))]),
        &[],
    );
    assert_eq!(
        mismatched.edges,
        BTreeMap::from([(3, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)])])
    );
    assert_eq!(
        mismatched.vertices,
        vec![
            B5LogicalVertex {
                object_id: 10,
                point: crate::test_support::test_b5::point(endpoints[1]),
            },
            B5LogicalVertex {
                object_id: 11,
                point: crate::test_support::test_b5::point(endpoints[1]),
            },
        ]
    );
    assert_eq!(mismatched.tolerances.len(), 1);
    assert!((mismatched.tolerances[&0].get() - (5.0 + 1.0e-9)).abs() < f64::EPSILON);
}

mod incidence_loci;

#[test]
fn native_vertex_binding_accepts_an_edge_with_no_loops() {
    let point = crate::test_support::test_b5::point([0.0, 0.0, 0.0]);
    let loops = BTreeMap::new();
    let pcurves = BTreeMap::new();
    let opaque_pcurves = BTreeMap::new();
    let surfaces = BTreeMap::new();
    let profiles = BTreeMap::new();
    let edge_parameter_incidences = BTreeMap::new();
    let parameter_incidences = BTreeMap::new();
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &opaque_pcurves,
        surfaces: &surfaces,
        profiles: &profiles,
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &edge_parameter_incidences,
        parameter_incidences: &parameter_incidences,
    };
    let native = BTreeMap::from([(7, [11, 12])]);
    let geometric = BTreeMap::from([(7, [0, 0])]);
    let bound = bind_native_vertices(
        &loops,
        &geometry,
        &native,
        &geometric,
        &BTreeMap::new(),
        &[point],
    );
    assert_eq!(bound.vertices.len(), 2);
    assert!(bound.tolerances.is_empty());
    assert_eq!(
        bound.edges,
        BTreeMap::from([(7, [B5VertexRef::Logical(0), B5VertexRef::Logical(1)])])
    );
}

#[test]
fn targeted_surface_resolution_returns_a_cached_surface() {
    let surface = B5Surface::Unknown {
        family: 0xb5,
        class: 0x27,
        payload: vec![1, 2, 3],
    };
    let resolved = HashMap::from([(9, Some(surface.clone()))]);
    assert_eq!(
        resolve_targeted_surface(
            9,
            &HashMap::new(),
            &HashMap::new(),
            &resolved,
            &HashMap::new()
        ),
        Some(surface)
    );
}

#[test]
fn typed_loop_record_parses_one_member() {
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x62,
        object_id: 400,
        payload: vec![
            0x83, 0x89, 0x8a, 0x8b, 0x81, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00,
            0x01,
        ],
    };
    let parsed = typed_loop_records_from_records(&[record]);
    assert_eq!(parsed.get(&400).map(|loop_| loop_.members.len()), Some(1));
}

#[test]
fn surface_candidate_merge_admits_a_first_plane() {
    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };

    assert_eq!(
        merge_surface_candidate(&mut BTreeMap::new(), &mut HashSet::new(), 1, plane),
        SurfaceMerge::Stored
    );
}

#[test]
fn loop_senses_have_one_entry_per_member() {
    let loop_ = B5Loop {
        object_id: 1,
        members: test_loop_members(&[2, 3], &[4, 5]),
        metadata: test_loop_metadata(),
        surface: 10,
    };
    assert_eq!(loop_.edge_senses().len(), 2);
    assert_eq!(loop_.pcurve_senses().len(), 2);
}

#[test]
fn class21_linear_pcurve_record_indexes_one_pcurve() {
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x21,
        object_id: 2,
        payload: crate::test_support::test_b5::b5_linear_pcurve_payload(1, [0.0, 0.0], [1.0, 0.0]),
    };
    assert_eq!(
        super::super::typed_class_21_pcurves_from_records(&[record]).len(),
        1
    );
}

#[test]
fn typed_face_records_index_faces_by_object_id() {
    let records = [B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x5f,
        object_id: 3,
        payload: vec![0x82, 0x81, 0x82, 0x03],
    }];
    let parsed = typed_face_records_from_records(&records);
    assert_eq!(
        parsed.get(&3).map(|face| face.references.as_slice()),
        Some([1, 2].as_slice())
    );
}

#[test]
fn face_reference_slots_after_the_carrier_require_loops() {
    let plane = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let mut record = B5FaceRecord {
        object_id: 30,
        references: vec![10, 11, 20],
        terminal_control: Some(B5FramingControl::Control05),
    };
    let mut loops = BTreeMap::from([(
        20,
        B5Loop {
            object_id: 20,
            members: Vec::new(),
            metadata: test_loop_metadata(),
            surface: 10,
        },
    )]);
    let surfaces = BTreeMap::from([(10, plane.clone()), (11, plane)]);
    let aliases = BTreeMap::from([(11, 10)]);

    assert!(parse_face(&record, &loops, &surfaces, &mut HashMap::new(), &aliases).is_none());
    assert!(parse_face(
        &record,
        &loops,
        &surfaces,
        &mut HashMap::new(),
        &BTreeMap::new()
    )
    .is_none());

    record.references = vec![10, 20];
    let face = parse_face(&record, &loops, &surfaces, &mut HashMap::new(), &aliases)
        .expect("one carrier and loop");
    assert_eq!(face.surface, 10);
    assert_eq!(face.loops, vec![20]);
    loops.get_mut(&20).expect("owned loop").surface = 11;
    assert!(parse_face(&record, &loops, &surfaces, &mut HashMap::new(), &aliases).is_none());
}

/// A plane chamfer over `carrier`. Its supports and pcurves are absent, so the
/// construction is refused and only the surface is taken.
fn plane_chamfer(object_id: u32, carrier: u32) -> B5Record {
    let mut payload = vec![0x85];
    for reference in [carrier, 6, 7, 8, 9] {
        payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(reference));
    }
    payload.extend_from_slice(&[0x09, 0x01, 0x01, 0x03, 0x05, 0x11]);
    for value in [0.5, std::f64::consts::FRAC_PI_4] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x3b,
        object_id,
        payload,
    }
}

fn plane_record(object_id: u32) -> B5Record {
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x27,
        object_id,
        payload: crate::test_support::test_b5::b5_plane_payload([0.0; 3]),
    }
}

#[test]
fn a_chain_of_surfaces_past_the_pass_bound_keeps_the_resolved_ones_and_says_so() {
    const BOUND: u32 = 256;
    const PLANE: u32 = 1000;
    let chain = |length: u32| {
        let mut records = (0..length)
            .map(|step| plane_chamfer(PLANE + length - step, PLANE + length - step - 1))
            .collect::<Vec<_>>();
        records.push(plane_record(PLANE));
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let graph = crate::test_support::with_service_context(|ctx| {
            super::super::parse_from_records(
                ctx,
                &[],
                &records,
                &[],
                super::super::B5GraphScope::Carriers,
                &mut refusal,
            )
        })
        .expect("parse the records")
        .expect("carrier graph");
        (graph.surfaces, refusal.take_notes())
    };

    let (surfaces, notes) = chain(BOUND - 1);
    assert_eq!(
        surfaces.get(&(PLANE + BOUND - 1)),
        surfaces.get(&PLANE),
        "each step of a chain within the bound resolves"
    );
    assert!(notes.is_empty());

    let (surfaces, notes) = chain(BOUND + 1);
    assert_eq!(surfaces.get(&(PLANE + BOUND)), surfaces.get(&PLANE));
    assert_eq!(surfaces.get(&(PLANE + BOUND + 1)), None);
    let [note] = notes.as_slice() else {
        panic!("one bounded population");
    };
    assert_eq!(
        note.code,
        crate::loss::CatiaLossCode::TopologyObjectStreamWorkSliceExhausted.kind()
    );
    assert!(note.message.contains("256 passes"));
}

#[test]
fn a_surface_with_a_refused_construction_still_reaches_an_earlier_record() {
    let records = [plane_chamfer(20, 10), plane_chamfer(10, 1), plane_record(1)];
    let graph = crate::test_support::with_service_context(|ctx| {
        super::super::parse_from_records(
            ctx,
            &[],
            &records,
            &[],
            super::super::B5GraphScope::Carriers,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("parse the records")
    .expect("carrier graph");
    assert!(graph.surfaces.contains_key(&1));
    assert_eq!(graph.surfaces.get(&10), graph.surfaces.get(&1));
    assert_eq!(graph.surfaces.get(&20), graph.surfaces.get(&1));
}

#[test]
fn two_offsets_that_name_one_cache_both_take_it() {
    let record = |class, object_id, payload| B5Record {
        offset: 0,
        family: 0xb5,
        class,
        object_id,
        payload,
    };
    let mut cache = vec![0x81, 0x83];
    for value in [-0.5f64, -2.0, -4.0, 3.0, 5.0] {
        cache.extend_from_slice(&value.to_le_bytes());
    }
    let mut offset = vec![0x82, 0x82, 0x83];
    offset.extend_from_slice(&(-0.5f64).to_le_bytes());
    offset.push(0x01);
    for value in [-2.0f64, 3.0, -4.0, 5.0] {
        offset.extend_from_slice(&value.to_le_bytes());
    }
    let records = [
        record(
            0x27,
            3,
            crate::test_support::test_b5::b5_plane_payload([0.0; 3]),
        ),
        record(0x31, 2, cache),
        record(0x30, 8, offset.clone()),
        record(0x30, 9, offset),
    ];
    let graph = crate::test_support::with_service_context(|ctx| {
        super::super::parse_from_records(
            ctx,
            &[],
            &records,
            &[],
            super::super::B5GraphScope::Carriers,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("parse the records")
    .expect("carrier graph");
    for offset in [8, 9] {
        assert!(graph.offset_surfaces.contains_key(&offset), "{offset}");
    }
}
