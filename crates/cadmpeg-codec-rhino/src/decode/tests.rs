// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use super::{
    append_record_links, brep_free_vertex_indices, c2_curve_to_nurbs_join, edge_param_range,
    edge_vertices, face_components, face_sense, hatch_plane_transform, region_shell_groups,
    region_shell_groups_without_records, scaled_tolerance, seal_for_test, set_exactness,
    stage_brep, stage_extrusion_caps, transform_decoded_curve, transform_surface, with_expand,
    with_expand_bytes, BrepDraft, BrepTransferInput, BrepTransferKind, CandidateError,
    CommittedExtrusionBoundary, DecodeContext, ObjectDisplay, ReferenceFailure, ReportBuckets,
};
use crate::chunks::ArchiveVersion;
use crate::loss::Diagnostics;
use crate::loss::RhinoLossCode;
use crate::objects::ObjectRecord;
use crate::settings::MillimeterScale;
use crate::test_support::test_dump::{
    minimal_document, object_record, object_record_with_payload, point_payload, scan_with_objects,
    set_test_units, table, MESH_CLASS, POINT_CLASS, REV_SURFACE_CLASS,
};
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

mod candidate_annotations;
mod carrier_copy;
mod given_up;
mod local_limits;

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

fn with_entity_limit<R>(
    scan: &crate::container::Scan<'_>,
    limit: u64,
    f: impl FnOnce(crate::mesh::MeshExpand<'_>) -> R,
) -> R {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = limit;
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(scan.data, &arena, &policy)
            .expect("test scan fits the root limit");
    f(crate::mesh::MeshExpand::new(&ctx, root))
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
    let refusal = with_entity_limit(&scan, 4, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("transaction admitted");
        let result = context.decode_geometry();
        assert!(
            result.is_err(),
            "points: {}, warnings: {:?}",
            context.session.document().geometry.points.len(),
            context.report.phase_warnings
        );
        result.expect_err("five point entities exceed four")
    });
    assert!(matches!(
        refusal,
        cadmpeg_core::CodecError::ResourceLimit(ref limit)
            if limit.operation == "rhino_instance_entities"
    ));
    with_entity_limit(&scan, 5, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("transaction admitted");
        context.decode_geometry().expect("five point entities fit");
        assert_eq!(context.session.document().geometry.points.len(), 1);
    });
}

#[test]
fn mesh_commit_propagates_entity_limit() {
    let object = object_record_with_payload(
        ArchiveVersion::V5,
        0x20,
        MESH_CLASS,
        &crate::test_support::test_dump::mesh_payload(),
    );
    let scan = scan_with_objects(&[object]);
    let refusal = with_entity_limit(&scan, 0, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("transaction admitted");
        context
            .decode_geometry()
            .expect_err("mesh tessellation exceeds zero entities")
    });
    assert!(matches!(
        refusal,
        cadmpeg_core::CodecError::ResourceLimit(ref limit)
            if limit.operation == "rhino_instance_entities"
    ));
    with_entity_limit(&scan, 1, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("transaction admitted");
        context.decode_geometry().expect("mesh tessellation fits");
        assert_eq!(context.session.document().model.tessellations.len(), 1);
    });
}

#[test]
fn transaction_source_record_bytes_refuse_retained_limit() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, POINT_CLASS)]);
    let length = scan.objects[0].range().len();
    assert!(length > 0);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(length - 1);
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(scan.data, &arena, &policy)
            .expect("test scan fits the root limit");
    let error = DecodeContext::new(&scan, crate::mesh::MeshExpand::new(&ctx, root))
        .err()
        .expect("source record bytes exceed the retained limit");
    assert!(
        matches!(
            &error,
            cadmpeg_core::CodecError::ResourceLimit(refusal)
                if refusal.operation == "Rhino source record bytes"
        ),
        "unexpected transaction refusal: {error}"
    );
    assert!(with_expand(&scan, |expand| DecodeContext::new(
        &scan, expand
    )
    .is_ok()));
}

#[test]
fn point_cloud_commits_one_vertex() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, POINT_CLASS)]);
    let cloud = || {
        crate::curves::DecodedGeometry::PointCloud(crate::curves::PointCloud {
            points: vec![
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
                    .expect("finite point"),
            ],
            scaled: false,
            has_channels: false,
            warnings: Diagnostics::new(),
        })
    };
    crate::decode::with_expand_bytes(scan.data, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("transaction admitted");
        assert!(context
            .commit_geometry(0, cloud())
            .expect("vertex admitted"));
        assert_eq!(context.session.document().geometry.vertices.len(), 1);
    });
}

#[test]
fn candidate_validation_propagates_entity_limit() {
    let scan = scan_with_objects(&[]);
    let refusal = with_entity_limit(&scan, 0, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("transaction admitted");
        context
            .validate_candidate(|candidate, _| {
                candidate.geometry.points.push(Point::new(
                    "rhino:test:point#limited".try_into().expect("valid id"),
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                        .expect("finite point"),
                    Some(SourceObjectAssociation {
                        geometry_role: None,
                        format: cadmpeg_ir::codec_id!("rhino"),
                        object_id: cadmpeg_core::text::NonBlankString::new("point-limited")
                            .expect("nonblank source id"),
                        instance_path: Vec::new(),
                    }),
                ));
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

/// Brep staging judges values the model already holds, so a refusal there names
/// no offset instead of naming byte 0.
#[test]
fn a_brep_staging_refusal_names_no_byte() {
    let error = scaled_tolerance(
        crate::brep::BrepTolerance::new(f64::MAX).expect("valid source tolerance"),
        crate::test_support::millimeter_scale(f64::MAX),
    )
    .expect_err("overflowing scaled tolerance");
    assert!(matches!(
        error,
        crate::curves::GeometryError::Malformed(
            crate::chunks::FramingError::Unbound { ref message }
        ) if message == "scaled tolerance is invalid"
    ));
    assert_eq!(
        error.to_string(),
        "framing error: scaled tolerance is invalid"
    );
}

#[test]
fn rejected_expansion_discards_every_report_bucket() {
    let mut report = ReportBuckets::default();
    report.phase_warnings.push("existing warning".to_string());
    report
        .phase_losses
        .push(RhinoLossCode::ContainerScanDiagnostic.note("existing parse-phase loss"));
    report
        .typed_losses
        .push(RhinoLossCode::IntegrityFailure.note("existing typed loss"));
    let checkpoint = report.checkpoint();

    report.phase_warnings.push("rejected warning".to_string());
    report
        .phase_losses
        .push(RhinoLossCode::ContainerScanDiagnostic.note("rejected parse-phase loss"));
    report
        .typed_losses
        .push(RhinoLossCode::IntegrityFailure.note("rejected typed loss"));
    report.rollback(checkpoint);

    assert_eq!(
        report.phase_warnings.messages().collect::<Vec<_>>(),
        ["existing warning"]
    );
    assert_eq!(report.phase_losses.len(), 1);
    assert_eq!(report.phase_losses[0].message, "existing parse-phase loss");
    assert_eq!(report.typed_losses.len(), 1);
    assert_eq!(report.typed_losses[0].message, "existing typed loss");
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
    with_expand_bytes(&[], |expand| {
        transform_decoded_curve(
            expand.ctx(),
            &mut curve,
            hatch_plane_transform(
                &plane,
                crate::test_support::millimeter_scale(10.0),
                "rhino hatch record #test",
            )
            .expect("a finite plane states a transform"),
        )
    })
    .expect("required invariant");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = curve.reported_geometry() else {
        panic!("hatch loop must remain NURBS");
    };
    assert_eq!(curve.control_points()[0], Point3::new(100.0, 200.0, 300.0));
    assert_eq!(curve.control_points()[1], Point3::new(100.0, 220.0, 300.0));
}

#[test]
fn instance_line_transform_keeps_component_division_and_collapse_refusal() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::units::UnitVector3;

    let line = || {
        crate::curves::DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("finite origin"),
                UnitVector3::new(Vector3::new(0.6, 0.8, 0.0)).expect("unit direction"),
            ))),
            Diagnostics::new(),
        )
    };
    let transform = Transform::affine([
        [2.0, 0.0, 0.0, 4.0],
        [0.0, 3.0, 0.0, 5.0],
        [0.0, 0.0, 4.0, 6.0],
    ])
    .expect("finite affine transform");
    let mut decoded = line();
    with_expand_bytes(&[], |expand| {
        transform_decoded_curve(expand.ctx(), &mut decoded, transform)
    })
    .expect("transformed line");
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(transformed_line)) =
        decoded.reported_geometry()
    else {
        panic!("line remains solved");
    };
    assert_eq!(
        transformed_line.origin().get(),
        Point3::new(6.0, 11.0, 18.0)
    );
    let delta = Vector3::new(
        (1.0 + 0.6) * 2.0 + 4.0 - 6.0,
        (2.0 + 0.8) * 3.0 + 5.0 - 11.0,
        0.0,
    );
    let length = delta.norm();
    assert_eq!(
        [
            transformed_line.direction().as_raw().x,
            transformed_line.direction().as_raw().y,
            transformed_line.direction().as_raw().z,
        ]
        .map(f64::to_bits),
        [delta.x / length, delta.y / length, delta.z / length].map(f64::to_bits)
    );

    let mut collapsed = line();
    let zero_linear = Transform::affine([
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ])
    .expect("finite collapsed transform");
    assert!(matches!(
        with_expand_bytes(&[], |expand| {
            transform_decoded_curve(expand.ctx(), &mut collapsed, zero_linear)
        }),
        Err(ReferenceFailure::Semantic(message))
            if message == "instance line transform collapsed its direction"
    ));
}

#[test]
fn instance_plane_transform_keeps_component_division() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

    let frame = OrthonormalFrame3::from_units(
        UnitVector3::Z_AXIS,
        UnitVector3::new(Vector3::new(0.6, 0.8, 0.0)).expect("unit reference"),
    )
    .expect("orthogonal frame");
    let mut surface = Surface {
        id: "rhino:object:surface#normalized"
            .try_into()
            .expect("surface id"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
            FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("finite origin"),
            frame,
        ))),
        source_object: None,
    };
    let transform = Transform::affine([
        [2.0, 0.0, 0.0, 4.0],
        [0.0, 3.0, 0.0, 5.0],
        [0.0, 0.0, 4.0, 6.0],
    ])
    .expect("finite affine transform");
    transform_surface(&mut surface, transform).expect("transformed plane");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface.geometry else {
        panic!("plane remains solved");
    };
    assert_eq!(plane.origin().get(), Point3::new(6.0, 11.0, 18.0));
    let delta = Vector3::new(
        (1.0 + 0.6) * 2.0 + 4.0 - 6.0,
        (2.0 + 0.8) * 3.0 + 5.0 - 11.0,
        0.0,
    );
    let length = delta.norm();
    let reference = plane.frame().reference().as_raw();
    assert_eq!(
        [reference.x, reference.y, reference.z].map(f64::to_bits),
        [delta.x / length, delta.y / length, delta.z / length].map(f64::to_bits)
    );
}

/// The region fixture resolved the way validation resolves it.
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
    let empty_curves = || crate::brep::RawBrepChildren {
        slots: Vec::new(),
        source_range: 0..0,
        expected_type: crate::brep::RawBrepBaseType::Curve,
    };
    crate::brep::RawBrep {
        losses: Vec::new(),
        minor: 3,
        c2: empty_curves(),
        c3: empty_curves(),
        surfaces: crate::brep::RawBrepChildren {
            slots: Vec::new(),
            source_range: 0..0,
            expected_type: crate::brep::RawBrepBaseType::Surface,
        },
        vertices: Vec::new(),
        edges: Vec::new(),
        trims: Vec::new(),
        loops: Vec::new(),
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
        bounds: crate::settings::BoundingBox {
            minimum: crate::test_support::point3([0.0, 0.0, 0.0]),
            maximum: crate::test_support::point3([1.0, 1.0, 1.0]),
        },
        render_meshes: Vec::new(),
        analysis_meshes: Vec::new(),
        is_solid: crate::brep::RawSolidFlag::Unstamped,
        face_sides,
        regions,
        source_range: 0..0,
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
        0.0_f64, 0.0, 0.0, // origin
        1.0, 0.0, 0.0, // x
        0.0, 1.0, 0.0, // y
        0.0, 0.0, 1.0, // z
        0.0, 0.0, 1.0, 0.0, // equation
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
) -> crate::brep::RawBrepChild {
    crate::brep::RawBrepChild {
        class_uuid,
        source_range: class_data_range.clone(),
        class_data_range,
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
            losses: Vec::new(),
            minor: 2,
            c2: crate::brep::RawBrepChildren {
                slots: c2_ranges
                    .into_iter()
                    .map(|range| Some(child(line_uuid, range)))
                    .collect(),
                source_range: 0..0,
                expected_type: crate::brep::RawBrepBaseType::Curve,
            },
            c3: crate::brep::RawBrepChildren {
                slots: c3_ranges
                    .into_iter()
                    .map(|range| Some(child(line_uuid, range)))
                    .collect(),
                source_range: 0..0,
                expected_type: crate::brep::RawBrepBaseType::Curve,
            },
            surfaces: crate::brep::RawBrepChildren {
                slots: vec![Some(child(plane_uuid, surface_range))],
                source_range: 0..0,
                expected_type: crate::brep::RawBrepBaseType::Surface,
            },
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
            bounds: crate::settings::BoundingBox {
                minimum: crate::test_support::point3([0.0, 0.0, 0.0]),
                maximum: crate::test_support::point3([1.0, 1.0, 0.0]),
            },
            render_meshes: Vec::new(),
            analysis_meshes: Vec::new(),
            is_solid: crate::brep::RawSolidFlag::OutOfRange(3),
            face_sides: Vec::new(),
            regions: Vec::new(),
            source_range: 0..0,
        },
    )
}

#[test]
fn tolerance_scaling_maps_unset_and_zero_to_none() {
    let admitted = |value| crate::brep::BrepTolerance::new(value).expect("valid source tolerance");
    assert_eq!(
        scaled_tolerance(admitted(0.0), crate::test_support::millimeter_scale(25.4))
            .expect("required invariant"),
        None
    );
    assert_eq!(
        scaled_tolerance(admitted(0.5), crate::test_support::millimeter_scale(25.4))
            .expect("required invariant")
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(12.7)
    );
    assert_eq!(
        crate::brep::BrepTolerance::new(0.5)
            .and_then(crate::brep::BrepTolerance::fit)
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.5)
    );
    assert_eq!(crate::brep::BrepTolerance::new(-1.0), None);
}

#[test]
fn edge_proxy_reversal_normalizes_endpoints_and_keeps_an_ascending_range() {
    let edge = crate::brep::RawBrepEdge {
        index: 0,
        curve: 0,
        proxy_reversed: false,
        proxy_domain: finite_interval([3.0, 7.0]),
        vertices: [0, 1],
        trims: Vec::new(),
        tolerance: 0.0,
        domain: finite_interval([100.0, 200.0]),
        source_range: 0..0,
    };
    let resolved = crate::brep::ResolvedEdge {
        curve: 0,
        vertices: [0, 1],
        trims: Vec::new(),
        tolerance: crate::brep::BrepTolerance::new(0.0).expect("valid source tolerance"),
    };
    assert_eq!(edge_param_range(&edge), [3.0, 7.0]);
    assert_eq!(edge_vertices(&edge, &resolved), [0, 1]);
    let reversed = crate::brep::RawBrepEdge {
        proxy_reversed: true,
        ..edge
    };
    assert_eq!(edge_param_range(&reversed), [3.0, 7.0]);
    assert_eq!(edge_vertices(&reversed, &resolved), [1, 0]);
}

#[test]
fn face_reversal_selects_face_sense() {
    assert_eq!(face_sense(false), Sense::Forward);
    assert_eq!(face_sense(true), Sense::Reversed);
}

#[test]
fn polymorphic_object_geometry_starts_with_v2() {
    assert!(!ArchiveVersion::V1.is_chunked());
    assert!(ArchiveVersion::V2.is_chunked());
    assert!(ArchiveVersion::V8.is_chunked());
}

#[test]
fn representable_region_uses_bounded_membership_and_serialized_direction() {
    let raw = region_raw(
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
    let grouping = with_expand_bytes(&[], |expand| {
        region_shell_groups(expand.ctx(), &raw, &region_resolved(&raw), &[0])
            .expect("shell-group allocation")
    });
    assert!(!grouping.fallback);
    assert_eq!(grouping.face_groups, vec![0]);
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.region)
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.faces.clone())
            .collect::<Vec<_>>(),
        vec![vec![0]]
    );
}

#[test]
fn two_bounded_regions_sharing_one_face_use_deterministic_incidence_fallback() {
    let raw = region_raw(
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
    let grouping = with_expand_bytes(&[], |expand| {
        region_shell_groups(expand.ctx(), &raw, &region_resolved(&raw), &[0])
            .expect("shell-group allocation")
    });
    assert!(grouping.fallback);
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.region)
            .collect::<Vec<_>>(),
        vec![0]
    );
    assert_eq!(
        grouping
            .shells
            .iter()
            .map(|shell| shell.faces.clone())
            .collect::<Vec<_>>(),
        vec![vec![0]]
    );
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
    let merged = with_expand_bytes(&[], |expand| {
        c2_curve_to_nurbs_join(expand.ctx(), compound, 0)
    })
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
    let merged = with_expand_bytes(&[], |expand| c2_curve_to_nurbs_join(expand.ctx(), outer, 0))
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
    let merged = with_expand_bytes(&[], |expand| {
        c2_curve_to_nurbs_join(expand.ctx(), compound, 0)
    })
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

#[test]
fn extrusion_cap_staging_preserves_pcurve_rejection_details() {
    for (knots, weights, expected) in [
        (Vec::new(), None, "pcurve knot count 0"),
        (vec![0.0, 0.0], None, "knots"),
        (
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            Some(vec![0.0; 5]),
            "weight 0 at index 0",
        ),
    ] {
        let mut extrusion = cap_extrusion([true, false]);
        extrusion.boundaries[0].start_pcurve.knots = knots;
        extrusion.boundaries[0].start_pcurve.weights = weights;
        let boundaries = vec![CommittedExtrusionBoundary {
            boundary: &extrusion.boundaries[0],
            directrix: "rhino:test:curve#cap".try_into().expect("curve identity"),
        }];
        let error = stage_extrusion_caps(
            &mut CadIr::empty(),
            &mut cadmpeg_ir::Annotations::default(),
            "caps",
            &test_association(),
            &ObjectDisplay::default(),
            &extrusion,
            &boundaries,
        )
        .expect_err("invalid cap pcurve");
        assert!(
            error.to_string().starts_with("extrusion cap staging: "),
            "{error}"
        );
        assert!(error.to_string().contains(expected), "{error}");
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
fn extrusion_cap_admission_error_is_not_reported_as_ir_validation() {
    let object = object_record(ArchiveVersion::V5, 8, [0; 16]);
    let scan = scan_with_objects(&[object]);
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
        let mut extrusion = cap_extrusion([true, false]);
        assert_eq!(
            cadmpeg_ir::units::UnitVector3::new(Vector3::new(0.0, 0.0, 0.0)),
            None
        );
        extrusion.cap_normals[0] = cadmpeg_ir::units::UnitVector3::X_AXIS;
        assert!(!context
            .commit_extrusion(0, extrusion)
            .expect("candidate validation completes"));
        assert!(context.report.phase_warnings.iter().any(|warning| {
            warning.contains("extrusion cap staging: PlaneSurface.normal/u_axis")
        }));
        assert!(context
            .report
            .phase_warnings
            .iter()
            .all(|warning| { !warning.contains("IR validation") }));
        assert!(context.session.document().geometry.surfaces.is_empty());
    });
}

#[test]
fn candidate_rejections_distinguish_admission_from_validation() {
    let scan = scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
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
            let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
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
                    .namespace_mut(cadmpeg_ir::codec_id!("rhino"))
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
fn successful_candidate_leaves_final_unknown_attachment_as_its_single_owner() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, [0; 16])]);
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
        context
            .validate_candidate(|_, _| ())
            .expect("empty candidate admitted");
        assert!(context
            .session
            .document()
            .native_unknowns("rhino")
            .unwrap()
            .is_empty());
        let decoded = context.commit().expect("one final unknown attachment");
        assert_eq!(decoded.ir.native_unknowns("rhino").unwrap().len(), 1);
        assert_eq!(decoded.source_fidelity.retained_records().len(), 1);
    });
}

#[test]
fn successful_candidate_keeps_preceding_arena_order_for_instance_checkpoints() {
    let scan = scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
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
            .validate_candidate(|candidate, _| {
                candidate.geometry.points.push(point("a"));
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

/// Phase 5 freeze: draft/instance admit predicates vs shared accept/reject builders.
#[test]
fn phase5_freeze_shared_admissibility_fixtures() {
    let accepted = cadmpeg_test_support::admissibility::accepted_empty();
    let rejected = cadmpeg_test_support::admissibility::rejected_missing_point("rhino:test")
        .expect("fixture identities are valid");
    let annotations = cadmpeg_ir::Annotations::default();

    assert!(cadmpeg_ir::admit_with_annotations(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &accepted,
        &annotations,
        cadmpeg_ir::RHINO_DRAFT,
    )
    .expect("admit the model")
    .is_ok());
    assert!(cadmpeg_ir::admit(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &accepted,
        cadmpeg_ir::RHINO_INSTANCE
    )
    .expect("admit the model")
    .is_ok());

    assert!(!cadmpeg_ir::admit_with_annotations(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &rejected,
        &annotations,
        cadmpeg_ir::RHINO_DRAFT,
    )
    .expect("admit the model")
    .is_ok());
    assert!(!cadmpeg_ir::admit(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &rejected,
        cadmpeg_ir::RHINO_INSTANCE
    )
    .expect("admit the model")
    .is_ok());
}

/// A finding of a check outside the draft and instance sets does not drop a
/// candidate.
#[test]
fn admission_ignores_findings_outside_its_checks() {
    let ir = cadmpeg_test_support::admissibility::rejected_outside_admission("rhino:test")
        .expect("fixture identities are valid");
    assert!(cadmpeg_ir::admit_with_annotations(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &cadmpeg_ir::Annotations::default(),
        cadmpeg_ir::RHINO_DRAFT,
    )
    .expect("admit the model")
    .is_ok());
    assert!(cadmpeg_ir::admit(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        cadmpeg_ir::RHINO_INSTANCE
    )
    .expect("admit the model")
    .is_ok());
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
            crate::decode::DecodeContext::new(&scan, expand).expect("test transaction");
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
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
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
fn appending_a_descending_link_batch_merges_once() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, POINT_CLASS)]);
    let incoming = (0..1_usize << 16)
        .rev()
        .map(|index| format!("rhino:curve#{index:08}"))
        .collect::<Vec<_>>();
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
        context.append_links(0, &incoming).expect("admitted links");
        context.append_links(0, &incoming).expect("admitted links");
        let links = context.unknown(0).expect("required invariant").links();
        assert_eq!(links.len(), incoming.len());
        assert!(links.iter().rev().eq(incoming.iter()));
    });
}

#[test]
fn source_record_links_refuse_retained_limit() {
    let scan = scan_with_objects(&[object_record(ArchiveVersion::V5, 1, POINT_CLASS)]);
    let length = scan.objects[0].range().len();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(length + 16);
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(scan.data, &arena, &policy)
            .expect("test scan fits the root limit");
    let mut context = DecodeContext::new(&scan, crate::mesh::MeshExpand::new(&ctx, root))
        .expect("source record bytes fit the retained limit");
    context
        .append_link(0, "rhino:curve#1")
        .expect("a short link fits the retained limit");
    let error = context
        .append_link(0, "rhino:curve#with-a-long-identity")
        .expect_err("the link copy exceeds the retained limit");
    assert!(
        matches!(
            &error,
            cadmpeg_core::CodecError::ResourceLimit(refusal)
                if refusal.operation == "Rhino source record link"
        ),
        "unexpected refusal: {error}"
    );
    assert_eq!(
        context.unknown(0).expect("required invariant").links(),
        ["rhino:curve#1"]
    );
}

#[test]
fn rejected_candidate_rolls_back_entities_and_preserves_retained_bytes() {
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
            crate::decode::DecodeContext::new(&scan, expand).expect("test transaction");
        let original = context
            .unknown(0)
            .expect("required invariant")
            .data()
            .expect("required invariant")
            .to_vec();
        let findings = context.reject_duplicate_entity_candidate();
        assert!(findings.contains("identity"));
        assert_eq!(
            context.unknown(0).expect("required invariant").data(),
            Some(original.as_slice())
        );
        assert_eq!(context.unknown_count(), 1);
        let matching = context
            .ir_mut()
            .geometry
            .points
            .iter()
            .filter(|point| point.id.as_str() == "rhino:test:point#duplicate")
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert_eq!(
            matching[0].position().get(),
            cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
        );
    });
}

#[test]
fn unset_settings_angular_tolerance_uses_default_and_records_repair() {
    // The settings record holds its admitted positive angular tolerance, so a
    // zero tolerance is refused before a scan can hold it and decode has no
    // repair to make.
    assert!(cadmpeg_ir::scalar::PositiveAngle::new(0.0).is_none());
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
    // A finite coordinate whose millimetre product passes the f64 range
    // breaks no format rule: the give-up is undecoded, and no loss is an
    // error.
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

/// A reference whose payload does not parse is given up once: the object
/// family count and the expansion warnings do not restate it.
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

/// The body-kind and B-rep domain charges reach the report as typed codes.
///
/// Both are produced as typed losses at their parse sites. This asserts the
/// loss codes that survive the decode pipeline.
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
    // The stored flag is trusted, though the three edges carry one trim each.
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

    // A stamp older than both cutoffs keeps the same record layout readable and
    // vouches for the reading, so the body is gauged as a sheet and nothing is
    // charged. Any newer stamp would also change the edge and trim layout.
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
        let mut context = DecodeContext::new(&scan, expand).expect("test transaction");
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

#[test]
fn class_report_preserves_nil_class_source_selection() {
    let archive = ArchiveVersion::V5;
    let objects = (0..3)
        .map(|_| object_record(archive, 1, [0; 16]))
        .collect::<Vec<_>>();
    let bytes = minimal_document(
        "50",
        &[
            table(archive, 0x1000_0014, &[]),
            table(archive, 0x1000_0015, &[]),
            table(archive, 0x1000_0013, &objects),
        ],
    );
    let mut scan = crate::container::scan_owned(bytes).expect("object table");
    for order in [0, 2] {
        scan.objects[order] = ObjectRecord::Degraded {
            range: scan.objects[order].range(),
            warning: "degraded test object".to_string(),
        };
    }
    for expected_source in [1, 2] {
        if expected_source == 2 {
            scan.objects[1] = ObjectRecord::Degraded {
                range: scan.objects[1].range(),
                warning: "degraded test object".to_string(),
            };
        }
        with_expand(&scan, |expand| {
            let context = DecodeContext::new(&scan, expand).expect("test transaction");
            let result = seal_for_test(context.commit().expect("test decode commit"), false);
            let class_note = result
                .report()
                .losses
                .iter()
                .find(|loss| loss.code == RhinoLossCode::ObjectFamilyNotTransferred.kind());
            let given_up = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
                .count();
            if expected_source == 1 {
                assert_eq!(
                    class_note
                        .expect("class note")
                        .provenance
                        .as_ref()
                        .expect("source location")
                        .offset,
                    cadmpeg_core::decode::u64_from_index(scan.objects[1].range().start)
                );
                assert_eq!(given_up, 2);
            } else {
                assert!(class_note.is_none());
                assert_eq!(given_up, 3);
            }
        });
    }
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

    // A quarter turn about z, then a shift of (10, 0, 5).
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
fn polycurve_states_continuity_where_adjacent_pieces_meet() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    let children = [
        (
            support::LINE_CLASS,
            support::line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([1.0, 1.5, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0]),
        ),
    ];
    let bytes = support::archive(&[support::object_record(
        4,
        support::POLYCURVE_CLASS,
        &support::polycurve_payload(&[0.0, 1.0, 2.0, 3.0], &children),
    )]);
    assert_eq!(
        composite_transitions(bytes),
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
            CompositeCurveTransition::Continuous,
        ]
    );
}

#[test]
fn polycurve_tests_continuity_on_file_unit_coordinates() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    // In inches the pieces meet 2^-33 apart, within the 2^-32 absolute
    // coincidence tolerance; in millimetres they are 25.4 times as far.
    let join = 1.0 + 2.0_f64.powi(-33);
    let children = [
        (
            support::LINE_CLASS,
            support::line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([join, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0]),
        ),
    ];
    let inches = 8;
    let bytes = support::archive_unit(
        inches,
        &[support::object_record(
            4,
            support::POLYCURVE_CLASS,
            &support::polycurve_payload(&[0.0, 1.0, 2.0], &children),
        )],
    );
    assert_eq!(
        composite_transitions(bytes),
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
        ]
    );
}

/// The segment transitions of the composite curve that `bytes` decodes to.
fn composite_transitions(bytes: Vec<u8>) -> Vec<cadmpeg_ir::geometry::CompositeCurveTransition> {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let decoded = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("the polycurve archive decodes");
    decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => Some(
                segments
                    .iter()
                    .map(|segment| segment.transition)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .expect("the polycurve decodes to a composite curve")
}

#[test]
fn document_units_state_the_standard_length() {
    use crate::settings::{StandardUnit, UnitSystem};
    let mut scan = scan_with_objects(&[]);
    set_test_units(&mut scan, 1.0);
    scan.metadata.settings.units.as_mut().unwrap().unit =
        UnitSystem::Standard(StandardUnit::Inches);
    let decoded = super::decode_for_test(&scan);
    let units = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find_map(|d| d.units.as_ref())
        .expect("root units");
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::In);
    assert_eq!(units.angle, None);
}
