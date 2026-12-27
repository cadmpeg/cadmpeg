// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use super::{
    append_record_links, hatch_plane_transform, region_shell_groups, seal_for_test, set_exactness,
    stage_brep, stage_extrusion_caps, transform_decoded_curve, with_expand, with_expand_bytes,
    BrepDraft, BrepTransferInput, BrepTransferKind, CandidateError, CommittedExtrusionBoundary,
    DecodeContext, ObjectDisplay, ShellGrouping,
};
use crate::chunks::ArchiveVersion;
use crate::loss::Diagnostics;
use crate::loss::RhinoLossCode;
use crate::objects::ObjectRecord;
use crate::settings::MillimeterScale;
use crate::test_support::test_dump::{
    minimal_document, object_record, object_record_with_payload, point_payload, scan_with_objects,
    set_test_units, table, POINT_CLASS, REV_SURFACE_CLASS,
};
use crate::RhinoCodec;
use cadmpeg_ir::codec::Codec as _;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::draft::ModelCheckpoint;
use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::geometry::{pcurve::PcurveGeometry, Curve, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Body, BodyKind, Point, Sense};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::unknown::NativeUnknownRecord;
use cadmpeg_ir::{Exactness, SourceObjectAssociation};

mod carrier_copy;
mod display;
mod extrusion_body;
mod given_up;
mod hidden_layers;
mod local_limits;
mod polycurve_continuity;
mod procedural_surfaces;
mod rational_ranges;

fn line_nurbs(start: f64, end: f64, rational: bool) -> NurbsCurve {
    NurbsCurve::from_lanes(
        1,
        vec![start, start, end, end],
        vec![Point3::new(start, 0.0, 0.0), Point3::new(end, 0.0, 0.0)],
        rational.then(|| vec![2.0, 1.0]),
        false,
    )
    .expect("valid test line")
}

fn decoded_nurbs(curve: NurbsCurve) -> crate::curves::DecodedCurve {
    crate::curves::DecodedCurve::leaf(
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        crate::loss::Diagnostics::new(),
    )
}

fn with_service_policy<R>(
    scan: &crate::container::Scan<'_>,
    configure: impl FnOnce(&mut cadmpeg_core::decode::DecodePolicy),
    f: impl FnOnce(crate::mesh::MeshExpand<'_>) -> R,
) -> R {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    configure(&mut policy);
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(scan.data, &arena, &policy)
            .expect("test scan fits the root limit");
    f(crate::mesh::MeshExpand::new(&ctx, root))
}

fn with_entity_limit<R>(
    scan: &crate::container::Scan<'_>,
    limit: u64,
    f: impl FnOnce(crate::mesh::MeshExpand<'_>) -> R,
) -> R {
    with_service_policy(scan, |policy| policy.limits.max_entities = limit, f)
}

#[track_caller]
fn assert_refused(error: &cadmpeg_core::CodecError, operation: &str) {
    assert!(
        matches!(
            error,
            cadmpeg_core::CodecError::ResourceLimit(refusal)
                if refusal.operation == operation
        ),
        "unexpected refusal: {error}"
    );
}

#[track_caller]
fn entity_limit_boundary(
    scan: &crate::container::Scan<'_>,
    refused: u64,
    check: impl FnOnce(&CadIr),
) -> cadmpeg_core::CodecError {
    let refusal = with_entity_limit(scan, refused, |expand| {
        let mut context = DecodeContext::new(RhinoCodec.native_token(), scan, expand)
            .expect("transaction admitted");
        let result = context.decode_geometry();
        assert!(
            result.is_err(),
            "points: {}, warnings: {:?}",
            context.session.document().geometry.points.len(),
            context.report.phase_warnings
        );
        result.expect_err("the entities exceed the limit")
    });
    with_entity_limit(scan, refused + 1, |expand| {
        let mut context = DecodeContext::new(RhinoCodec.native_token(), scan, expand)
            .expect("transaction admitted");
        context.decode_geometry().expect("the entities fit");
        check(context.session.document());
    });
    refusal
}

#[test]
fn point_commit_propagates_entity_limit() {
    let object = object_record_with_payload(
        ArchiveVersion::V5,
        1,
        POINT_CLASS,
        &point_payload([2.0, 0.0, 0.0]),
    );
    let mut scan = scan_with_objects(&[object]);
    set_test_units(&mut scan, 1.0);
    let refusal = entity_limit_boundary(&scan, 4, |session| {
        assert_eq!(session.geometry.points.len(), 1);
    });
    assert!(matches!(
        refusal,
        cadmpeg_core::CodecError::ResourceLimit(ref limit)
            if limit.operation == "rhino_instance_entities"
    ));
}

#[test]
fn each_retained_object_record_counts_toward_the_entity_limit() {
    let records = [0_u8; 3].map(|_| object_record(ArchiveVersion::V5, 1, [0; 16]));
    let scan = scan_with_objects(&records);
    for (limit, fits) in [(2, false), (3, true)] {
        with_entity_limit(&scan, limit, |expand| {
            let context = DecodeContext::new(RhinoCodec.native_token(), &scan, expand);
            assert_eq!(context.is_ok(), fits, "{limit}");
        });
    }
}

#[test]
fn transaction_source_record_bytes_refuse_retained_limit() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, POINT_CLASS)]);
    let length = scan.objects[0].range().len();
    assert!(length > 0);
    with_service_policy(
        &scan,
        |policy| {
            policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(length - 1);
        },
        |expand| {
            let error = DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
                .err()
                .expect("source record bytes exceed the retained limit");
            assert_refused(&error, "Rhino source record bytes");
        },
    );
    assert!(with_expand(&scan, |expand| DecodeContext::new(
        RhinoCodec.native_token(),
        &scan,
        expand
    )
    .is_ok()));
}

fn associated_point(id: &str, object_id: &str) -> Point {
    Point::new(
        id.try_into().expect("valid id"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite point"),
        Some(SourceObjectAssociation {
            geometry_role: None,
            format: cadmpeg_ir::codec_id!("rhino"),
            object_id: cadmpeg_core::text::NonBlankString::new(object_id)
                .expect("nonblank source id"),
            instance_path: Vec::new(),
        }),
    )
}

#[test]
fn candidate_validation_propagates_entity_limit() {
    let scan = scan_with_objects(&[]);
    let refusal = with_entity_limit(&scan, 0, |expand| {
        let mut context = DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
            .expect("transaction admitted");
        context
            .validate_candidate_fallible(|candidate, _| {
                candidate.geometry.points.push(associated_point(
                    "rhino:test:point#limited",
                    "point-limited",
                ));
                Ok::<_, CandidateError>(())
            })
            .expect_err("candidate entity exceeds zero")
    });
    assert!(
        matches!(
            refusal,
            CandidateError::Codec(cadmpeg_core::CodecError::ResourceLimit(ref limit))
                if limit.operation == "rhino_instance_entities"
        ),
        "{refusal:?}"
    );
}

#[test]
fn hatch_plane_places_and_scales_plane_space_loops_once() {
    let admitted = |values| {
        crate::settings::CoordinateLane::Admitted(
            cadmpeg_ir::units::FiniteVector::new(values).expect("finite test plane"),
        )
    };
    let plane = crate::settings::Plane {
        origin: admitted([10.0, 20.0, 30.0]),
        xaxis: cadmpeg_ir::units::FiniteVector::new([0.0, 1.0, 0.0]).expect("finite test x axis"),
        yaxis: cadmpeg_ir::units::FiniteVector::new([-1.0, 0.0, 0.0]).expect("finite test y axis"),
        zaxis: cadmpeg_ir::units::FiniteVector::new([0.0, 0.0, 1.0]).expect("finite test z axis"),
        equation: crate::settings::CoordinateLane::Admitted(
            cadmpeg_ir::units::FiniteVector::new([0.0, 0.0, 1.0, -30.0])
                .expect("finite test plane equation"),
        ),
    };
    let mut curve = decoded_nurbs(line_nurbs(0.0, 2.0, false));
    transform_decoded_curve(
        &mut curve,
        hatch_plane_transform(
            &plane,
            crate::test_support::millimeter_scale(10.0),
            "rhino hatch record #test",
        )
        .expect("a finite plane states a transform"),
    )
    .expect("required invariant");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = curve.reported_geometry() else {
        panic!("hatch loop must remain NURBS");
    };
    assert_eq!(curve.control_points()[0], Point3::new(100.0, 200.0, 300.0));
    assert_eq!(curve.control_points()[1], Point3::new(100.0, 220.0, 300.0));
}

fn region_resolved(raw: &crate::brep::RawBrep) -> crate::brep::ResolvedBrep {
    crate::brep::ResolvedBrep {
        faces: vec![crate::brep::ResolvedFace {
            surface: 0,
            loops: Vec::new(),
        }],
        face_sides: raw
            .face_sides
            .iter()
            .map(|side| crate::brep::ResolvedFaceSide {
                face: usize::try_from(side.face).expect("face position"),
                region: usize::try_from(side.region).ok(),
            })
            .collect(),
        ..crate::brep::ResolvedBrep::default()
    }
}

fn region_raw(
    face_sides: Vec<crate::brep::RawBrepFaceSide>,
    regions: Vec<crate::brep::RawBrepRegion>,
) -> crate::brep::RawBrep {
    crate::brep::RawBrep {
        minor: 3,
        faces: vec![crate::brep::RawBrepFace {
            index: 0,
            loops: Vec::new(),
            surface: 0,
            reversed_surface: false,
            material_channel: 0,
            uuid: None,
            color: None,
            source_range: 0..0,
        }],
        face_sides,
        regions,
        ..crate::brep::RawBrep::default()
    }
}

fn region(region_type: i32) -> crate::brep::RawBrepRegion {
    crate::brep::RawBrepRegion {
        region_type,
        sides: Vec::new(),
        bounds: crate::settings::BoundingBox {
            minimum: crate::test_support::point3([0.0, 0.0, 0.0]),
            maximum: crate::test_support::point3([1.0, 1.0, 1.0]),
        },
        source_range: 0..0,
    }
}

fn append_line_payload(
    data: &mut Vec<u8>,
    from: [f64; 3],
    to: [f64; 3],
    dimension: i32,
) -> std::ops::Range<usize> {
    let start = data.len();
    data.push(0x10);
    for value in from.into_iter().chain(to) {
        data.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.0_f64, 1.0] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    data.extend_from_slice(&dimension.to_le_bytes());
    start..data.len()
}

fn append_plane_payload(data: &mut Vec<u8>) -> std::ops::Range<usize> {
    let start = data.len();
    data.push(0x11);
    for value in [
        0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,
    ] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..4 {
        for value in [0.0_f64, 1.0] {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    start..data.len()
}

fn class_uuid(wire: [u8; 16]) -> crate::wire::Uuid {
    crate::wire::Uuid::from_wire(wire)
}

fn child(
    class_uuid: crate::wire::Uuid,
    class_data_range: std::ops::Range<usize>,
) -> crate::brep::RawBrepCarrier {
    crate::brep::RawBrepCarrier::Object(crate::brep::RawBrepChild {
        class_uuid,
        source_range: class_data_range.clone(),
        class_data_range,
    })
}

fn object_at(
    slots: &[Option<crate::brep::RawBrepCarrier>],
    index: usize,
) -> &crate::brep::RawBrepChild {
    match &slots[index] {
        Some(crate::brep::RawBrepCarrier::Object(child)) => child,
        slot => panic!("slot {index} is no archive object: {slot:?}"),
    }
}

fn source_shaped_plane_brep() -> (Vec<u8>, crate::brep::RawBrep) {
    let line_uuid = class_uuid([
        0xdb, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ]);
    let plane_uuid = class_uuid([
        0xdf, 0xd4, 0xd7, 0x4e, 0x47, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ]);
    let mut data = Vec::new();
    let c3_ranges = [
        append_line_payload(&mut data, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 3),
        append_line_payload(&mut data, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3),
        append_line_payload(&mut data, [0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 3),
    ];
    let c2_ranges = [
        append_line_payload(&mut data, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2),
        append_line_payload(&mut data, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 2),
        append_line_payload(&mut data, [0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 2),
    ];
    let surface_range = append_plane_payload(&mut data);
    let interval = finite_interval([0.0, 1.0]);
    let endpoints = [[0, 1], [1, 2], [2, 0]];
    let vertices = [[0, 2], [0, 1], [1, 2]]
        .into_iter()
        .enumerate()
        .map(|(index, edges)| crate::brep::RawBrepVertex {
            index: i32::try_from(index).expect("index"),
            point: crate::settings::CoordinateLane::Admitted(
                crate::test_support::point3([
                    f64::from(u8::from(index == 1)),
                    f64::from(u8::from(index == 2)),
                    0.0,
                ])
                .0,
            ),
            edges: edges.into_iter().collect(),
            tolerance: 0.01,
            source_range: 0..0,
        })
        .collect();
    let edges = endpoints
        .into_iter()
        .enumerate()
        .map(|(index, vertices)| crate::brep::RawBrepEdge {
            index: i32::try_from(index).expect("index"),
            curve: i32::try_from(index).expect("index"),
            proxy_reversed: false,
            proxy_domain: interval,
            vertices,
            trims: vec![i32::try_from(index).expect("index")],
            tolerance: 0.01,
            domain: interval,
            source_range: 0..0,
        })
        .collect();
    let trims = endpoints
        .into_iter()
        .enumerate()
        .map(|(index, vertices)| crate::brep::RawBrepTrim {
            index: i32::try_from(index).expect("index"),
            curve: Some(i32::try_from(index).expect("index")),
            proxy_domain: interval,
            edge: Some(i32::try_from(index).expect("index")),
            vertices,
            reversed_3d: false,
            trim_type: crate::brep::RawTrimKind::Boundary,
            iso: crate::brep::RawTrimIso::None,
            loop_index: 0,
            tolerances: [0.02, 0.03],
            domain: interval,
            proxy_reversed: false,
            reserved: Vec::new(),
            legacy_tolerances: [0.02, 0.03],
            source_range: 0..0,
        })
        .collect();
    (
        data,
        crate::brep::RawBrep {
            minor: 2,
            c2: c2_ranges
                .into_iter()
                .map(|range| Some(child(line_uuid, range)))
                .collect(),
            c3: c3_ranges
                .into_iter()
                .map(|range| Some(child(line_uuid, range)))
                .collect(),
            surfaces: vec![Some(child(plane_uuid, surface_range))],
            vertices,
            edges,
            trims,
            loops: vec![crate::brep::RawBrepLoop {
                index: 0,
                trims: vec![0, 1, 2],
                loop_type: crate::brep::RawLoopKind::Outer,
                face: 0,
                source_range: 0..0,
            }],
            faces: vec![crate::brep::RawBrepFace {
                index: 0,
                loops: vec![0],
                surface: 0,
                reversed_surface: false,
                material_channel: 0,
                uuid: None,
                color: None,
                source_range: 0..0,
            }],
            is_solid: crate::brep::RawSolidFlag::Known(crate::brep::SolidState::NotSolid),
            ..crate::brep::RawBrep::default()
        },
    )
}

fn group_region_shells(
    face_sides: Vec<crate::brep::RawBrepFaceSide>,
    regions: Vec<crate::brep::RawBrepRegion>,
) -> ShellGrouping {
    let raw = region_raw(face_sides, regions);
    with_expand_bytes(&[], |expand| {
        region_shell_groups(expand.ctx(), &raw, &region_resolved(&raw), &[0])
            .expect("shell-group allocation")
    })
}

#[track_caller]
fn assert_shells(grouping: &ShellGrouping, regions: &[usize], faces: &[Vec<usize>]) {
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.region)
            .collect::<Vec<_>>(),
        regions
    );
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.faces.clone())
            .collect::<Vec<_>>(),
        faces
    );
}

#[test]
fn representable_region_uses_bounded_membership_and_serialized_direction() {
    let grouping = group_region_shells(
        vec![
            crate::brep::RawBrepFaceSide {
                index: 0,
                region: 1,
                face: 0,
                direction: 1,
                source_range: 0..0,
            },
            crate::brep::RawBrepFaceSide {
                index: 1,
                region: 0,
                face: 0,
                direction: -1,
                source_range: 0..0,
            },
        ],
        vec![region(0), region(1)],
    );
    assert!(!grouping.fallback);
    assert_eq!(grouping.face_groups, vec![0]);
    assert_shells(&grouping, &[1], &[vec![0]]);
}

#[test]
fn two_bounded_regions_sharing_one_face_use_deterministic_incidence_fallback() {
    let grouping = group_region_shells(
        vec![
            crate::brep::RawBrepFaceSide {
                index: 0,
                region: 1,
                face: 0,
                direction: 1,
                source_range: 0..0,
            },
            crate::brep::RawBrepFaceSide {
                index: 1,
                region: 2,
                face: 0,
                direction: -1,
                source_range: 0..0,
            },
        ],
        vec![region(0), region(1), region(1)],
    );
    assert!(grouping.fallback);
    assert_shells(&grouping, &[0], &[vec![0]]);
}

#[test]
fn c2_polycurve_merges_clamped_rational_segments_in_parent_domain() {
    let compound = crate::curves::DecodedCurve::Compound {
        children: vec![
            (
                finite_parameter(10.0),
                decoded_nurbs(line_nurbs(0.0, 1.0, true)),
            ),
            (
                finite_parameter(20.0),
                decoded_nurbs(line_nurbs(-2.0, 2.0, false)),
            ),
        ],
        end_parameter: finite_parameter(40.0),
        scale: crate::settings::MillimeterScale::IDENTITY,
        warnings: Diagnostics::new(),
    };
    let merged = crate::curves::exact_nurbs(&compound, 0)
        .expect("merge")
        .curve;
    assert_eq!(
        merged.knots().as_slice(),
        vec![10.0, 10.0, 20.0, 40.0, 40.0]
    );
    assert_eq!(merged.control_points().len(), 3);
    assert_eq!(merged.pole_rows().weights(), Some(vec![2.0, 1.0, 1.0]));
    assert!(!merged.periodic());
}

#[test]
fn recursive_c2_polycurve_preserves_nested_parent_parameterization() {
    let nested = crate::curves::DecodedCurve::Compound {
        children: vec![
            (
                finite_parameter(0.0),
                decoded_nurbs(line_nurbs(0.0, 1.0, false)),
            ),
            (
                finite_parameter(1.0),
                decoded_nurbs(line_nurbs(0.0, 1.0, false)),
            ),
        ],
        end_parameter: finite_parameter(2.0),
        scale: crate::settings::MillimeterScale::IDENTITY,
        warnings: Diagnostics::new(),
    };
    let outer = crate::curves::DecodedCurve::Compound {
        children: vec![(finite_parameter(5.0), nested)],
        end_parameter: finite_parameter(9.0),
        scale: crate::settings::MillimeterScale::IDENTITY,
        warnings: Diagnostics::new(),
    };
    let merged = crate::curves::exact_nurbs(&outer, 0)
        .expect("nested merge")
        .curve;
    assert_eq!(merged.knots().as_slice(), vec![5.0, 5.0, 7.0, 9.0, 9.0]);
}

#[test]
fn unequal_degree_c2_polycurve_elevates_lower_degree() {
    let quadratic = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ],
        Some(vec![1.0, 0.5, 1.0]),
        false,
    )
    .expect("valid quadratic");
    let compound = crate::curves::DecodedCurve::Compound {
        children: vec![
            (
                finite_parameter(0.0),
                decoded_nurbs(line_nurbs(0.0, 1.0, false)),
            ),
            (finite_parameter(1.0), decoded_nurbs(quadratic)),
        ],
        end_parameter: finite_parameter(2.0),
        scale: crate::settings::MillimeterScale::IDENTITY,
        warnings: Diagnostics::new(),
    };
    let merged = crate::curves::exact_nurbs(&compound, 0)
        .expect("degree elevation")
        .curve;
    assert_eq!(merged.degree(), 2);
    assert_eq!(merged.control_points().len(), 5);
    assert_eq!(
        merged.knots().as_slice(),
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0]
    );
}

fn cap_boundary(points: &[Point3]) -> crate::extrusion::ExtrusionBoundary {
    let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0];
    let start = NurbsCurve::from_lanes(1, knots.clone(), points.to_vec(), None, false)
        .expect("valid cap start");
    let end_points = points
        .iter()
        .map(|point| Point3::new(point.x, point.y, point.z + 5.0))
        .collect::<Vec<_>>();
    let end =
        NurbsCurve::from_lanes(1, knots.clone(), end_points, None, false).expect("valid cap end");
    let pcurve_points = points
        .iter()
        .map(|point| Point2::new(point.x, point.y))
        .collect::<Vec<_>>();
    let pcurve = crate::extrusion::CapPcurve {
        degree: 1,
        knots,
        control_points: pcurve_points,
        weights: None,
        periodic: false,
    };
    crate::extrusion::ExtrusionBoundary {
        start_curve: decoded_nurbs(start.clone()),
        start_nurbs: start.clone(),
        end_nurbs: end.clone(),
        start_pcurve: pcurve.clone(),
        end_pcurve: pcurve,
        lateral: crate::surfaces::extrusion_nurbs(
            &start,
            &end,
            cadmpeg_ir::units::FiniteVector::new([0.0, 5.0]).expect("finite path domain"),
            false,
            0,
        )
        .expect("valid cap lateral"),
    }
}

fn cap_extrusion(caps: [bool; 2]) -> crate::extrusion::DecodedExtrusion {
    let outer = cap_boundary(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(4.0, 4.0, 0.0),
        Point3::new(0.0, 4.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
    ]);
    let inner = cap_boundary(&[
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(1.0, 2.0, 0.0),
        Point3::new(2.0, 2.0, 0.0),
        Point3::new(2.0, 1.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
    ]);
    crate::extrusion::DecodedExtrusion {
        boundaries: vec![outer, inner],
        direction: Vector3::new(0.0, 0.0, 5.0),
        cap_origins: [Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 5.0)],
        cap_normals: [cadmpeg_ir::units::UnitVector3::Z_AXIS; 2],
        cap_u_axes: [cadmpeg_ir::units::UnitVector3::X_AXIS; 2],
        caps,
        meshes: Vec::new(),
        warnings: Diagnostics::new(),
    }
}

fn test_association() -> SourceObjectAssociation {
    SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("rhino"),
        object_id: cadmpeg_core::text::NonBlankString::new("extrusion".to_string())
            .expect("nonempty source identity"),
        instance_path: Vec::new(),
    }
}

#[test]
fn candidate_rejections_distinguish_admission_from_validation() {
    let scan = scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context =
            DecodeContext::new(RhinoCodec.native_token(), &scan, expand).expect("test transaction");
        let admission =
            context.validate_candidate_fallible::<(), String>(|_, _| Err("admission".into()));
        assert!(
            matches!(admission, Err(CandidateError::Admission(message)) if message == "admission")
        );
        let validation = context.validate_candidate_fallible(|candidate, _| {
            let point = Point::new(
                "rhino:test:point#duplicate"
                    .try_into()
                    .expect("point identity"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            );
            candidate.geometry.points.extend([point.clone(), point]);
            Ok::<(), String>(())
        });
        assert!(matches!(validation, Err(CandidateError::Validation(_))));
        assert!(context.session.document().geometry.points.is_empty());
    });
}

#[test]
fn candidate_rejection_restores_native_records_annotations_and_all_model_arenas() {
    use cadmpeg_ir::assets::{Asset, AssetContent, AssetData};
    use cadmpeg_ir::native::NativeRecord;

    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, [0; 16])]);
    for admission_failure in [true, false] {
        with_expand(&scan, |expand| {
            let mut context = DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
                .expect("test transaction");
            let before_ir = context.session.document().clone();
            let before_annotations = context.annotations.clone();
            let before_budget = context.expansion_budget.entities;
            let result = context.validate_candidate_fallible(|candidate, annotations| {
                candidate.model.assets.push(Asset {
                    id: "rhino:test:asset#rejected".try_into().unwrap(),
                    name: None,
                    media_type: None,
                    content: AssetContent::Embedded {
                        data: AssetData::new(vec![1]).unwrap(),
                    },
                    native_ref: None,
                });
                candidate
                    .native
                    .namespace_any_mut(cadmpeg_ir::codec_id!("rhino"))
                    .arenas_mut()
                    .insert(
                        cadmpeg_core::nonblank_literal!("history_records"),
                        vec![NativeRecord::new(
                            cadmpeg_ir::ids::Identity::new("rhino:history:record#rejected")
                                .expect("valid identity"),
                            serde_json::Map::new(),
                        )
                        .unwrap()],
                    );
                {
                    set_exactness(
                        annotations,
                        cadmpeg_ir::ids::Identity::new("rhino:test:asset#rejected")
                            .expect("identity grammar"),
                        Exactness::Derived,
                    );
                }
                if admission_failure {
                    return Err::<(), String>("source admission refusal".into());
                }
                let point = Point::new(
                    "rhino:test:point#duplicate".try_into().unwrap(),
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                        .expect("a finite position is a point"),
                    None,
                );
                candidate.geometry.points.extend([point.clone(), point]);
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(context.session.document(), &before_ir);
            assert_eq!(context.annotations, before_annotations);
            assert_eq!(context.expansion_budget.entities, before_budget);
            let decoded = context
                .commit()
                .expect("rejected candidate remains committable");
            assert_eq!(decoded.ir.native_unknowns("rhino").unwrap().len(), 1);
            assert_eq!(decoded.source_fidelity.retained_records().len(), 1);
        });
    }
}

#[test]
fn successful_candidate_keeps_preceding_arena_order_for_instance_checkpoints() {
    let scan = scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context =
            DecodeContext::new(RhinoCodec.native_token(), &scan, expand).expect("test transaction");
        let point = |key| {
            Point::new(
                format!("rhino:test:point#{key}").try_into().unwrap(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("rhino"),
                    object_id: cadmpeg_core::text::NonBlankString::new(format!("point-{key}"))
                        .unwrap(),
                    instance_path: Vec::new(),
                }),
            )
        };
        context.ir_mut().geometry.points.push(point("z"));
        let checkpoint = ModelCheckpoint::capture(context.session.document());
        context
            .validate_candidate_fallible(|candidate, _| {
                candidate.geometry.points.push(point("a"));
                Ok::<_, CandidateError>(())
            })
            .expect("distinct point admitted");
        assert_eq!(
            context
                .session
                .document()
                .geometry
                .points
                .get(checkpoint.arena_len::<Point>()..)
                .unwrap()[0]
                .id
                .as_str(),
            "rhino:test:point#a"
        );
        checkpoint.discard_appended(context.ir_mut()).unwrap();
        assert_eq!(context.session.document().geometry.points.len(), 1);
        assert_eq!(
            context.session.document().geometry.points[0].id.as_str(),
            "rhino:test:point#z"
        );
    });
}

#[test]
fn extrusion_caps_build_outer_and_hole_loops_with_opposite_face_senses() {
    for (caps, expected_faces) in [([true, false], 1), ([false, true], 1), ([true, true], 2)] {
        let mut ir = CadIr::empty();
        let association = test_association();
        let extrusion = cap_extrusion(caps);
        let boundaries = extrusion
            .boundaries
            .iter()
            .enumerate()
            .map(|(index, boundary)| {
                let id: cadmpeg_ir::ids::CurveId = format!("rhino:object:curve#cap-{index}")
                    .try_into()
                    .expect("valid identity");
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        boundary.start_nurbs.clone(),
                    )),
                    source_object: Some(association.clone()),
                });
                CommittedExtrusionBoundary {
                    boundary,
                    directrix: id,
                }
            })
            .collect::<Vec<_>>();
        assert!(stage_extrusion_caps(
            &mut ir,
            &mut cadmpeg_ir::Annotations::default(),
            "caps",
            &association,
            &ObjectDisplay::default(),
            &extrusion,
            &boundaries,
        )
        .is_ok());
        assert_eq!(ir.geometry.faces.len(), expected_faces);
        assert_eq!(ir.geometry.regions.len(), expected_faces);
        assert_eq!(ir.geometry.shells.len(), expected_faces);
        assert_eq!(ir.geometry.loops.len(), expected_faces * 2);
        assert_eq!(ir.geometry.pcurves.len(), expected_faces * 2);
        if expected_faces == 2 {
            assert_eq!(ir.geometry.faces[0].sense, Sense::Reversed);
            assert_eq!(ir.geometry.faces[1].sense, Sense::Forward);
        }
        cadmpeg_ir::examples::add_document_root(&mut ir);
        assert_eq!(
            cadmpeg_ir::validate_neutral(&ir)
                .expect("validate the neutral model")
                .error_count(),
            0
        );
    }
}

#[test]
fn decode_context_transitions_object_status_once_and_links_unknowns() {
    let archive = ArchiveVersion::V5;
    let object = object_record(archive, 1, [0; 16]);
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &[object]),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("required invariant");
    crate::decode::with_expand(&scan, |expand| {
        let mut context =
            crate::decode::DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
                .expect("test transaction");
        assert!(context.object(0).is_some());
        assert!(context.unknown(0).is_some());
        assert_eq!(
            context.unit_binding(),
            crate::settings::UnitBinding::Unavailable
        );
        assert_eq!(context.archive(), archive);
        context
            .append_link(0, "rhino:curve#2")
            .expect("admitted link");
        context
            .append_link(0, "rhino:curve#1")
            .expect("admitted link");
        context
            .append_link(0, "rhino:curve#2")
            .expect("admitted link");
        assert_eq!(
            context.unknown(0).expect("required invariant").links(),
            vec!["rhino:curve#1".to_string(), "rhino:curve#2".to_string()]
        );
        let own_id = context
            .unknown(0)
            .expect("required invariant")
            .id()
            .to_string();
        context
            .append_links(
                0,
                &[
                    "rhino:curve#3".to_string(),
                    "rhino:curve#1".to_string(),
                    own_id,
                    "rhino:curve#0".to_string(),
                ],
            )
            .expect("admitted links");
        assert_eq!(
            context.unknown(0).expect("required invariant").links(),
            [
                "rhino:curve#0",
                "rhino:curve#1",
                "rhino:curve#2",
                "rhino:curve#3"
            ]
        );
        assert!(context.mark_decoded(0));
        assert!(!context.mark_decoded(0));
        assert!(!context.mark_failed(0, Cause::Unreadable, format_args!("test failure")));
        assert_eq!(context.ir_mut().geometry.bodies.len(), 0);
        context
            .unknown_links_mut(0)
            .expect("required invariant")
            .clear();
        let result =
            crate::decode::seal_for_test(context.commit().expect("test decode commit"), false);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.severity == Severity::Info));
        assert_eq!(
            result
                .ir()
                .native_unknowns("rhino")
                .expect("required invariant")
                .len(),
            1
        );
        let validation =
            cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
        assert_eq!(validation.error_count(), 0);
    });
}

#[test]
fn rejected_expansion_leaves_no_staged_entities_or_native_links() {
    let archive = ArchiveVersion::V5;
    let objects = [
        object_record(archive, 1, [0; 16]),
        object_record(archive, 1, [0; 16]),
    ];
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &objects),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("required invariant");
    for fail_admission in [false, true] {
        with_expand(&scan, |expand| {
            let mut context = DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
                .expect("test transaction");
            let before_ir = context.session.document().clone();
            let outcome = context
                .expand_atomically(|ctx| {
                    let point = associated_point("rhino:test:point#staged", "point-staged");
                    let point_id = point.id.clone();
                    ctx.validate_candidate_fallible(|candidate, annotations| {
                        candidate.geometry.points.push(point);
                        set_exactness(annotations, &point_id, Exactness::Derived);
                        Ok::<(), CandidateError>(())
                    })
                    .expect("staged point admitted");
                    ctx.append_link(0, point_id.as_str())
                        .expect("link recorded in expansion undo");
                    if fail_admission {
                        // Introduce a duplicate identity directly on the appended model so
                        // `expand_staged`'s final `admit_appended` check rejects atomically.
                        let dup = associated_point("rhino:test:point#dup", "point-dup");
                        ctx.session
                            .append_geometry_mut()
                            .expect("append geometry")
                            .points
                            .extend([dup.clone(), dup]);
                        ctx.append_link(1, "rhino:test:point#dup")
                            .expect("duplicate link recorded in expansion undo");
                        Ok::<(), super::ReferenceFailure>(())
                    } else {
                        Err(super::ReferenceFailure::Semantic(
                            "simulated expansion refusal".to_owned(),
                        ))
                    }
                })
                .expect("codec succeeds");
            assert!(
                matches!(outcome, Err(Some(_))),
                "expected atomic refusal, got {outcome:?}"
            );
            assert_eq!(context.session.document(), &before_ir);
            assert!(context.session.document().geometry.points.is_empty());
            for order in [0, 1] {
                assert!(
                    context.unknown(order).expect("unknown").links().is_empty(),
                    "record {order} retained dangling links after rollback"
                );
            }
            let committed = crate::decode::seal_for_test(
                context.commit().expect("commit after rollback"),
                false,
            );
            let report = cadmpeg_ir::validate_neutral(committed.ir()).expect("validate neutral");
            assert_eq!(report.error_count(), 0, "{report:?}");
        });
    }
}

#[test]
fn expansion_undo_restores_touched_links_and_statuses_exactly() {
    let archive = ArchiveVersion::V5;
    let objects = [
        object_record(archive, 1, [0; 16]),
        object_record(archive, 1, [0; 16]),
        object_record(archive, 1, [0; 16]),
    ];
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &objects),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("required invariant");
    with_expand(&scan, |expand| {
        let mut context =
            DecodeContext::new(RhinoCodec.native_token(), &scan, expand).expect("test transaction");
        context
            .append_links(0, &["rhino:curve#5", "rhino:curve#1"])
            .expect("admitted links");
        assert!(context.mark_decoded(2));
        let links = |context: &DecodeContext<'_>| {
            (0..3)
                .map(|order| {
                    context
                        .unknown(order)
                        .expect("required invariant")
                        .links()
                        .to_vec()
                })
                .collect::<Vec<_>>()
        };
        let before = links(&context);

        context.expansion_undo = Some(super::ExpansionUndo::default());
        context
            .append_links(
                0,
                &[
                    "rhino:curve#9",
                    "rhino:curve#1",
                    "rhino:curve#3",
                    "rhino:curve#3",
                ],
            )
            .expect("admitted links");
        context
            .append_link(1, "rhino:curve#0")
            .expect("admitted link");
        assert!(context.mark_decoded(1));
        assert!(!context.mark_failed(2, Cause::Unreadable, format_args!("test failure")));
        assert_ne!(links(&context), before);
        let undo = context.expansion_undo.take().expect("active undo log");
        assert_eq!(undo.links.len(), 3);
        context.undo_expansion(undo).expect("undo expansion");

        assert_eq!(links(&context), before);
        assert!(context.mark_failed(1, Cause::Unreadable, format_args!("test failure")));
        assert!(!context.mark_decoded(2));
    });
}

#[test]
fn source_record_links_refuse_retained_limit() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, POINT_CLASS)]);
    let length = scan.objects[0].range().len();
    with_service_policy(
        &scan,
        |policy| {
            policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(length + 16);
        },
        |expand| {
            let mut context = DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
                .expect("source record bytes fit the retained limit");
            context
                .append_link(0, "rhino:curve#1")
                .expect("a short link fits the retained limit");
            let error = context
                .append_link(0, "rhino:curve#with-a-long-identity")
                .expect_err("the link copy exceeds the retained limit");
            assert_refused(&error, "Rhino source record link");
            assert_eq!(
                context.unknown(0).expect("required invariant").links(),
                ["rhino:curve#1"]
            );
        },
    );
}

#[test]
fn unknown_surface_placeholder_does_not_report_geometry_transfer() {
    let archive = ArchiveVersion::V5;
    let object = object_record_with_payload(archive, 8, REV_SURFACE_CLASS, &[0]);
    let mut scan = scan_with_objects(&[object]);
    set_test_units(&mut scan, 1.0);
    let result = crate::decode::decode_for_test(&scan);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    ));
    assert!(!result.report().geometry_transferred());
}

#[test]
fn scaled_coordinate_overflow_gives_up_the_object_undecoded_and_repeats_deterministically() {
    let archive = ArchiveVersion::V5;
    let object =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([2.0, 0.0, 0.0]));
    let mut scan = scan_with_objects(&[object]);
    set_test_units(&mut scan, 1.0e308);
    let first = crate::decode::decode_for_test(&scan);
    let second = crate::decode::decode_for_test(&scan);
    assert!(first.ir().geometry.points.is_empty());
    assert_eq!(first.ir(), second.ir());
    assert_eq!(first.report(), second.report());
    let losses = &first.report().losses;
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()),
        "{losses:#?}"
    );
    assert!(
        !losses.iter().any(|loss| loss.severity == Severity::Error),
        "{losses:#?}"
    );
}

#[test]
fn an_unparsed_reference_is_one_give_up() {
    let scan = scan_with_objects(&[object_record_with_payload(
        ArchiveVersion::V5,
        0x1000,
        crate::test_support::test_dump::INSTANCE_REFERENCE_CLASS,
        &[],
    )]);
    let result = crate::decode::decode_for_test(&scan);
    let losses = &result.report().losses;
    let charges = losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .count();
    assert_eq!(charges, 1, "{losses:#?}");
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::ObjectFamilyNotTransferred.kind()),
        "{losses:#?}"
    );
    assert!(
        !losses
            .iter()
            .any(|loss| loss.message.contains("instance retained")),
        "{losses:#?}"
    );
}

/// Every value the solid cache defines decodes without a charge; a value
/// outside them is charged and the topology still states the body kind.
#[test]
fn only_a_solid_cache_value_outside_the_format_is_charged() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    for (value, charged) in [(0, 0), (1, 0), (2, 0), (3, 0), (4, 1), (-1, 1)] {
        let brep = crate::test_support::test_archive::object_record(
            0x10,
            crate::test_support::test_archive::BREP_CLASS,
            &crate::test_support::test_archive::solid_flagged_brep_payload(value),
        );
        let result = crate::RhinoCodec
            .decode(
                &mut std::io::Cursor::new(crate::test_support::test_archive::archive_writer(
                    "50",
                    200_206_170,
                    &[brep],
                )),
                &DecodeOptions::default(),
            )
            .expect("synthesized 3DM archive should decode");
        assert_eq!(
            result.ir().geometry.bodies[0].kind,
            BodyKind::Sheet,
            "{value}"
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == RhinoLossCode::EnumerationValueDegraded.kind())
                .count(),
            charged,
            "{value}"
        );
    }
}

#[test]
fn missing_stamp_carries_brep_typed_loss_codes() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let decode_archive = |bytes: Vec<u8>| {
        crate::RhinoCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthesized 3DM archive should decode")
    };
    let solid_brep = crate::test_support::test_archive::object_record(
        0x10,
        crate::test_support::test_archive::BREP_CLASS,
        &crate::test_support::test_archive::solid_flagged_brep_payload(1),
    );

    let unstamped = decode_archive(crate::test_support::test_archive::archive(
        std::slice::from_ref(&solid_brep),
    ));
    assert_eq!(unstamped.ir().geometry.bodies.len(), 1);
    assert_eq!(unstamped.ir().geometry.bodies[0].kind, BodyKind::Solid);
    assert!(
        unstamped
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::TopologyBodyKindGaugeSubstituted.kind()),
        "{:?}",
        unstamped.report().losses
    );
    assert!(
        unstamped.report().losses.iter().any(|loss| loss.code
            == RhinoLossCode::SourceWriterStampUnverified.kind()
            && loss.message.contains("edge domains")),
        "{:?}",
        unstamped.report().losses
    );

    let stamped = decode_archive(crate::test_support::test_archive::archive_writer(
        "50",
        200_206_170,
        &[solid_brep],
    ));
    assert_eq!(stamped.ir().geometry.bodies.len(), 1);
    assert_eq!(stamped.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert!(
        !stamped.report().losses.iter().any(|loss| {
            loss.code == RhinoLossCode::TopologyBodyKindGaugeSubstituted.kind()
                || loss.code == RhinoLossCode::SourceWriterStampUnverified.kind()
        }),
        "{:?}",
        stamped.report().losses
    );
}

#[test]
fn class_report_counts_terminal_outcomes_once() {
    let archive = ArchiveVersion::V5;
    let class = crate::hatch::CLASS;
    let objects = (0..5)
        .map(|_| object_record(archive, 1, class.to_wire()))
        .collect::<Vec<_>>();
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &objects),
        ],
    );
    let scan = crate::container::scan_owned(bytes).expect("object table");
    with_expand(&scan, |expand| {
        let mut context =
            DecodeContext::new(RhinoCodec.native_token(), &scan, expand).expect("test transaction");
        assert!(context.mark_native_retained(3, RhinoLossCode::HatchFillNotTransferred));
        assert!(context.mark_native_retained(1, RhinoLossCode::HatchFillNotTransferred));
        assert!(!context.mark_native_retained(3, RhinoLossCode::HatchFillNotTransferred));
        assert!(context.mark_decoded(0));
        assert!(context.mark_failed(2, Cause::Unreadable, format_args!("test failure")));
        assert!(!context.mark_decoded(2));
        let result = seal_for_test(context.commit().expect("test decode commit"), false);
        for (code, message) in [
            (RhinoLossCode::ObjectRecordCensus, "decoded 1/5 Rhino object records".to_string()),
            (RhinoLossCode::HatchFillNotTransferred, format!("framed and read 2 object record(s) for class {class}; construction state is retained as native passthrough")),
            (RhinoLossCode::ObjectFamilyNotTransferred, format!("retained 1 object record(s) for class {class}; geometry is not decoded")),
        ] {
            let losses = result.report().losses.iter().filter(|loss| loss.code == code.kind()).collect::<Vec<_>>();
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0].message, message);
        }
        let unreadable = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>();
        assert_eq!(unreadable.len(), 1);
        assert!(unreadable[0].starts_with("part object-record stream=\"\" offset="));
        assert!(unreadable[0].contains(&format!("of class {class}: test failure")));
        assert!(unreadable[0]
            .split_whitespace()
            .any(|token| token == "rhino:object:record#000002"));
    });
}

fn finite_interval(endpoints: [f64; 2]) -> crate::settings::Interval {
    crate::settings::Interval(
        cadmpeg_ir::units::FiniteVector::new(endpoints).expect("finite interval"),
    )
}

fn finite_parameter(value: f64) -> cadmpeg_ir::scalar::FiniteReal {
    cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite parameter")
}

mod brep;

#[test]
fn rigid_placement_moves_revolution_axes() {
    use super::place_procedural_surface;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
    use cadmpeg_ir::transform::Transform;

    let rigid = Transform::affine([
        [0.0, -1.0, 0.0, 10.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ])
    .expect("finite rows");
    assert!(rigid.is_proper_rigid());
    let curve = CurveId::mint("rhino:object:curve#directrix").expect("valid identity");

    let revolution = AxisRevolutionSurfaceConstruction::try_new(
        curve.clone(),
        Point3::new(1.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("axis");
    let surface = ProceduralSurface::new(
        ProceduralSurfaceId::mint("rhino:object:procedural-surface#rev").expect("valid identity"),
        ProceduralSurfaceDefinition::AxisRevolution(revolution),
        None,
    );
    let placed = place_procedural_surface(&surface, rigid).expect("revolution is placed");
    let ProceduralSurfaceDefinition::AxisRevolution(moved) = placed.definition() else {
        panic!("still an axis revolution");
    };
    let origin = moved.axis_origin().get();
    assert!(
        (origin.x - 10.0).abs() < 1e-12
            && (origin.y - 1.0).abs() < 1e-12
            && (origin.z - 5.0).abs() < 1e-12
    );
    let axis = moved.axis_direction();
    let direction = axis.as_raw();
    assert!(
        direction.x.abs() < 1e-12 && (direction.y - 1.0).abs() < 1e-12 && direction.z.abs() < 1e-12
    );
    assert_eq!(placed.id, surface.id);
}

#[test]
fn rigid_placement_turns_an_extrusion_direction() {
    use super::place_procedural_surface;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
    use cadmpeg_ir::transform::Transform;

    let quarter_turn = Transform::affine([
        [0.0, -1.0, 0.0, 10.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 5.0],
    ])
    .expect("finite rows");
    let construction = ExtrusionSurfaceConstruction::try_new(
        CurveId::mint("rhino:object:curve#directrix").expect("valid identity"),
        None,
        Vector3::new(3.0, 0.0, 4.0),
        Some(Point3::new(1.0, 0.0, 0.0)),
        None,
    )
    .expect("extrusion");
    let surface = ProceduralSurface::new(
        ProceduralSurfaceId::mint("rhino:object:procedural-surface#side").expect("valid identity"),
        ProceduralSurfaceDefinition::Extrusion(construction),
        None,
    );
    let placed = place_procedural_surface(&surface, quarter_turn).expect("extrusion is placed");
    let ProceduralSurfaceDefinition::Extrusion(moved) = placed.definition() else {
        panic!("still an extrusion");
    };
    assert_eq!(moved.direction().get(), Vector3::new(0.0, 3.0, 4.0));
    assert_eq!(
        moved
            .native_position()
            .map(cadmpeg_ir::units::FinitePoint3::get),
        Some(Point3::new(10.0, 1.0, 5.0))
    );
}
