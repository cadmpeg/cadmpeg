// SPDX-License-Identifier: Apache-2.0
//! Documents with content a 3DM archive cannot state as given are written:
//! the writer restates each value it can state exactly, leaves out the
//! smallest unit it cannot, and names each in a loss (§3.4).

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, PointId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Point, Shell};

use super::{adjacent_quad_sheet, written};
use crate::loss::RhinoLossCode;

const EPS_COORDINATE: f64 = 1.0e-12;

fn has_loss(losses: &[String], code: &str, needle: &str) -> bool {
    losses
        .iter()
        .any(|loss| loss.starts_with(code) && loss.contains(needle))
}

fn free_point(ir: &mut CadIr, name: &str, position: Point3) {
    ir.geometry.points.push(Point::new(
        PointId::mint(format!("cadir:model:point#{name}")).expect("identity grammar"),
        cadmpeg_ir::scalar::FinitePoint3::new(position).expect("a finite position is a point"),
        None,
    ));
}

#[test]
fn a_body_with_two_shells_is_written_as_one_brep_per_shell() {
    let mut ir = adjacent_quad_sheet();
    let region = ir.geometry.regions[0].id.clone();
    let first = ir.geometry.shells[0].id.clone();
    let second =
        cadmpeg_ir::ids::ShellId::mint("cadir:model:shell#second").expect("identity grammar");
    ir.geometry
        .shells
        .push(Shell::new(second.clone(), region.clone()));
    ir.geometry.regions[0].set_shells(vec![first, second.clone()]);
    ir.geometry.faces[1].shell = second;
    let body = ir.geometry.bodies[0].id.as_str().to_owned();

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 2);
    assert_eq!(decoded.geometry.faces.len(), 2);
    assert!(
        has_loss(
            &losses,
            &RhinoLossCode::WriterBodySplit.kind().to_string(),
            &body
        ),
        "{losses:?}"
    );
}

fn place_first_body(ir: &mut CadIr, rows: [[f64; 4]; 3]) {
    ir.geometry.bodies[0].transform =
        Some(cadmpeg_ir::transform::Transform::affine(rows).expect("finite rows"));
}

#[track_caller]
fn assert_points_written(decoded: &CadIr, expected: [Point3; 3]) {
    for expected in expected {
        assert!(
            decoded.geometry.points.iter().any(|point| {
                Point3::distance(point.position().get(), expected) < EPS_COORDINATE
            }),
            "{expected:?}: {:?}",
            decoded.geometry.points
        );
    }
}

#[test]
fn a_rigidly_placed_sheet_is_written_at_its_placed_position() {
    let mut ir = super::right_triangle_sheet();
    place_first_body(
        &mut ir,
        [
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ],
    );

    let (decoded, _) = written(&ir);
    assert!(decoded.geometry.bodies[0].transform.is_none());
    assert_points_written(
        &decoded,
        [
            Point3::new(10.0, 20.0, 30.0),
            Point3::new(10.0, 22.0, 30.0),
            Point3::new(8.0, 20.0, 30.0),
        ],
    );
}

#[test]
fn a_reflected_sheet_keeps_its_outer_loop_counterclockwise_about_the_face_normal() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::topology::Sense;

    let mut ir = super::right_triangle_sheet();
    ir.geometry.bodies[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("finite rows"),
    );

    let (decoded, losses) = written(&ir);
    assert!(
        losses
            .iter()
            .all(|loss| !loss.starts_with(&RhinoLossCode::WriterRecordOmitted.kind().to_string())),
        "{losses:?}"
    );
    let geometry = &decoded.geometry;
    let [face] = geometry.faces.as_slice() else {
        panic!("one face: {losses:?}");
    };
    let surface = geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("face surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        panic!("a plane: {:?}", surface.geometry);
    };
    let axis = *plane.frame().axis().as_raw();
    let normal = if face.sense == Sense::Reversed {
        axis.scale(-1.0)
    } else {
        axis
    };
    let outer = geometry
        .loops
        .iter()
        .find(|loop_| loop_.face == face.id)
        .expect("outer loop");
    for expected in [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(-2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ] {
        assert!(
            geometry.points.iter().any(|point| {
                Point3::distance(point.position().get(), expected) < EPS_COORDINATE
            }),
            "{expected:?}: {:?}",
            geometry.points
        );
    }
    let twice_area = crate::test_support::loop_twice_area_about(&decoded, outer, normal);
    assert!((twice_area - 4.0).abs() < EPS_COORDINATE, "{twice_area}");
}

#[test]
fn a_stretched_body_is_written_with_its_placement_applied() {
    let mut ir = super::right_triangle_sheet();
    place_first_body(
        &mut ir,
        [
            [2.0, 0.0, 0.0, 1.0],
            [0.0, 3.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 5.0],
        ],
    );
    let body = ir.geometry.bodies[0].id.as_str().to_owned();

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1, "{losses:?}");
    assert!(decoded.geometry.bodies[0].transform.is_none());
    assert_points_written(
        &decoded,
        [
            Point3::new(1.0, 0.0, 5.0),
            Point3::new(5.0, 0.0, 5.0),
            Point3::new(1.0, 6.0, 5.0),
        ],
    );
    assert!(
        !has_loss(
            &losses,
            &RhinoLossCode::WriterRecordOmitted.kind().to_string(),
            &body
        ),
        "{losses:?}"
    );
}

#[test]
fn a_body_with_a_singular_placement_is_omitted_while_other_records_are_written() {
    let mut ir = super::right_triangle_sheet();
    ir.geometry.bodies[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
        ])
        .expect("finite rows"),
    );
    free_point(&mut ir, "kept", Point3::new(5.0, 6.0, 7.0));
    let body = ir.geometry.bodies[0].id.as_str().to_owned();

    let (decoded, losses) = written(&ir);
    assert!(decoded.geometry.faces.is_empty());
    assert_eq!(decoded.geometry.points.len(), 1);
    assert!(
        has_loss(
            &losses,
            &RhinoLossCode::WriterRecordOmitted.kind().to_string(),
            &body
        ),
        "{losses:?}"
    );
}

#[test]
fn a_face_name_is_written_without_and_named() {
    let mut ir = super::right_triangle_sheet();
    ir.geometry.faces[0].name = Some("cover".into());
    let face = ir.geometry.faces[0].id.as_str().to_owned();

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1);
    assert!(
        has_loss(
            &losses,
            &RhinoLossCode::WriterAttributesOmitted.kind().to_string(),
            &face
        ),
        "{losses:?}"
    );
}

#[test]
fn a_pcurve_no_coedge_uses_is_named_as_not_written() {
    let mut ir = super::right_triangle_sheet();
    ir.geometry
        .pcurves
        .push(cadmpeg_ir::geometry::pcurve::Pcurve {
            id: "cadir:model:pcurve#orphan"
                .try_into()
                .expect("valid identity"),
            geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .unwrap(),
            ),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(None, None, None),
        });

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.faces.len(), 1);
    assert!(
        has_loss(
            &losses,
            &RhinoLossCode::WriterRecordOmitted.kind().to_string(),
            "cadir:model:pcurve#orphan"
        ),
        "{losses:?}"
    );
}

#[test]
fn a_free_bounded_line_round_trips() {
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve {
        parameter_range: cadmpeg_ir::scalar::IncreasingParameterInterval::new([1.0, 3.0]),
        ..Curve::new(
            CurveId::mint("cadir:model:curve#line").expect("identity grammar"),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(1.0, 2.0, 3.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        )
    });

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.curves.len(), 1, "{losses:?}");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
        &decoded.geometry.curves[0].geometry
    else {
        panic!("a 3DM bounded line reads back as a degree-1 NURBS curve");
    };
    assert_eq!(nurbs.knots().as_slice(), [1.0, 1.0, 3.0, 3.0]);
    let poles = nurbs.control_points();
    assert_eq!(poles.len(), 2);
    for (pole, expected) in poles
        .iter()
        .zip([Point3::new(2.0, 2.0, 3.0), Point3::new(4.0, 2.0, 3.0)])
    {
        assert!(
            Point3::distance(pole.get(), expected) < EPS_COORDINATE,
            "{pole:?}"
        );
    }
}

#[test]
fn a_free_polyline_is_written_as_a_degree_one_nurbs_and_its_deflection_named() {
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
    ];
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        CurveId::mint("cadir:model:curve#polyline").expect("identity grammar"),
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
            cadmpeg_ir::geometry::sampled::PolylineCurve::new(
                cadmpeg_ir::geometry::sampled::PolylineSamples::Unparameterized {
                    points: points
                        .clone()
                        .try_into()
                        .expect("nonempty polyline samples"),
                },
                0.25,
            )
            .expect("valid polyline"),
        )),
    ));

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.curves.len(), 1, "{losses:?}");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
        &decoded.geometry.curves[0].geometry
    else {
        panic!("the polyline reads back as NURBS");
    };
    assert_eq!(nurbs.degree(), 1);
    let poles = nurbs.control_points();
    assert_eq!(poles.len(), points.len());
    for (pole, expected) in poles.iter().zip(&points) {
        assert!(Point3::distance(pole.get(), *expected) < EPS_COORDINATE);
    }
    assert!(
        has_loss(
            &losses,
            &RhinoLossCode::WriterValueOmitted.kind().to_string(),
            "cadir:model:curve#polyline"
        ),
        "{losses:?}"
    );
}

#[test]
fn free_nurbs_with_unclamped_knots_is_written_with_its_interior_knots() {
    let ir = super::single_quadratic_curve(
        "cadir:model:curve#unclamped",
        vec![0.0, 0.5, 1.0, 3.0, 4.0, 4.5],
        false,
        "valid unclamped curve",
    );

    let (decoded, losses) = written(&ir);
    assert_eq!(decoded.geometry.curves.len(), 1, "{losses:?}");
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
        &decoded.geometry.curves[0].geometry
    else {
        panic!("the curve reads back as NURBS");
    };
    let knots = nurbs.knots().as_slice();
    assert_eq!(knots[1..knots.len() - 1], [0.5, 1.0, 3.0, 4.0]);
}

#[test]
fn a_free_vertex_with_a_tolerance_is_written_as_a_point_and_named() {
    use cadmpeg_ir::topology::{Body, BodyKind, Region, Vertex};
    let mut ir = CadIr::empty();
    let body = cadmpeg_ir::ids::BodyId::mint("cadir:model:body#acorn").expect("identity grammar");
    let region =
        cadmpeg_ir::ids::RegionId::mint("cadir:model:region#acorn").expect("identity grammar");
    let shell =
        cadmpeg_ir::ids::ShellId::mint("cadir:model:shell#acorn").expect("identity grammar");
    let vertex =
        cadmpeg_ir::ids::VertexId::mint("cadir:model:vertex#acorn").expect("identity grammar");
    free_point(&mut ir, "acorn", Point3::new(4.0, 5.0, 6.0));
    ir.geometry
        .bodies
        .push(Body::new(body.clone(), BodyKind::General));
    ir.geometry
        .regions
        .push(Region::new(region.clone(), body, vec![shell.clone()]));
    ir.geometry
        .shells
        .push(Shell::with_free_vertex(shell, region, vertex.clone()));
    ir.geometry.vertices.push(Vertex {
        tolerance: Some(
            cadmpeg_ir::scalar::PositiveLength::new(0.125).expect("positive finite tolerance"),
        ),
        ..Vertex::new(vertex, ir.geometry.points[0].id.clone())
    });

    let (decoded, losses) = written(&ir);
    assert!(
        decoded.geometry.points.iter().any(|point| {
            Point3::distance(point.position().get(), Point3::new(4.0, 5.0, 6.0)) < EPS_COORDINATE
        }),
        "{:?}",
        decoded.geometry.points
    );
    assert!(
        has_loss(
            &losses,
            "rhino/writer.value-omitted",
            "cadir:model:vertex#acorn"
        ),
        "{losses:?}"
    );
}

#[test]
fn default_native_predicates_reject_non_default_and_unknown_fields() {
    let source = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let decoded = super::write_and_decode(&source, crate::RhinoArchiveVersion::V8).1;
    let ns = decoded
        .ir()
        .native
        .namespace_any("rhino")
        .expect("rhino namespace");
    let layer = &ns.arenas()["layers"][0];
    assert!(
        crate::presentation::is_default_native_layer(layer),
        "untouched default layer must count as default"
    );
    let mut layer_fields = layer.fields().expect("layer fields");
    layer_fields.insert(
        "description".to_owned(),
        serde_json::Value::String("custom".to_owned()),
    );
    let modified_layer = cadmpeg_ir::NativeRecord::new(
        cadmpeg_ir::ids::Identity::new(layer.id().to_owned()).expect("id"),
        layer_fields,
    )
    .expect("modified layer record");
    assert!(
        !crate::presentation::is_default_native_layer(&modified_layer),
        "non-default layer description must not count as default"
    );
    let mut unknown_layer_fields = layer.fields().expect("layer fields");
    unknown_layer_fields.insert("unexpected_field".to_owned(), serde_json::Value::Bool(true));
    let unknown_layer = cadmpeg_ir::NativeRecord::new(
        cadmpeg_ir::ids::Identity::new(layer.id().to_owned()).expect("id"),
        unknown_layer_fields,
    )
    .expect("unknown-field layer record");
    assert!(
        !crate::presentation::is_default_native_layer(&unknown_layer),
        "layer with unknown field must not count as default"
    );

    let pres = &ns.arenas()["object_presentation"][0];
    assert!(
        crate::presentation::is_default_native_presentation(pres),
        "untouched default presentation must count as default"
    );
    let mut pres_fields = pres.fields().expect("presentation fields");
    pres_fields.insert("wire_density".to_owned(), serde_json::Value::from(5_i64));
    let modified_pres = cadmpeg_ir::NativeRecord::new(
        cadmpeg_ir::ids::Identity::new(pres.id().to_owned()).expect("id"),
        pres_fields,
    )
    .expect("modified presentation record");
    assert!(
        !crate::presentation::is_default_native_presentation(&modified_pres),
        "non-default wire_density must not count as default"
    );
    let mut unknown_pres_fields = pres.fields().expect("presentation fields");
    unknown_pres_fields.insert("unexpected_field".to_owned(), serde_json::Value::Bool(true));
    let unknown_pres = cadmpeg_ir::NativeRecord::new(
        cadmpeg_ir::ids::Identity::new(pres.id().to_owned()).expect("id"),
        unknown_pres_fields,
    )
    .expect("unknown-field presentation record");
    assert!(
        !crate::presentation::is_default_native_presentation(&unknown_pres),
        "presentation with unknown field must not count as default"
    );
}

#[test]
fn cylinder_brep_bbox_encloses_control_points() {
    let ir = cadmpeg_test_support::solids::solid_cylinder();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let unjoined = std::collections::BTreeSet::new();
    let compounds = crate::writer::convert::CompoundIndex::new(&ir);
    let (scopes, _) =
        crate::writer::brep_scopes(&ir, &unjoined, crate::writer::Schedule::default());
    let scope = &scopes[0];
    let model = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let mut write = crate::writer::scope_write(
        &ctx,
        &model,
        &compounds,
        scope,
        crate::RhinoArchiveVersion::V8,
        crate::writer::materials::ObjectStyle::default(),
        &std::collections::HashMap::new(),
    )
    .expect("scope_write");
    let (_, built) = write.pieces.pop().expect("piece");
    let (_, _, _, bbox) = built.expect("brep_record");
    let arr = bbox.to_array();
    // solid_cylinder has radius > 0 centered on origin; vertices lie only on seam x = +r, y = 0.
    assert!(arr[0] < 0.0, "expected min_x < 0 for cylinder, got {arr:?}");
    assert!(arr[1] < 0.0, "expected min_y < 0 for cylinder, got {arr:?}");
}
