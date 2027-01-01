// SPDX-License-Identifier: Apache-2.0
//! Ranges that a file states in the angle of an arc, on the spline of the arc.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_8};

use super::{
    source_shaped_plane_brep, stage_brep, test_association, with_expand, with_expand_bytes,
    ArchiveVersion, BrepTransferInput, DecodeContext, ModelCheckpoint, ObjectDisplay, RhinoCodec,
};
use cadmpeg_ir::codec::Codec as _;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::topology::{Edge, EdgeCarrier};
use cadmpeg_ir::transform::Transform;

#[test]
fn a_trim_on_a_part_of_an_arc_ends_at_the_angle_of_its_proxy() {
    let (mut data, mut raw) = source_shaped_plane_brep();
    let mut arc =
        crate::test_support::test_archive::arc_payload([0.0, FRAC_PI_2], [0.0, FRAC_PI_2]);
    let dimension = arc.len() - 4;
    arc[dimension..].copy_from_slice(&2_i32.to_le_bytes());
    let start = data.len();
    data.extend(arc);
    let class = crate::wire::Uuid::from_wire(crate::test_support::test_archive::ARC_CLASS);
    raw.c2[0] = Some(super::child(class, start..data.len()));
    raw.trims[0].proxy_domain = super::finite_interval([0.0, FRAC_PI_8]);
    raw.trims[0].domain = super::finite_interval([0.0, FRAC_PI_8]);
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("a Brep with an arc trim");
    let staged = with_expand_bytes(&data, |expand| {
        stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "arc",
            association: &test_association(),
            display: &ObjectDisplay::default(),
            scale: crate::settings::MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
    })
    .expect("stage the Brep");
    let geometry = staged.draft.geometry();
    let ranges = [
        geometry.pcurves[0]
            .parameter_range()
            .expect("pcurve range")
            .get(),
        geometry.coedges[0].pcurves[0]
            .parameter_range
            .expect("use range")
            .endpoints(),
    ];
    for [_, end] in ranges {
        let point = cadmpeg_ir::eval::decode::pcurve_uv(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &geometry.pcurves[0].geometry,
            end,
        )
        .expect("the end of the trim")
        .get();
        assert!((point.v.atan2(point.u) - FRAC_PI_8).abs() < 1.0e-12);
    }
}

#[test]
fn a_part_of_a_circle_keeps_its_ends_when_the_circle_becomes_a_spline() {
    let scan = super::scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context =
            DecodeContext::new(RhinoCodec.native_token(), &scan, expand).expect("transaction");
        let before = ModelCheckpoint::capture(context.session.document());
        let curve: cadmpeg_ir::ids::CurveId = "rhino:object:curve#circle".try_into().expect("id");
        let geometry = &mut context.ir_mut().geometry;
        geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("circle"),
            )),
        ));
        geometry.edges.push(Edge::new(
            "rhino:object:edge#part".try_into().expect("id"),
            EdgeCarrier::Bounded(
                curve,
                ParameterInterval::new([0.0, 1.0]).expect("part of the circle"),
            ),
        ));
        let stretch = Transform::affine([
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("stretch");
        context
            .transform_new_entities(&before, stretch)
            .expect("the edge is placed");
        let geometry = &context.session.document().geometry;
        let [_, end] = geometry.edges[0].param_range().expect("edge range").get();
        let end =
            cadmpeg_ir::eval::decode::curve_point(expand.ctx(), &geometry.curves[0].geometry, end)
                .expect("the end of the edge")
                .get();
        let placed = Point3::new(2.0 * 1.0_f64.cos(), 1.0_f64.sin(), 0.0);
        assert!(end.distance(placed) < 1.0e-12, "{end:?}");
        assert_eq!(
            field_exactness(&context, &geometry.edges[0].id, "carrier.param_range"),
            Some(cadmpeg_ir::Exactness::Derived)
        );
    });
}

fn field_exactness(
    context: &DecodeContext<'_>,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    field: &str,
) -> Option<cadmpeg_ir::Exactness> {
    let note = context.annotations.exactness().get(&key.into())?;
    note.fields()
        .iter()
        .find(|(name, _)| name.as_str() == field)
        .map(|(_, exactness)| *exactness)
}

#[test]
fn scaling_instance_stretches_edge_vertex_and_face_tolerances() {
    use cadmpeg_ir::scalar::PositiveLength;

    let scan = super::scan_with_objects(&[]);
    with_expand(&scan, |expand| {
        let mut context =
            DecodeContext::new(RhinoCodec.native_token(), &scan, expand).expect("transaction");
        let before = ModelCheckpoint::capture(context.session.document());
        let geometry = &mut context.ir_mut().geometry;
        let point_id: cadmpeg_ir::ids::PointId = "rhino:object:point#p0".try_into().expect("id");
        let vertex_id: cadmpeg_ir::ids::VertexId = "rhino:object:vertex#v0".try_into().expect("id");
        let surface_id: cadmpeg_ir::ids::SurfaceId =
            "rhino:object:surface#s0".try_into().expect("id");
        let tol = PositiveLength::new(0.01);
        geometry.points.push(cadmpeg_ir::topology::Point::new(
            point_id.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("pt"),
            None,
        ));
        geometry.vertices.push(cadmpeg_ir::topology::Vertex {
            tolerance: tol,
            ..cadmpeg_ir::topology::Vertex::new(vertex_id, point_id)
        });
        geometry.edges.push(Edge {
            tolerance: tol,
            ..Edge::new(
                "rhino:object:edge#e0".try_into().expect("id"),
                EdgeCarrier::unbounded(None),
            )
        });
        geometry.surfaces.push(cadmpeg_ir::geometry::Surface::new(
            surface_id.clone(),
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                ),
            ),
        ));
        geometry.faces.push(cadmpeg_ir::topology::Face {
            tolerance: tol,
            ..cadmpeg_ir::topology::Face::new(
                "rhino:object:face#f0".try_into().expect("id"),
                "rhino:object:shell#sh0".try_into().expect("id"),
                surface_id,
                cadmpeg_ir::topology::Sense::Forward,
                cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            )
        });
        let scale = Transform::affine([
            [10.0, 0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0, 0.0],
        ])
        .expect("scale");
        context
            .transform_new_entities(&before, scale)
            .expect("transform");
        let geometry = &context.session.document().geometry;
        let expected = 0.1;
        for actual in [
            geometry.edges[0].tolerance.expect("edge tol").get(),
            geometry.vertices[0].tolerance.expect("vertex tol").get(),
            geometry.faces[0].tolerance.expect("face tol").get(),
        ] {
            assert!((actual - expected).abs() < 1.0e-12, "{actual}");
        }
        for key in [
            cadmpeg_ir::annotations::AnnotationKey::from(&geometry.edges[0].id),
            (&geometry.vertices[0].id).into(),
            (&geometry.faces[0].id).into(),
        ] {
            assert_eq!(
                field_exactness(&context, key, "tolerance"),
                Some(cadmpeg_ir::Exactness::Derived)
            );
        }
    });
}

/// The ranges of the edge and of the coedge that use `part` of a quarter arc
/// with the domain `[0, 1]`, and the exactness of each range.
fn ranges_on_a_quarter_arc(part: [f64; 2]) -> [([f64; 2], Option<cadmpeg_ir::Exactness>); 2] {
    let (mut data, mut raw) = source_shaped_plane_brep();
    let class = crate::wire::Uuid::from_wire(crate::test_support::test_archive::ARC_CLASS);
    let mut push = |dimension: i32| {
        let mut arc = crate::test_support::test_archive::arc_payload([0.0, FRAC_PI_2], [0.0, 1.0]);
        let stated = arc.len() - 4;
        arc[stated..].copy_from_slice(&dimension.to_le_bytes());
        let start = data.len();
        data.extend(arc);
        Some(super::child(class, start..data.len()))
    };
    raw.c3[0] = push(3);
    raw.c2[0] = push(2);
    raw.edges[0].proxy_domain = super::finite_interval(part);
    raw.trims[0].proxy_domain = super::finite_interval(part);
    let brep = crate::brep::ValidatedRawBrep::try_new(raw).expect("a Brep with an arc edge");
    with_expand_bytes(&data, |expand| {
        let staged = stage_brep(BrepTransferInput {
            expand,
            data: &data,
            archive: ArchiveVersion::V5,
            writer_version: Some(200_206_180),
            brep: &brep,
            key: "arc",
            association: &test_association(),
            display: &ObjectDisplay::default(),
            scale: crate::settings::MillimeterScale::IDENTITY,
            mesh_budget: &mut crate::mesh::MeshBudget::new(),
        })
        .expect("stage the Brep");
        let mut ir = super::CadIr::empty();
        let mut annotations = cadmpeg_ir::Annotations::default();
        staged
            .draft
            .commit(&mut ir, &mut annotations, expand.ctx())
            .expect("commit")
            .expect("draft commit");
        let exactness = |id: &str, field: &str| {
            let note = annotations.exactness().get(id)?;
            note.fields()
                .iter()
                .find(|(name, _)| name.as_str() == field)
                .map(|(_, exactness)| *exactness)
        };
        let edge = &ir.geometry.edges[0];
        let coedge = &ir.geometry.coedges[0];
        [
            (
                edge.param_range().expect("edge range").get(),
                exactness(edge.id.as_str(), "carrier.param_range"),
            ),
            (
                coedge.pcurves[0]
                    .parameter_range
                    .expect("use range")
                    .endpoints(),
                exactness(coedge.id.as_str(), "pcurves.0.parameter_range"),
            ),
        ]
    })
}

/// The quarter arc is the conic of the poles (1, 0), (1, 1), (0, 1) with the
/// weights 1, sqrt(2)/2, 1. At its parameter `s`, `r = s / (1 - s)` and the
/// tangent `k` of the angle satisfy `r^2 + sqrt(2) (1 - k) r - k = 0`. A quarter
/// of the quarter arc has `k = sqrt(2) - 1`, so `r = sqrt(k^2 + k) - k`.
#[test]
fn only_a_range_that_the_spline_of_an_arc_moves_is_derived() {
    let tangent = std::f64::consts::SQRT_2 - 1.0;
    let ratio = (tangent * tangent + tangent).sqrt() - tangent;
    let end = ratio / (1.0 + ratio);
    for (range, exactness) in ranges_on_a_quarter_arc([0.0, 0.25]) {
        assert!(
            range[0].abs() < 1.0e-12 && (range[1] - end).abs() < 1.0e-12,
            "{range:?}"
        );
        assert_eq!(exactness, Some(cadmpeg_ir::Exactness::Derived));
    }
    for (range, exactness) in ranges_on_a_quarter_arc([0.0, 1.0]) {
        assert_eq!(range, [0.0, 1.0]);
        assert_eq!(exactness, None);
    }
}
