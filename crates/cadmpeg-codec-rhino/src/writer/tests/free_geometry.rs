// SPDX-License-Identifier: Apache-2.0

use crate::writer::canonicalize_native_curve_knots;
use crate::writer::check_knot_roundtrip;
use crate::writer::CHANNEL_COLOR;
use crate::writer::CHANNEL_CURVATURE;
use crate::writer::CHANNEL_SURFACE_PARAMETERS;
use crate::writer::CHANNEL_UV;
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::EncodeInput;
use std::io::Cursor;

use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::Point;
use sha2::{Digest, Sha256};

use super::write_and_decode;
use crate::layout::file_header;
use crate::{RhinoArchiveVersion, RhinoCodec};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

#[test]
fn source_less_points_round_trip_across_target_versions() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("rhino:test:point#a").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.25, -2.5, 3.75))
            .expect("a finite position is a point"),
        None,
    ));

    for (version, value) in [
        (RhinoArchiveVersion::V5, "50"),
        (RhinoArchiveVersion::V6, "60"),
        (RhinoArchiveVersion::V7, "70"),
        (RhinoArchiveVersion::V8, "80"),
    ] {
        let mut bytes = Vec::new();
        RhinoCodec
            .plan(
                EncodeInput::new(&ir, None)
                    .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
            )
            .and_then(|plan| plan.write_to(&mut bytes))
            .expect("required invariant");
        assert_eq!(
            std::str::from_utf8(&bytes[file_header::ARCHIVE_VERSION..file_header::LEN])
                .expect("required invariant")
                .trim(),
            value
        );
        let decoded = RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("required invariant");
        assert_eq!(decoded.ir().geometry.points.len(), 1);
        assert_eq!(
            decoded.ir().geometry.points[0].position().get(),
            Point3::new(1.25, -2.5, 3.75)
        );
    }
}

#[test]
fn coarse_absolute_tolerance_writes_valid_independent_relative_tolerance() {
    let mut ir = CadIr::empty();
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(2.0).expect("positive finite tolerance");
    ir.geometry.points.push(Point::new(
        PointId::mint("rhino:test:point#coarse-tolerance").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
            .expect("a finite position is a point"),
        None,
    ));

    let mut bytes = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("coarse absolute tolerance is writable");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("generated settings record remains valid");

    assert_eq!(decoded.ir().tolerances.linear.get(), 2.0);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("relative tolerance")));
}

#[test]
fn angular_tolerance_just_above_pi_is_written_as_the_default() {
    let mut ir = CadIr::empty();
    ir.tolerances.angular = cadmpeg_ir::scalar::PositiveAngle::new(std::f64::consts::PI.next_up())
        .expect("positive finite tolerance");
    let (decoded, losses) = super::written(&ir);
    assert!(
        (decoded.tolerances.angular.get() - std::f64::consts::PI / 180.0).abs() < 1e-15,
        "{:?}",
        decoded.tolerances.angular
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("rhino/writer.value-omitted")
                && loss.contains("document angular tolerance")),
        "{losses:?}"
    );
}

#[test]
fn free_curve_without_a_3dm_form_is_omitted_and_named() {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: cadmpeg_ir::ids::CurveId::mint("rhino:test:curve#a").expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0))
                .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.points.push(Point::new(
        PointId::mint("rhino:test:point#kept").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
            .expect("a finite position is a point"),
        None,
    ));
    let (decoded, losses) = super::written(&ir);
    assert!(decoded.geometry.curves.is_empty());
    assert_eq!(decoded.geometry.points.len(), 1);
    assert!(
        losses.iter().any(|loss| loss.starts_with(
            &crate::loss::RhinoLossCode::WriterRecordOmitted
                .kind()
                .to_string()
        ) && loss.contains("rhino:test:curve#a")),
        "{losses:?}"
    );
}

#[test]
fn source_less_circle_round_trips_with_its_frame() {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: cadmpeg_ir::ids::CurveId::mint("rhino:test:curve#circle").expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(1.0, 2.0, 3.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                4.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let mut bytes = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("required invariant");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("required invariant");
    assert_eq!(decoded.ir().geometry.curves.len(), 1);
    assert_eq!(
        decoded.ir().geometry.curves[0].geometry,
        ir.geometry.curves[0].geometry
    );
    let digest = Sha256::digest(b"rhino:test:curve#circle");
    let expected =
        crate::wire::Uuid::from_wire(digest[..16].try_into().expect("required invariant"))
            .to_string();
    assert_eq!(
        decoded.ir().geometry.curves[0]
            .source_object
            .as_ref()
            .expect("generated object identity")
            .object_id
            .as_str(),
        expected
    );
}

#[test]
fn rational_nurbs_curve_round_trips_homogeneous_poles() {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: cadmpeg_ir::ids::CurveId::mint("rhino:test:curve#nurbs").expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 2.0, 0.0),
                    Point3::new(3.0, 0.0, 0.0),
                ],
                Some(vec![1.0, 0.5, 1.0]),
                false,
            )
            .expect("valid rational curve"),
        )),
        source_object: None,
    });
    let mut bytes = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("required invariant");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("required invariant");
    assert_eq!(
        decoded.ir().geometry.curves[0].geometry,
        ir.geometry.curves[0].geometry
    );
}

#[test]
fn reversed_unclamped_nurbs_knots_are_native_canonical() {
    let mut curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        2,
        vec![-3.0, 0.0, 1.0, 5.0, 8.0, 9.0, 10.0, 11.0, 14.0],
        (0..6)
            .map(|index| Point3::new(f64::from(index), 0.0, 0.0))
            .collect(),
        None,
        false,
    )
    .expect("valid unclamped curve");
    canonicalize_native_curve_knots(&mut curve, "reversed")
        .expect("reflected stored knots reconstruct");

    assert_eq!(
        curve.knots().as_slice(),
        [-1.0, 0.0, 1.0, 5.0, 8.0, 9.0, 10.0, 11.0, 12.0]
    );
    check_knot_roundtrip("reversed", "curve", curve.knots(), 3, 6)
        .expect("canonicalized knots serialize without another change");
}

#[test]
fn free_plane_and_rational_nurbs_surface_round_trip() {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("rhino:test:surface#plane").expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    });
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        id: cadmpeg_ir::ids::SurfaceId::mint("rhino:test:surface#nurbs").expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
            cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    1,
                    vec![2.0, 2.0, 5.0, 5.0],
                    false,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 2.0, 0.0)],
                        vec![Point3::new(3.0, 0.0, 1.0), Point3::new(3.0, 2.0, 1.0)],
                    ],
                    Some(vec![1.0, 0.75, 0.5, 1.0])
                        .map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
                ),
                false,
            )
            .expect("valid rational surface"),
        )),
        source_object: None,
    });
    ir.finalize();
    let expected = ir
        .geometry
        .surfaces
        .iter()
        .map(|s| s.geometry.clone())
        .collect::<Vec<_>>();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        let actual = decoded
            .ir()
            .geometry
            .surfaces
            .iter()
            .map(|s| s.geometry.clone())
            .collect::<Vec<_>>();
        assert_eq!(actual.len(), expected.len());
        for geometry in &expected {
            assert!(actual.contains(geometry), "missing surface: {geometry:?}");
        }
    }
}

#[test]
fn standalone_mesh_round_trips_across_archive_versions() {
    let mut ir = CadIr::empty();
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint("cadir:model:tessellation#mesh")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::from_list_lanes(
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(2.0, 0.0, 0.0),
                    Point3::new(0.0, 3.0, 0.0),
                ],
                vec![[0, 1, 2]],
                Some(vec![cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0); 3]),
            )
            .expect("normals cover the mesh"),
            Vec::new(),
        )
        .expect("valid tessellation"),
    );
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .all(|loss| !loss.message.contains("CRC mismatch")),
            "{version:?}: {:?}",
            decoded.report().losses
        );
        assert_eq!(decoded.ir().model.tessellations.len(), 1);
        let actual = &decoded.ir().model.tessellations[0];
        assert_eq!(actual.vertices(), ir.model.tessellations[0].vertices());
        assert_eq!(actual.triangles(), ir.model.tessellations[0].triangles());
        assert_eq!(
            actual.vertex_normals(),
            ir.model.tessellations[0].vertex_normals()
        );
    }

    ir.model.tessellations[0] = ir.model.tessellations[0]
        .clone()
        .with_triangle_groups(vec![
            cadmpeg_ir::tessellation::TessellationTriangleGroup::new(
                Some("synthetic:test:group#0".into()),
                vec![0],
            ),
        ])
        .expect("valid triangle group partition")
        .with_texture_coordinates(vec![cadmpeg_ir::tessellation::TextureCoordinates {
            name: cadmpeg_core::text::NonBlankString::new("st").expect("a name"),
            addressing: cadmpeg_ir::tessellation::TextureCoordinateAddressing::Vertex,
            values: vec![
                cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    0.0, 0.5
                ))
                .expect("finite coordinates");
                3
            ],
        }])
        .expect("one coordinate pair per vertex");
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.model.tessellations.len(), 1);
    assert_eq!(
        decoded.model.tessellations[0].triangles(),
        ir.model.tessellations[0].triangles()
    );
    assert!(
        losses.iter().any(|loss| loss.starts_with(
            &crate::loss::RhinoLossCode::WriterMeshDataOmitted
                .kind()
                .to_string()
        ) && loss.contains("its triangle groups, texture coordinates,")),
        "{losses:?}"
    );
}

/// The mesh check refuses a triangle whose first vertex is at `x` on the x
/// axis as not implemented.
#[track_caller]
fn assert_mesh_x_is_a_writer_limit(x: f64) {
    let mesh = Tessellation::new(
        cadmpeg_ir::tessellation::TessellationId::mint("cadir:model:tessellation#wide-coordinates")
            .expect("valid identity"),
        cadmpeg_ir::tessellation::TessellationMesh::List {
            vertices: vec![
                Point3::new(x, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(0.0, 0.0, 1.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .expect("finite coordinates are admitted by the IR");

    let error = super::super::check_mesh(&mesh)
        .err()
        .expect("Rhino mesh coordinates use finite 32-bit floats");
    assert!(matches!(error, cadmpeg_core::CodecError::NotImplemented(_)));
}

#[test]
fn admitted_mesh_values_outside_rhino_float_range_are_a_writer_limit() {
    assert_mesh_x_is_a_writer_limit(f64::MAX);
}

#[test]
fn mesh_precision_is_target_specific_and_reported() {
    let mut ir = CadIr::empty();
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint("cadir:model:tessellation#precision")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.1, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("valid tessellation"),
    );
    let mut v5 = Vec::new();
    let v5_report = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V5.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut v5))
        .expect("required invariant");
    assert!(v5_report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::RhinoLossCode::MeshVertexPrecisionReduced.kind()));
    assert!(v5_report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::RhinoLossCode::WriterUnresolvedMesh.kind()));
    let decoded_v5 = RhinoCodec
        .decode(&mut Cursor::new(v5), &DecodeOptions::default())
        .expect("required invariant");
    assert_ne!(decoded_v5.ir().model.tessellations[0].vertices()[0].x, 0.1);
    let mut v8 = Vec::new();
    let v8_report = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut v8))
        .expect("required invariant");
    assert!(v8_report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::RhinoLossCode::WriterUnresolvedMesh.kind()));
    assert!(!v8_report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::RhinoLossCode::MeshVertexPrecisionReduced.kind()));
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(v8), &DecodeOptions::default())
        .expect("required invariant");
    assert_eq!(decoded.ir().model.tessellations[0].vertices()[0].x, 0.1);
}

#[test]
fn mesh_auxiliary_channels_round_trip_by_kind() {
    let mut ir = CadIr::empty();
    let vertices = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ];
    let channels = [
        (CHANNEL_UV, 8_u32, vec![0_u8; 24]),
        (CHANNEL_COLOR, 4, vec![0x7f; 12]),
        (CHANNEL_SURFACE_PARAMETERS, 16, vec![0x11; 48]),
        (CHANNEL_CURVATURE, 16, vec![0x22; 48]),
    ]
    .into_iter()
    .map(|(kind, item_size, data)| {
        cadmpeg_ir::tessellation::TessellationChannel::new(
            cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
            item_size,
            kind.to_owned().try_into().expect("valid channel kind"),
            None,
            data,
        )
        .expect("valid channel")
    })
    .collect::<Vec<_>>();
    ir.model.tessellations.push(
        cadmpeg_ir::tessellation::Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint("cadir:model:tessellation#channels")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices,
                triangles: vec![[0, 1, 2]],
            },
            channels.clone(),
        )
        .expect("valid tessellation"),
    );
    let mut bytes = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("required invariant");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("required invariant");
    let actual = decoded.ir().model.tessellations[0].channels();
    for expected in channels {
        assert_eq!(
            actual
                .iter()
                .find(|channel| channel.kind() == expected.kind()),
            Some(&expected)
        );
    }
}

#[test]
fn mesh_channel_bytes_cannot_impersonate_nested_chunk_framing() {
    let mut ir = CadIr::empty();
    let mut uv_data = vec![0_u8; 24];
    uv_data[..4].copy_from_slice(&0x4000_8000_u32.to_le_bytes());
    uv_data[4..12].copy_from_slice(&160_i64.to_le_bytes());
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::tessellation::TessellationId::mint(
                "cadir:model:tessellation#chunk-like-channel",
            )
            .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            vec![cadmpeg_ir::tessellation::TessellationChannel::new(
                cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
                8,
                cadmpeg_ir::codec_name!("rhino:uv"),
                None,
                uv_data.clone(),
            )
            .expect("valid channel")],
        )
        .expect("valid tessellation"),
    );

    let mut bytes = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("channel bytes are opaque to chunk framing");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("generated mesh remains decodable");
    assert_eq!(
        decoded.ir().model.tessellations[0].channels()[0].data(),
        uv_data
    );
}

/// A hidden body with a name and a color that holds two points and no more.
fn point_cloud_body(kind: cadmpeg_ir::topology::BodyKind) -> CadIr {
    let mut ir = CadIr::empty();
    let body_id: cadmpeg_ir::ids::BodyId =
        "cadir:model:body#cloud".try_into().expect("valid identity");
    let region_id: cadmpeg_ir::ids::RegionId = "cadir:model:region#cloud"
        .try_into()
        .expect("valid identity");
    let shell_id: cadmpeg_ir::ids::ShellId = "cadir:model:shell#cloud"
        .try_into()
        .expect("valid identity");
    let vertex_ids = [
        cadmpeg_ir::ids::VertexId::mint("cadir:model:vertex#cloud.0").expect("identity grammar"),
        cadmpeg_ir::ids::VertexId::mint("cadir:model:vertex#cloud.1").expect("identity grammar"),
    ];
    let point_ids = [
        cadmpeg_ir::ids::PointId::mint("cadir:model:point#cloud.0").expect("identity grammar"),
        cadmpeg_ir::ids::PointId::mint("cadir:model:point#cloud.1").expect("identity grammar"),
    ];
    ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
        id: body_id.clone(),
        kind,
        transform: None,
        name: Some("survey points".into()),
        color: Some(
            cadmpeg_ir::topology::Color::new(1.0, 0.0, 128.0 / 255.0, 1.0).expect("valid color"),
        ),
        visible: Some(false),
        unstated: None,
    });
    ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
        region_id.clone(),
        body_id,
        vec![shell_id.clone()],
    ));
    ir.geometry
        .shells
        .push(cadmpeg_ir::topology::Shell::with_members(
            shell_id,
            region_id,
            Vec::new(),
            vertex_ids.to_vec(),
        ));
    for (index, (vertex, point)) in vertex_ids.into_iter().zip(point_ids).enumerate() {
        ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
            id: vertex,
            point: point.clone(),
            tolerance: None,
        });
        ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
            point,
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(
                cadmpeg_core::convert::f64_from_index(index)
                    .expect("fixture index is exactly representable"),
                cadmpeg_core::convert::f64_from_index(index)
                    .expect("fixture index is exactly representable")
                    + 2.0,
                3.0,
            ))
            .expect("a finite position is a point"),
            None,
        ));
    }
    ir
}

#[test]
fn a_body_of_points_is_written_as_one_point_cloud() {
    for kind in [
        cadmpeg_ir::topology::BodyKind::General,
        cadmpeg_ir::topology::BodyKind::Wire,
    ] {
        let ir = point_cloud_body(kind);
        let (decoded, losses) = super::written(&ir);
        assert!(losses.is_empty(), "{kind:?}: {losses:?}");
        let [body] = decoded.geometry.bodies.as_slice() else {
            panic!("{kind:?}: one body is written");
        };
        assert_eq!(body.kind, cadmpeg_ir::topology::BodyKind::Wire);
        assert_eq!(body.name.as_deref(), Some("survey points"));
        assert_eq!(body.color, ir.geometry.bodies[0].color);
        assert_eq!(body.visible, Some(false));
        assert_eq!(decoded.geometry.vertices.len(), 2);
        assert_eq!(decoded.geometry.points.len(), 2);
    }
}

/// The writer writes no layer, so the flag of the object states what a hidden
/// layer hides.
#[test]
fn the_object_of_a_body_on_a_hidden_layer_is_written_hidden() {
    let mut ir = point_cloud_body(cadmpeg_ir::topology::BodyKind::Wire);
    ir.geometry.bodies[0].visible = Some(true);
    let body = ir.geometry.bodies[0].id.clone();
    ir.model
        .presentation_layers
        .push(cadmpeg_ir::presentation::PresentationLayer {
            id: cadmpeg_ir::ids::LayerId::mint("cadir:model:layer#off").expect("identity grammar"),
            name: "off".to_owned(),
            parent: None,
            description: None,
            visible: Some(false),
            items: [cadmpeg_ir::presentation::PresentationItem::Body { body }.into()].into(),
            native_ref: None,
        });
    let (decoded, _) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies[0].visible, Some(false));
}

#[test]
fn a_point_with_an_appearance_of_its_own_is_written_as_its_own_object() {
    let mut ir = point_cloud_body(cadmpeg_ir::topology::BodyKind::Wire);
    let red = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("valid color");
    let appearance = cadmpeg_ir::ids::AppearanceId::mint("cadir:model:appearance#red")
        .expect("identity grammar");
    ir.model
        .appearances
        .push(cadmpeg_ir::appearance::Appearance {
            id: appearance.clone(),
            name: Some("Red".to_owned()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(red),
            properties: std::collections::BTreeMap::new(),
            textures: Vec::new(),
        });
    ir.model
        .appearance_bindings
        .push(cadmpeg_ir::appearance::AppearanceBinding {
            id: cadmpeg_ir::ids::AppearanceBindingId::mint("cadir:model:appearance-binding#point")
                .expect("identity grammar"),
            target: cadmpeg_ir::references::InstanceTarget {
                entity: cadmpeg_ir::appearance::AppearanceTarget::Point(
                    ir.geometry.points[0].id.clone(),
                ),
                path: None,
                state: None,
            },
            appearance,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: std::collections::BTreeMap::new(),
            native_ref: None,
        });
    let (decoded, losses) = super::written(&ir);
    let colors = decoded
        .geometry
        .bodies
        .iter()
        .map(|body| body.color)
        .collect::<Vec<_>>();
    let of_the_default_layer =
        cadmpeg_ir::topology::Color::new(0.0, 0.0, 0.0, 1.0).expect("valid color");
    assert_eq!(
        colors,
        [Some(red), Some(of_the_default_layer)],
        "{losses:?}"
    );
}

#[test]
fn supported_decoded_geometry_can_be_edited_and_rewritten() {
    let mut source = CadIr::empty();
    source.geometry.points.push(Point::new(
        PointId::mint("cadir:model:point#retained").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
            .expect("a finite position is a point"),
        None,
    ));
    let mut bytes = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(&source, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("required invariant");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("required invariant");
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(decoded.ir().native.namespace_any("rhino").is_some());
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(4.0, 5.0, 6.0))
            .expect("a finite position is a point"),
    );

    let mut output = Vec::new();
    RhinoCodec
        .plan(
            EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .and_then(|plan| plan.write_to(&mut output))
        .expect("required invariant");
    let rewritten = RhinoCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("required invariant");
    assert_eq!(
        rewritten.ir().geometry.points[0].position().get(),
        Point3::new(4.0, 5.0, 6.0)
    );
}

#[test]
fn unsupported_retained_native_records_are_omitted_and_named() {
    let mut decoded = super::decoded_point("cadir:model:point#retained");
    decoded
        .ir_mut()
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("rhino"))
        .arenas_mut()
        .entry(cadmpeg_core::nonblank_literal!("materials"))
        .or_default()
        .push(
            cadmpeg_ir::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new("rhino:presentation:material#unsupported")
                    .expect("valid identity"),
                serde_json::Map::new(),
            )
            .expect("valid native identity"),
        );

    super::assert_record_omitted(&decoded, "rhino:presentation:material#unsupported");
}

#[test]
fn noncanonical_nurbs_periodicity_is_written_as_the_stored_knots_state() {
    let ir = super::single_quadratic_curve(
        "cadir:model:curve#periodic",
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        true,
        "valid periodic fixture",
    );

    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.curves.len(), 1);
    let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(written)) =
        &decoded.geometry.curves[0].geometry
    else {
        panic!("the curve reads back as NURBS");
    };
    assert!(!written.periodic());
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("rhino/writer.value-omitted")
                && loss.contains("cadir:model:curve#periodic")),
        "{losses:?}"
    );
}

#[test]
fn mesh_coordinate_above_f32_max_refuses_round_down() {
    assert_mesh_x_is_a_writer_limit(f64::from(f32::MAX).next_up());
}

#[test]
fn mesh_coordinate_below_negative_f32_max_refuses_round_up() {
    assert_mesh_x_is_a_writer_limit((-f64::from(f32::MAX)).next_down());
}

#[test]
fn standalone_support_points_and_curves_are_withheld_with_counted_export_loss() {
    use cadmpeg_ir::{
        geometry::{analytic::LineCurve, Curve, CurveGeometry},
        SourceGeometryRole, SourceObjectAssociation,
    };
    let support = SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("iges"),
        object_id: cadmpeg_core::nonblank_literal!("D1"),
        geometry_role: Some(SourceGeometryRole::Support),
        instance_path: Vec::new(),
    };
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        "test:model:point#independent"
            .try_into()
            .expect("synthetic support fixture is admitted"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
            .expect("synthetic support fixture is admitted"),
        None,
    ));
    ir.geometry.points.push(Point::new(
        "test:model:point#support"
            .try_into()
            .expect("synthetic support fixture is admitted"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(4.0, 5.0, 6.0))
            .expect("synthetic support fixture is admitted"),
        Some(support.clone()),
    ));
    ir.geometry.curves.push(Curve {
        id: "test:model:curve#support"
            .try_into()
            .expect("synthetic support fixture is admitted"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                .expect("synthetic support fixture is admitted"),
            cadmpeg_ir::units::UnitVector3::X_AXIS,
        ))),
        parameter_range: None,
        source_object: Some(support),
    });
    let plan = RhinoCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("synthetic support fixture is admitted");
    let loss = plan
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == crate::loss::RhinoLossCode::WriterSupportGeometryWithheld.kind())
        .expect("synthetic support fixture is admitted");
    assert!(loss
        .message
        .starts_with("1 support point record(s), 1 support curve record(s) and 0 support surface"));
    let mut output = Vec::new();
    plan.write_to(&mut output)
        .expect("synthetic support fixture is admitted");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("synthetic support fixture is admitted");
    assert_eq!(decoded.ir().geometry.points.len(), 1);
    assert_eq!(
        decoded.ir().geometry.points[0].position().get(),
        Point3::new(1.0, 2.0, 3.0)
    );
    assert!(decoded.ir().geometry.curves.is_empty());
}

#[test]
fn free_curve_decodes_with_its_layer_and_display_and_rewrites() {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: cadmpeg_ir::ids::CurveId::mint("rhino:test:curve#circle").expect("identity grammar"),
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let write = |ir: &CadIr| {
        let mut bytes = Vec::new();
        RhinoCodec
            .plan(
                EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(
                    RhinoArchiveVersion::V8.descriptor().id.as_str(),
                )),
            )
            .and_then(|plan| plan.write_to(&mut bytes))
            .map(|report| (bytes, report.losses))
    };
    let decoded = RhinoCodec
        .decode(
            &mut Cursor::new(write(&ir).expect("a free curve is writable").0),
            &DecodeOptions::default(),
        )
        .expect("required invariant");
    let decoded = decoded.ir();
    let curve = decoded.geometry.curves[0].id.clone();

    let [layer] = decoded.model.presentation_layers.as_slice() else {
        panic!("{:#?}", decoded.model.presentation_layers);
    };
    assert_eq!(
        layer
            .items
            .iter()
            .map(|item| item.entity.clone())
            .collect::<Vec<_>>(),
        [cadmpeg_ir::presentation::PresentationItem::Curve {
            curve: curve.clone()
        }]
    );
    assert!(layer.native_ref.is_some());

    let [binding] = decoded.model.appearance_bindings.as_slice() else {
        panic!("{:#?}", decoded.model.appearance_bindings);
    };
    assert_eq!(
        binding.target.entity,
        cadmpeg_ir::appearance::AppearanceTarget::Curve(curve)
    );
    assert_eq!(binding.visible, Some(true));
    assert!(decoded
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id == binding.appearance && appearance.base_color.is_some()));

    let (_, losses) = write(decoded).expect("the writer omits layers it cannot write");
    assert!(
        losses
            .iter()
            .any(|loss| loss.message.contains("model arena `presentation_layers`")),
        "{losses:#?}"
    );
    for arena in ["appearance_bindings", "appearances"] {
        assert!(
            !losses
                .iter()
                .any(|loss| loss.message.contains(&format!("model arena `{arena}`"))),
            "{arena}: {losses:#?}"
        );
    }
}

/// A document of free lines joined by one composite curve over `range`:
/// each line is `(key, origin, direction, domain)`.
fn free_composite_of_lines(
    lines: &[(&str, Point3, cadmpeg_ir::math::Vector3, [f64; 2])],
    range: [f64; 2],
) -> CadIr {
    use cadmpeg_ir::geometry::{
        CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, Curve,
        CurveGeometry,
    };
    use cadmpeg_ir::ids::CurveId;

    let curves = lines
        .iter()
        .map(|(key, origin, direction, domain)| Curve {
            parameter_range: cadmpeg_ir::topology::IncreasingParameterInterval::new(*domain),
            id: CurveId::mint(format!("rhino:test:curve#{key}")).expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(*origin, *direction)
                    .expect("a line"),
            )),
            source_object: None,
        })
        .collect::<Vec<_>>();
    let segments = curves
        .iter()
        .map(|curve| CompositeCurveSegment {
            curve: curve.id.clone(),
            same_sense: true,
            transition: CompositeCurveTransition::Discontinuous,
        })
        .collect::<Vec<_>>();
    let joined = Curve {
        parameter_range: cadmpeg_ir::topology::IncreasingParameterInterval::new(range),
        id: CurveId::mint("rhino:test:curve#joined").expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments: CompositeCurveSegments::try_from(segments).expect("segments"),
            self_intersect: None,
        }),
        source_object: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry.curves.extend(curves);
    ir.geometry.curves.push(joined);
    ir
}

/// The one NURBS curve a written document decodes to, where no curve is
/// omitted.
fn written_joined_nurbs(ir: &CadIr) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    use cadmpeg_ir::geometry::CurveGeometry;

    let (decoded, losses) = super::written(ir);
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("writer.record-omitted")),
        "{losses:?}"
    );
    let [curve] = decoded.geometry.curves.as_slice() else {
        panic!("one curve object: {:?}", decoded.geometry.curves);
    };
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = &curve.geometry else {
        panic!("a NURBS curve: {:?}", curve.geometry);
    };
    nurbs.clone()
}

#[test]
fn free_composite_curve_is_written_as_one_nurbs_curve() {
    let ir = free_composite_of_lines(
        &[
            (
                "first",
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                [0.0, 1.0],
            ),
            (
                "second",
                Point3::new(1.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                [0.0, 1.0],
            ),
        ],
        [0.0, 2.0],
    );
    let nurbs = written_joined_nurbs(&ir);
    let ends = [0, nurbs.pole_count() - 1].map(|index| {
        nurbs
            .pole_rows()
            .point_at(index)
            .expect("a control point")
            .get()
    });
    assert_eq!(
        ends,
        [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)]
    );
}

#[test]
fn composite_segment_against_its_curve_is_written_reversed() {
    use cadmpeg_ir::geometry::{CompositeCurveSegments, CurveGeometry};

    // The second line runs from (1, 1) to (1, 0); its segment runs it from
    // (1, 0) to (1, 1).
    let mut ir = free_composite_of_lines(
        &[
            (
                "first",
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                [0.0, 1.0],
            ),
            (
                "second",
                Point3::new(1.0, 1.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, -1.0, 0.0),
                [0.0, 1.0],
            ),
        ],
        [0.0, 2.0],
    );
    let joined = ir.geometry.curves.last_mut().expect("the composite curve");
    let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
        &mut joined.geometry
    else {
        panic!("a composite curve");
    };
    let mut reversed = segments.iter().cloned().collect::<Vec<_>>();
    reversed[1].same_sense = false;
    *segments = CompositeCurveSegments::try_from(reversed).expect("segments");

    let nurbs = written_joined_nurbs(&ir);
    for (parameter, expected) in [
        (0.0, Point3::new(0.0, 0.0, 0.0)),
        (1.0, Point3::new(1.0, 0.0, 0.0)),
        (1.25, Point3::new(1.0, 0.25, 0.0)),
        (2.0, Point3::new(1.0, 1.0, 0.0)),
    ] {
        let actual = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            parameter,
        )
        .expect("the written curve has a point")
        .get();
        assert!(
            actual.distance(expected) <= 1e-12,
            "{parameter}: {actual:?} != {expected:?}"
        );
    }
}

#[test]
fn composite_with_abutting_domains_keeps_its_stated_range() {
    let ir = free_composite_of_lines(
        &[
            (
                "first",
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                [-3.0, -2.9],
            ),
            (
                "second",
                Point3::new(-2.9, 2.9, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                [-2.9, -0.8],
            ),
        ],
        [-3.0, -0.8],
    );
    let nurbs = written_joined_nurbs(&ir);
    let degree = usize::try_from(nurbs.degree()).expect("a degree");
    assert_eq!(
        [nurbs.knots()[degree], nurbs.knots()[nurbs.pole_count()]],
        [-3.0, -0.8]
    );
}

#[test]
fn composite_breaks_off_by_rounding_take_the_stored_parameters() {
    // Laid by length, the second piece would start at 6.0 and end short of
    // the stated range end; its stored start lies a few ulps past 6.0.
    let stored = 6.0 + 4.0 * f64::EPSILON * 6.0;
    let ir = free_composite_of_lines(
        &[
            (
                "first",
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                [0.0, 1.0],
            ),
            (
                "second",
                Point3::new(1.0, -stored, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                [stored, 7.0],
            ),
        ],
        [5.0, 7.0],
    );
    let nurbs = written_joined_nurbs(&ir);
    let degree = usize::try_from(nurbs.degree()).expect("a degree");
    assert_eq!(
        [nurbs.knots()[degree], nurbs.knots()[nurbs.pole_count()]],
        [5.0, 7.0]
    );

    // Laid by length, the pieces end a few ulps short of the stated end.
    let end = 2.0 + 4.0 * f64::EPSILON * 2.0;
    let ir = free_composite_of_lines(
        &[
            (
                "first",
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                [0.0, 1.0],
            ),
            (
                "second",
                Point3::new(1.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                [0.0, 1.0],
            ),
        ],
        [0.0, end],
    );
    let nurbs = written_joined_nurbs(&ir);
    assert_eq!(
        [nurbs.knots()[degree], nurbs.knots()[nurbs.pole_count()]],
        [0.0, end]
    );
}

#[test]
fn composite_whose_pieces_do_not_join_is_written_as_its_pieces() {
    let mut ir = free_composite_of_lines(
        &[
            (
                "first",
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                [0.0, 1.0],
            ),
            (
                "second",
                Point3::new(5.0, 5.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                [0.0, 1.0],
            ),
        ],
        [0.0, 2.0],
    );
    // The source can state a piece as a support of the whole curve.
    ir.geometry.curves[1].source_object = Some(cadmpeg_ir::SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("iges"),
        object_id: cadmpeg_core::nonblank_literal!("D1"),
        geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Support),
        instance_path: Vec::new(),
    });
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.curves.len(), 2, "{losses:?}");
    let split = crate::loss::RhinoLossCode::WriterCurveSplit
        .kind()
        .to_string();
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with(&split) && loss.contains("rhino:test:curve#joined")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("writer.record-omitted")),
        "{losses:?}"
    );
}

#[test]
fn the_curve_of_a_coedge_is_named_and_is_no_curve_object() {
    let cube = cadmpeg_ir::examples::unit_cube().expect("the example builds");
    let mut ir = cube.clone();
    let mut beside = ir.geometry.curves[0].clone();
    beside.id = cadmpeg_ir::ids::CurveId::mint("test:model:curve#beside").expect("an identity");
    ir.geometry.coedges[0].use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve: beside.id.clone(),
        parameter_range: cadmpeg_ir::topology::ParameterInterval::new([0.0, 1.0])
            .expect("an interval"),
    });
    let coedge = ir.geometry.coedges[0].id.to_string();
    ir.geometry.curves.push(beside);
    let (decoded, losses) = super::written(&ir);
    let (plain, _) = super::written(&cube);
    assert_eq!(decoded.geometry.curves, plain.geometry.curves);
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("rhino/writer.value-omitted") && loss.contains(&coedge)),
        "{losses:?}"
    );
}

#[test]
fn polycurve_with_a_near_full_turn_circle_piece_is_written_over_its_stored_interval() {
    use crate::test_support::test_archive as support;

    // The circle piece's interval is a full turn plus less than the circle
    // tolerance, so its laid length would fall short of the stored break.
    let turn = std::f64::consts::TAU + 1.0e-11;
    let children = [
        (
            support::ARC_CLASS,
            support::arc_payload([0.0, std::f64::consts::TAU], [0.0, std::f64::consts::TAU]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [0.0, 1.0]),
        ),
    ];
    let bytes = support::archive(&[support::object_record(
        4,
        support::POLYCURVE_CLASS,
        &support::polycurve_payload(&[0.0, turn, turn + 1.0], &children),
    )]);
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the polycurve archive decodes");

    let nurbs = written_joined_nurbs(decoded.ir());
    let degree = usize::try_from(nurbs.degree()).expect("a degree");
    assert_eq!(
        [nurbs.knots()[degree], nurbs.knots()[nurbs.pole_count()]],
        [0.0, turn + 1.0]
    );
}
