// SPDX-License-Identifier: Apache-2.0
//! Procedural projection and offset writer contracts.

use crate::{StepCodec, StepSchema, StepWriteOptions};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::eval::{
    admission::EvaluationAdmission, model_curve_parameter_near_point_in_index,
    model_curve_point_by_id,
};
use cadmpeg_ir::geometry::{
    analytic::*,
    curve_offsets::{CurveOffsetRange, OffsetSide},
    curve_payloads::{OffsetCurveConstruction, ProjectionCurvePayload},
    intersection_curves::{IntcurveSupportContext, IntcurveSupportSide},
    procedural_curves::ProceduralCurveDefinition,
    surface_curves::ProjectionTail,
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier, Point, Shell};
use cadmpeg_ir::units::FinitePoint3;
use std::io::Cursor;

fn document(kind: u8, offset: bool, singular: bool) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(1.0e-5).unwrap();
    let o = Point3::new(0.0, 0.0, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let source = CurveId::mint("test:projection:curve#source").unwrap();
    let construction = ProceduralCurveId::mint("test:projection:construction#fit").unwrap();
    let support = SurfaceId::mint("test:projection:surface#support").unwrap();
    let source_geometry = if singular {
        SolvedCurveGeometry::Line(LineCurve::try_new(o, z).unwrap())
    } else {
        match kind % 5 {
            0 => SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(3.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0))
                    .unwrap(),
            ),
            1 => SolvedCurveGeometry::Circle(
                CircleCurve::try_new(Point3::new(0.0, 0.0, 1.0), z, x, 3.0).unwrap(),
            ),
            2 => SolvedCurveGeometry::Ellipse(
                EllipseCurve::try_new(Point3::new(0.0, 0.0, 1.0), z, x, 3.0, 2.0).unwrap(),
            ),
            _ => SolvedCurveGeometry::Nurbs(
                cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 0.15, 1.0, 1.0, 1.0],
                    vec![
                        Point3::new(3.0, 0.0, 1.0),
                        Point3::new(3.0, 0.2, 1.0),
                        Point3::new(2.9, 0.4, 1.0),
                        Point3::new(2.8, 1.0, 1.0),
                    ],
                    (kind % 5 == 4).then(|| vec![1.0, 1.1, 1.2, 1.0]),
                    false,
                )
                .unwrap(),
            ),
        }
    };
    let surface = match kind / 5 {
        0 => SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(o, z, x).unwrap()),
        1 => SolvedSurfaceGeometry::Cylinder(CylinderSurface::try_new(o, z, x, 2.0).unwrap()),
        2 => SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(o, z, x, 2.0).unwrap()),
        _ => SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(o, z, x, 0.0, 1.0, std::f64::consts::FRAC_PI_4).unwrap(),
        ),
    };
    let range = [0.1, 0.2];
    let definition = if offset {
        ProceduralCurveDefinition::Offset(
            OffsetCurveConstruction::try_new(
                source.clone(),
                0.25,
                OffsetSide::PlaneNormal { normal: z },
                Some(CurveOffsetRange::uniform(range).unwrap()),
            )
            .unwrap(),
        )
    } else {
        let context = IntcurveSupportContext::try_new(
            [
                IntcurveSupportSide {
                    surface: Some(support.clone()),
                    pcurve: None,
                },
                IntcurveSupportSide {
                    surface: None,
                    pcurve: None,
                },
            ],
            range,
            [Vec::new(), Vec::new(), Vec::new()],
        )
        .unwrap();
        ProceduralCurveDefinition::Projection(
            ProjectionCurvePayload::try_new(
                context,
                false,
                source.clone(),
                ProjectionTail::EarlyClose { flag: false },
            )
            .unwrap(),
        )
    };
    let mut edge = ir.geometry.edges[0].clone();
    let curve = edge.curve().unwrap().clone();
    ir.geometry.curves = vec![
        Curve {
            id: source,
            geometry: CurveGeometry::Solved(source_geometry),
            parameter_range: None,
            source_object: None,
        },
        Curve {
            id: curve.clone(),
            geometry: CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            parameter_range: None,
            source_object: None,
        },
    ];
    ir.geometry.procedural_curves = vec![ProceduralCurve::new(construction, definition)];
    ir.geometry.surfaces = vec![Surface {
        id: support,
        geometry: SurfaceGeometry::Solved(surface),
        source_object: None,
    }];
    let vertices = ir.geometry.vertices[..2].to_vec();
    let positions = if singular {
        [o, Point3::new(0.0, 0.0, 1.0)]
    } else {
        let index = ModelIndex::new_model_only(&ir);
        range.map(|t| {
            model_curve_point_by_id(EvaluationAdmission::Standard, &index, &curve, t)
                .unwrap()
                .get()
        })
    };
    ir.geometry.points = vertices
        .iter()
        .zip(positions)
        .map(|(v, p)| Point::new(v.point.clone(), FinitePoint3::new(p).unwrap(), None))
        .collect();
    edge.ends.as_mut().unwrap().start = vertices[0].id.clone();
    edge.ends.as_mut().unwrap().end = vertices[1].id.clone();
    edge.carrier = EdgeCarrier::new(Some(curve), Some(range)).unwrap();
    ir.geometry.vertices = vertices;
    ir.geometry.shells = vec![Shell::with_wire_edge(
        ir.geometry.shells[0].id.clone(),
        ir.geometry.regions[0].id.clone(),
        edge.id.clone(),
    )];
    ir.geometry.edges = vec![edge];
    ir.geometry.faces.clear();
    ir.geometry.loops.clear();
    ir.geometry.coedges.clear();
    ir.geometry.bodies[0].kind = BodyKind::Wire;
    ir
}

#[test]
fn projection_offset_writer_round_trips() {
    for (kind, offset) in (0..20).map(|k| (k, false)).chain((0..5).map(|k| (k, true))) {
        let ir = document(kind, offset, false);
        let mut bytes = Vec::new();
        crate::export::write_step(
            &ir,
            &mut bytes,
            StepSchema::Ap214,
            &StepWriteOptions::default(),
        )
        .unwrap();
        let decoded = StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let result = decoded.ir();
        assert_eq!(
            result.geometry.edges.len(),
            1,
            "kind {kind}, offset {offset}"
        );
        let edge = &result.geometry.edges[0];
        let endpoints = [edge.start().unwrap(), edge.end().unwrap()].map(|id| {
            let vertex = result
                .geometry
                .vertices
                .iter()
                .find(|v| &v.id == id)
                .unwrap();
            result
                .geometry
                .points
                .iter()
                .find(|p| p.id == vertex.point)
                .unwrap()
                .position()
                .get()
        });
        for expected in &ir.geometry.points {
            assert!(endpoints.iter().any(|point| {
                point.distance(expected.position().get()) <= ir.tolerances.linear.get()
            }));
        }
        let index = ModelIndex::new_model_only(result);
        let context = cadmpeg_core::decode::test_support::service_decode_context();
        let source_index = ModelIndex::new_model_only(&ir);
        let source_curve = ir.geometry.edges[0].curve().unwrap();
        for sample in 0..=8 {
            let t = 0.1 + 0.1 * f64::from(sample) / 8.0;
            let point = model_curve_point_by_id(
                EvaluationAdmission::Standard,
                &source_index,
                source_curve,
                t,
            )
            .unwrap()
            .get();
            let parameter = model_curve_parameter_near_point_in_index(
                &context,
                &index,
                edge.curve().unwrap(),
                point,
                0.15,
            )
            .unwrap()
            .expect("source point within written curve tolerance");
            let actual = model_curve_point_by_id(
                EvaluationAdmission::Standard,
                &index,
                edge.curve().unwrap(),
                parameter.get(),
            )
            .unwrap()
            .get();
            assert!(
                actual.distance(point) <= ir.tolerances.linear.get(),
                "kind {kind}, offset {offset}"
            );
        }
    }
}

#[test]
fn projection_writer_refuses_axis_singularity() {
    let ir = document(5, false, true);
    let mut bytes = Vec::new();
    crate::export::write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .unwrap();
    let decoded = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert!(decoded.ir().geometry.edges.is_empty());
}
