// SPDX-License-Identifier: Apache-2.0
//! Derived pcurve, seam, and analytic-section decode tests.

use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::closed_cylinder_body;
use crate::test_support::parasolid::closed_edge_sheet;
use crate::test_support::parasolid::sphere_patch_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_line;
use crate::test_support::parasolid::triangle_sheet;
use crate::test_support::parasolid::two_ring_body;
use crate::test_support::parasolid::Triangle;
use crate::SldprtCodec;

const EPS_PARAMETER_E12: f64 = 1.0e-12;
const EPS_PARAMETER_E9: f64 = 1.0e-9;
const EPS_SAME_POINT: f64 = 1.0e-9;

const EPS_POLAR_RADIAL_COMPONENT: f64 = 1.0e-9;

#[test]
fn decode_does_not_report_derived_pcurves_as_stored_geometry_loss() {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("curve-on-surface")));
}

#[test]
fn oblique_cylinder_section_gets_an_exact_polar_harmonic_pcurve() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let mut nodes = closed_edge_sheet(200, [1.0, 0.0, 1.0]);
    nodes
        .cylinder(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0])
        .ellipse(
            200,
            [0.0, 0.0, 0.0],
            [-s, 0.0, s],
            [s, 0.0, s],
            std::f64::consts::SQRT_2,
            1.0,
        );
    let body = nodes.stream_body();
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(decoded.ir().geometry.pcurves.len(), 1);
    assert!(
        matches!(decoded.ir().geometry.pcurves[0].geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::PolarHarmonic(polar_harmonic_pcurve)
                if {
                    let radial_center = polar_harmonic_pcurve.radial_center();
        let radial_cos = polar_harmonic_pcurve.radial_cos();
        let radial_sin = polar_harmonic_pcurve.radial_sin();
                    (polar_harmonic_pcurve.axial_origin().get() == 0.0)
                        && (polar_harmonic_pcurve.axial_sin().get() == 0.0)
                        && (*radial_center == cadmpeg_ir::math::Point2::new(0.0, 0.0)
                            && (radial_cos.u - 1000.0).abs() < EPS_POLAR_RADIAL_COMPONENT
                            && radial_cos.v.abs() < EPS_POLAR_RADIAL_COMPONENT
                            && radial_sin.u.abs() < EPS_POLAR_RADIAL_COMPONENT
                            && (radial_sin.v - 1000.0).abs() < EPS_POLAR_RADIAL_COMPONENT)
                })
    );
    assert!(cadmpeg_ir::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

/// The origin and direction of the first pcurve of `result`, which must be a line.
#[track_caller]
fn first_line_pcurve(
    result: &EditableDecodeResult,
) -> (cadmpeg_ir::math::Point2, cadmpeg_ir::math::Point2) {
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve) =
        result.ir().geometry.pcurves[0].geometry
    else {
        panic!("expected line pcurve");
    };
    (
        *line_pcurve.origin().as_raw(),
        *line_pcurve.direction().as_raw(),
    )
}

#[test]
fn coaxial_cone_circle_preserves_parameter_direction() {
    let (sin_half, cos_half) = std::f64::consts::FRAC_PI_4.sin_cos();
    let mut nodes = closed_edge_sheet(200, [2.0, 0.0, 1.0]);
    nodes
        .cone(
            100,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            1.0,
            sin_half,
            cos_half,
            [1.0, 0.0, 0.0],
        )
        .circle(200, [0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], 2.0);
    let decoded = decode_sheet(&nodes);
    let (origin, direction) = first_line_pcurve(&decoded);
    assert!(origin.u.abs() < EPS_PARAMETER_E12);
    assert!((origin.v - 1000.0).abs() < EPS_PARAMETER_E9);
    assert_eq!(direction, cadmpeg_ir::math::Point2::new(-1.0, 0.0));
    assert!(cadmpeg_ir::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn coaxial_torus_circle_gets_constant_minor_angle_pcurve() {
    let mut nodes = closed_edge_sheet(200, [2.0, 0.0, 1.0]);
    nodes
        .torus(
            100,
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            2.0,
            1.0,
            [1.0, 0.0, 0.0],
        )
        .circle(200, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0);
    let decoded = decode_sheet(&nodes);
    let (origin, direction) = first_line_pcurve(&decoded);
    assert!(origin.u.abs() < EPS_PARAMETER_E12);
    assert!((origin.v - std::f64::consts::FRAC_PI_2).abs() < EPS_PARAMETER_E12);
    assert_eq!(direction, cadmpeg_ir::math::Point2::new(1.0, 0.0));
    assert!(cadmpeg_ir::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_great_circle_pcurve_keeps_its_latitude_within_the_poles() {
    // An octant bounded by three great circles with one vertex on the pole.
    // Each great circle's line pcurve keeps latitude within the poles over
    // the edge's range and meets the edge's vertices.
    let mut cur = Cursor::new(sldprt_with_body(&sphere_patch_body()));
    let result = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut cur, &DecodeOptions::default())
            .unwrap(),
    );
    let geometry = &result.ir().geometry;
    let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(sphere)) =
        geometry.surfaces[0].geometry.solved()
    else {
        panic!("the fixture's support is a sphere");
    };
    let axis = *sphere.frame().axis().as_raw();
    let reference = *sphere.frame().reference().as_raw();
    let binormal = axis.cross(reference);
    let radius = sphere.radius().get();
    let on_sphere = |u: f64, v: f64| {
        let (radial, height) = (radius * v.cos(), radius * v.sin());
        cadmpeg_ir::math::Point3::new(
            radial * (u.cos() * reference.x + u.sin() * binormal.x) + height * axis.x,
            radial * (u.cos() * reference.y + u.sin() * binormal.y) + height * axis.y,
            radial * (u.cos() * reference.z + u.sin() * binormal.z) + height * axis.z,
        )
    };
    let position = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = geometry
            .vertices
            .iter()
            .find(|item| &item.id == vertex)
            .unwrap();
        geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    for coedge in &geometry.coedges {
        let edge = geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        let Some(circle) = geometry
            .curves
            .iter()
            .find(|curve| edge.curve() == Some(&curve.id))
            .and_then(|curve| match &curve.geometry {
                cadmpeg_ir::geometry::CurveGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(circle),
                ) => Some(*circle),
                _ => None,
            })
        else {
            continue;
        };
        let pcurve = geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == coedge.pcurves[0].pcurve)
            .unwrap();
        let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) = pcurve.geometry else {
            panic!("a great circle on its sphere has a line pcurve");
        };
        let (origin, direction) = (*line.origin().as_raw(), *line.direction().as_raw());
        let angle = |vertex: &cadmpeg_ir::ids::VertexId| {
            let offset = position(vertex).vector_from(circle.center().get());
            let reference = *circle.frame().reference().as_raw();
            let binormal = circle.frame().axis().as_raw().cross(reference);
            offset.dot(binormal).atan2(offset.dot(reference))
        };
        // Without a range an edge runs forward along its circle.
        let [first, last] = edge.param_range().map_or_else(
            || {
                let start = angle(&edge.ends.as_ref().unwrap().start);
                let sweep = (angle(&edge.ends.as_ref().unwrap().end) - start)
                    .rem_euclid(std::f64::consts::TAU);
                [start, start + sweep]
            },
            cadmpeg_ir::units::FiniteVector::get,
        );
        for (parameter, vertex) in [
            (first, &edge.ends.as_ref().unwrap().start),
            (last, &edge.ends.as_ref().unwrap().end),
        ] {
            let (u, v) = (
                origin.u + parameter * direction.u,
                origin.v + parameter * direction.v,
            );
            assert!(
                v.abs() <= std::f64::consts::FRAC_PI_2 + EPS_PARAMETER_E12,
                "latitude {v}"
            );
            assert!(on_sphere(u, v).distance(position(vertex)) < EPS_SAME_POINT * radius);
        }
    }
}

/// Decodes the sheet of `nodes`.
fn decode_sheet(
    nodes: &cadmpeg_parasolid::test_support::xt_nodes::XtNodes,
) -> EditableDecodeResult {
    let body = nodes.stream_body();
    EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&body)),
                &DecodeOptions::default(),
            )
            .unwrap(),
    )
}

/// Whether `result` holds an isoparametric NURBS pcurve of geometry `shape` with no provenance.
fn has_isoparametric_pcurve(
    result: &EditableDecodeResult,
    shape: impl Fn(&cadmpeg_ir::geometry::pcurve::PcurveGeometry) -> bool,
) -> bool {
    result.ir().geometry.pcurves.iter().any(|pcurve| {
        pcurve.id.as_str().contains("#nurbs-isoparametric:")
            && !result
                .source_fidelity()
                .annotations
                .provenance
                .contains_key(pcurve.id.as_str())
            && shape(&pcurve.geometry)
    })
}

#[test]
fn nurbs_boundary_curve_gets_isoparametric_pcurve() {
    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(180)
        .with_curves([70, 190, 72])]);
    triangle_line(&mut nodes, 10, origin, 0);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .nurbs_surface(
            180,
            181,
            ([1, 1], [2, 2]),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        )
        .nurbs_curve(
            190,
            191,
            1,
            &[[0.0; 3], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[2, 2],
        );
    let result = decode_sheet(&nodes);
    assert!(has_isoparametric_pcurve(&result, |_| true));
}

#[test]
fn linear_nurbs_surface_boundary_gets_affine_line_pcurve() {
    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(180)
        .with_curves([70, 192, 72])]);
    triangle_line(&mut nodes, 10, origin, 0);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .nurbs_surface(
            180,
            181,
            ([1, 1], [2, 2]),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        )
        .line(190, [0.0; 3], [1.0, 0.0, 0.0])
        .trimmed_curve(192, 190, [[0.0; 3], [1.0, 0.0, 0.0]], [0.0, 1.0]);
    let result = decode_sheet(&nodes);
    assert!(has_isoparametric_pcurve(&result, |geometry| {
        matches!(geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line_pcurve)
        if {
            let direction = line_pcurve.direction().as_raw();
            direction.v == 0.0 && direction.u != 0.0
        })
    }));
    assert_eq!(
        result
            .ir()
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str().ends_with("edge#41"))
            .and_then(cadmpeg_ir::topology::Edge::param_range)
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1000.0])
    );
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn bounded_planar_line_pcurve_keeps_the_curve_parameterization() {
    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).with_curves([70, 192, 72])]);
    triangle_line(&mut nodes, 10, origin, 0);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .line(190, [0.5, 0.0, 0.0], [1.0, 0.0, 0.0])
        .trimmed_curve(192, 190, [[0.0; 3], [1.0, 0.0, 0.0]], [-0.5, 0.5]);
    let body = nodes.stream_body();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(
        result
            .ir()
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id.as_str().ends_with("edge#41"))
            .and_then(cadmpeg_ir::topology::Edge::param_range)
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([-500.0, 500.0])
    );
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn rational_nurbs_surface_row_gets_isoparametric_pcurve() {
    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(180)
        .with_curves([190, 71, 72])]);
    triangle_line(&mut nodes, 10, origin, 1);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .rational_nurbs_surface(
            180,
            181,
            [1, 1],
            [2, 2],
            &[
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 0.5, 0.0, 0.5],
                [1.0, 0.0, 0.0, 1.0],
                [0.5, 0.5, 0.25, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        )
        .rational_nurbs_curve(
            190,
            191,
            1,
            &[[0.0, 0.5, 0.0, 0.5], [0.0, 0.0, 0.0, 1.0]],
            &[0.0, 1.0],
            &[2, 2],
        );
    let result = decode_sheet(&nodes);
    assert!(has_isoparametric_pcurve(&result, |_| true));
}

fn isocurve_admission_source() -> Vec<u8> {
    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin)
        .on_surface(180)
        .with_curves([70, 190, 72])]);
    triangle_line(&mut nodes, 10, origin, 0);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .nurbs_surface(
            180,
            181,
            ([1, 1], [3, 2]),
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.5, 0.0],
                [1.0, 0.5, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 0.5, 1.0], &[0.0, 1.0]],
            [&[2, 1, 2], &[2, 2]],
        )
        .nurbs_curve(
            190,
            191,
            1,
            &[[0.0; 3], [1.0, 0.0, 0.0]],
            &[0.0, 1.0],
            &[2, 2],
        );
    sldprt_with_body(&nodes.stream_body())
}

#[test]
fn geometry_isocurve_route_derives_pcurves() {
    let source = isocurve_admission_source();
    let options = DecodeOptions {
        policy: cadmpeg_core::decode::DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(&source), &options)
        .unwrap();
    assert!(!decoded.ir().geometry.pcurves.is_empty());
}

#[test]
fn closed_cylinder_gets_derived_seam() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let f = sldprt_with_body(&closed_cylinder_body());
    let mut cur = Cursor::new(f);

    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.faces[0].loops.stated().count(), 1);
    assert_eq!(result.ir().geometry.loops[0].coedges().len(), 4);
    assert_eq!(result.ir().geometry.pcurves.len(), 4);
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty()));
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert!(result.ir().geometry.curves.iter().any(|curve| matches!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    )));
}

/// The number of pcurves of each coedge, by loop, of the one face in `body`.
fn pcurve_counts(body: &[u8]) -> Vec<Vec<usize>> {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let geometry = &result.ir().geometry;
    let [face] = geometry.faces.as_slice() else {
        panic!("one face");
    };
    face.loops
        .stated()
        .map(|id| {
            let item = geometry.loops.iter().find(|item| &item.id == id);
            item.expect("a loop of the face")
                .coedges()
                .iter()
                .map(|id| {
                    let coedge = geometry.coedges.iter().find(|item| &item.id == id);
                    coedge.expect("a coedge of the loop").pcurves.len()
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_band_of_a_cone_gets_a_seam_along_its_generator() {
    let (sin_half, cos_half) = std::f64::consts::FRAC_PI_4.sin_cos();
    let axis = [0.0, 0.0, 1.0];
    let band = two_ring_body(2.0, false, |nodes| {
        nodes.cone(
            100,
            [0.0; 3],
            axis,
            1.0,
            sin_half,
            cos_half,
            [1.0, 0.0, 0.0],
        );
    });
    assert_eq!(pcurve_counts(&band), [[1; 4]]);
}

/// The material of a face lies to the left of its coedges, so the two rings of
/// a band run in opposite directions around the axis.
#[test]
fn rings_that_run_the_same_way_get_no_seam() {
    let rings = two_ring_body(1.0, true, |nodes| {
        nodes.cylinder(100, [0.0; 3], [0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0]);
    });
    assert_eq!(pcurve_counts(&rings), [[1], [1]]);
}

#[test]
fn sphere_patch_gets_degenerate_meridian_seam() {
    let mut cur = Cursor::new(sldprt_with_body(&sphere_patch_body()));
    let result = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut cur, &DecodeOptions::default())
            .unwrap(),
    );
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.points.len(), 3);
    assert_eq!(result.ir().geometry.loops[0].coedges().len(), 4);
    assert_eq!(result.ir().geometry.pcurves.len(), 4);
    let geometry = &result.ir().geometry;
    let ends = |id: &cadmpeg_ir::ids::CoedgeId| {
        let coedge = geometry
            .coedges
            .iter()
            .find(|coedge| &coedge.id == id)
            .unwrap();
        let edge = geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap();
        match coedge.sense {
            cadmpeg_ir::topology::Sense::Forward => (
                edge.ends.as_ref().unwrap().start.clone(),
                edge.ends.as_ref().unwrap().end.clone(),
            ),
            cadmpeg_ir::topology::Sense::Reversed => (
                edge.ends.as_ref().unwrap().end.clone(),
                edge.ends.as_ref().unwrap().start.clone(),
            ),
        }
    };
    let ring = geometry.loops[0].coedges();
    for (index, id) in ring.iter().enumerate() {
        let next = &ring[(index + 1) % ring.len()];
        assert_eq!(ends(id).1, ends(next).0, "{id} -> {next}");
    }
    let pole = result
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id.as_str().contains("sphere-seam"))
        .expect("sphere pole pcurve");
    // The ring comes to the pole on the meridian through (0, 1, 0) and leaves
    // it on the one through (1, 0, 0), with the octant on its left.
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(line) = &pole.geometry else {
        panic!("a line at the pole");
    };
    let origin = line.origin().as_raw();
    assert!((origin.u - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    assert_eq!(origin.v, std::f64::consts::FRAC_PI_2);
    assert_eq!(
        *line.direction().as_raw(),
        cadmpeg_ir::math::Point2::new(-1.0, 0.0)
    );
    let [low, high] = pole.parameter_range().expect("a bounded line").get();
    assert_eq!(low, 0.0);
    assert!((high - std::f64::consts::FRAC_PI_2).abs() <= 1.0e-12);
    let seam = result
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| {
            edge.id.as_str().contains("sphere-seam-face")
                && result
                    .source_fidelity()
                    .annotations
                    .exactness()
                    .get(edge.id.as_str())
                    .is_some_and(|note| note.entity() == cadmpeg_ir::Exactness::Derived)
        })
        .expect("sphere seam");
    assert_eq!(
        seam.ends.as_ref().unwrap().start,
        seam.ends.as_ref().unwrap().end
    );
    let curve = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| seam.curve() == Some(&curve.id))
        .expect("sphere seam curve");
    assert!(
        matches!(curve.geometry, cadmpeg_ir::geometry::CurveGeometry::Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Degenerate(degenerate_curve))
        if {
            let point = degenerate_curve.point().get();
            point == cadmpeg_ir::math::Point3::new(0.0, 0.0, 1000.0)
        })
    );
    let vertex = result
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == seam.ends.as_ref().unwrap().start)
        .unwrap();
    let point = result
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id == vertex.point)
        .unwrap();
    assert_eq!(
        [
            point.position().get().x,
            point.position().get().y,
            point.position().get().z
        ],
        [0.0, 0.0, 1000.0]
    );
}

#[test]
fn a_vertexless_b_curve_ring_edge_spans_its_knot_domain() {
    let mut nodes = cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 30, 30, 1, 31, 40, true)
        .fin(31, 1, 1, 1, 1, 30, 40, false)
        .edge(40, 30, 200)
        .plane(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .nurbs_curve(
            200,
            201,
            1,
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
            ],
            &[0.0, 1.0, 2.0, 3.0, 4.0],
            &[2, 1, 1, 1, 2],
        );

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    let edge = &decoded.ir().geometry.edges[0];
    assert_eq!(
        edge.ends.as_ref().unwrap().start,
        edge.ends.as_ref().unwrap().end
    );
    assert_eq!(
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 4.0])
    );
}

#[test]
fn closed_circle_edge_gets_a_derived_seam_vertex() {
    let mut nodes = cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 30, 30, 1, 31, 40, true)
        .fin(31, 1, 1, 1, 1, 30, 40, false)
        .edge(40, 30, 200)
        .plane(100, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .circle(200, [1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.5);
    let body = nodes.stream_body();

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.loops[0].coedges().len(), 1);
    let edge = &decoded.ir().geometry.edges[0];
    assert_eq!(
        edge.ends.as_ref().unwrap().start,
        edge.ends.as_ref().unwrap().end
    );
    let vertex = decoded
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == edge.ends.as_ref().unwrap().start)
        .unwrap();
    let point = decoded
        .ir()
        .geometry
        .points
        .iter()
        .find(|point| point.id == vertex.point)
        .unwrap();
    assert_eq!(
        [
            point.position().get().x,
            point.position().get().y,
            point.position().get().z
        ],
        [1500.0, 2000.0, 0.0]
    );
    assert!(
        matches!(decoded.ir().geometry.pcurves[0].geometry, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Circle(circle_pcurve)
                if {
                    let center = circle_pcurve.center();
        let y_axis = circle_pcurve.y_axis();
                    (circle_pcurve.radius().get() == 500.0)
                        && matches!(y_axis.get(), cadmpeg_ir::math::Point2 { u: 0.0, v: 1.0 })
                        && (*center == cadmpeg_ir::math::Point2::new(1000.0, 2000.0))
                })
    );
    assert!(cadmpeg_ir::validate_neutral(decoded.ir())
        .expect("validate the neutral model")
        .is_ok());
}
