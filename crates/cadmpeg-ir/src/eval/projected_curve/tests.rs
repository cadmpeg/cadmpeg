// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::document::CadIr;
use crate::geometry::analytic::EllipseCurve;
use crate::geometry::curve_payloads::SpatialOffsetCurveConstruction;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::{Curve, CurveGeometry, ProceduralCurve};
use crate::ids::{CurveId, ProceduralCurveId};

fn close(actual: Option<FinitePoint3>, expected: Point3) {
    assert!(actual.unwrap().get().distance(expected) < 1.0e-12);
}

#[test]
fn planar_line_and_circle_offsets() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    for t in [0.0_f64, 0.25, 1.0, 2.0] {
        close(
            offset(
                Point3::new(t, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                normal,
                2.0,
            ),
            Point3::new(t, 2.0, 0.0),
        );
        close(
            offset(
                Point3::new(3.0 * t.cos(), 3.0 * t.sin(), 0.0),
                Vector3::new(-t.sin(), t.cos(), 0.0),
                normal,
                1.0,
            ),
            Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 0.0),
        );
    }
    assert!(offset(Point3::new(0.0, 0.0, 0.0), normal, normal, 1.0).is_none());
}

#[test]
fn a_projection_onto_a_cone_ends_at_the_plane_of_the_apex() {
    use crate::geometry::analytic::ConeSurface;
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::surface_curves::ProjectionTail;
    use crate::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use crate::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use crate::ids::{ProceduralSurfaceId, SurfaceId};

    let mut ir = CadIr::empty();
    let source = CurveId::mint("test:projection:curve#source").unwrap();
    let support = SurfaceId::mint("test:projection:surface#cone").unwrap();
    let up = Vector3::new(0.0, 0.0, 1.0);
    // The source runs along the axis at the distance 3. The apex is at z = 0.
    let line = LineCurve::try_new(Point3::new(3.0, 0.0, 0.0), up).unwrap();
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        up,
        Vector3::new(1.0, 0.0, 0.0),
        0.0,
        1.0,
        std::f64::consts::FRAC_PI_4,
    );
    ir.geometry.curves.push(Curve {
        id: source.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    });
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.unwrap())),
    });
    let side = |surface| IntcurveSupportSide {
        surface,
        pcurve: None,
    };
    let context = IntcurveSupportContext::try_new(
        [side(Some(support)), side(None)],
        [-1.0, 1.0],
        std::array::from_fn(|_| Vec::new()),
    );
    let payload = ProjectionCurvePayload::try_new(
        context.unwrap(),
        false,
        source,
        ProjectionTail::EarlyClose { flag: false },
        None,
    )
    .unwrap();
    let index = ModelIndex::build(&ir);
    let projected =
        |height| projection_point(EvaluationAdmission::Standard, &index, &payload, height);
    close(projected(1.0).ok(), Point3::new(2.0, 0.0, 2.0));
    close(projected(0.0).ok(), Point3::new(1.5, 0.0, 1.5));
    assert!(matches!(projected(-1.0), Err(EvaluationFailure::NoValue)));

    // A surface that sweeps the projection has the points of that curve.
    let projection = CurveId::mint("test:projection:curve#projection").unwrap();
    let construction = ProceduralCurveId::mint("test:projection:construction#projection").unwrap();
    ir.geometry.curves.push(Curve {
        id: projection.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    });
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::Projection(payload),
        None,
    ));
    let swept = SurfaceId::mint("test:projection:surface#swept").unwrap();
    let construction = ProceduralSurfaceId::mint("test:projection:construction#swept").unwrap();
    let across = Vector3::new(0.0, 1.0, 0.0);
    let extrusion =
        ExtrusionSurfaceConstruction::try_new(projection, None, across, None, None).unwrap();
    ir.geometry.surfaces.push(Surface {
        id: swept.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Extrusion(extrusion),
        None,
    ));
    let index = ModelIndex::build(&ir);
    let point = crate::eval::model_surface_point_by_id(
        EvaluationAdmission::Standard,
        &index,
        &swept,
        1.0,
        5.0,
    );
    close(point.ok(), Point3::new(2.0, 5.0, 2.0));
}

#[test]
fn a_circle_offsets_to_a_circle_only_about_its_own_axis() {
    let source = CurveId::mint("test:offset:curve#circle").unwrap();
    let circle = SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        )
        .unwrap(),
    );
    let radius = |normal: Vector3| {
        let offset = PlaneOffset {
            source: &source,
            normal,
            distance: 1.0,
        };
        match offset.solve(&circle)? {
            SolvedCurveGeometry::Circle(circle) => Some(circle.radius().get()),
            _ => None,
        }
    };
    assert_eq!(radius(Vector3::new(0.0, 0.0, 1.0)), Some(2.0));
    assert_eq!(radius(Vector3::new(0.0, 0.0, -1.0)), Some(4.0));
    assert_eq!(radius(Vector3::new(0.6, 0.0, 0.8)), None);
    // A normal that a file states apart from the axis of the circle, with a
    // rounding of its own.
    let rounded = Vector3::new(0.0, 1.0e-12, 1.0);
    assert_eq!(radius(rounded), Some(2.0));
}

/// The ellipse of radii 6 and 2 about Z, and its offset by `distance` without
/// a solved form.
fn offset_ellipse(distance: f64) -> (CadIr, CurveId) {
    let source = CurveId::mint("test:offset:curve#source").unwrap();
    let owner = CurveId::mint("test:offset:curve#offset").unwrap();
    let construction = ProceduralCurveId::mint("test:offset:construction#offset").unwrap();
    let ellipse = EllipseCurve::try_new(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        6.0,
        2.0,
    )
    .unwrap();
    let mut ir = crate::examples::unit_cube().unwrap();
    for (id, geometry) in [
        (
            &source,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        ),
        (
            &owner,
            CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        ),
    ] {
        ir.geometry.curves.push(Curve {
            id: id.clone(),
            geometry,
            parameter_range: None,
            source_object: None,
        });
    }
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::SpatialOffset(
            SpatialOffsetCurveConstruction::try_new(
                source,
                distance,
                Vector3::new(0.0, 0.0, 1.0),
                None,
            )
            .unwrap(),
        ),
    ));
    (ir, owner)
}

#[test]
fn an_offset_without_a_solved_form_has_the_tangent_of_its_path() {
    const STEP: f64 = 1.0e-5;
    for distance in [0.0, 0.5, -3.0] {
        let (ir, owner) = offset_ellipse(distance);
        let index = ModelIndex::build(&ir);
        let at = |parameter| {
            model_curve_differential_by_id_inner(
                EvaluationAdmission::Standard,
                &index,
                &owner,
                parameter,
            )
            .unwrap()
        };
        for t in [0.0_f64, 0.4, 1.3, 4.0] {
            let differential = at(t);
            let path = at(t + STEP)
                .point
                .get()
                .vector_from(at(t - STEP).point.get())
                .scale(0.5 / STEP);
            let tangent = differential.tangent().unwrap().get();
            assert!(
                (tangent - path).norm() < 1.0e-6,
                "{distance} at {t}: {tangent:?} is not {path:?}"
            );
        }
    }
}

#[test]
fn an_offset_by_zero_is_its_source() {
    let source = CurveId::mint("test:offset:curve#ellipse").unwrap();
    let ellipse = SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            2.0,
        )
        .unwrap(),
    );
    let offset = |distance| PlaneOffset {
        source: &source,
        normal: Vector3::new(0.0, 0.0, 1.0),
        distance,
    };
    assert_eq!(offset(0.0).solve(&ellipse), Some(ellipse.clone()));
    assert_eq!(offset(1.0).solve(&ellipse), None);
}
