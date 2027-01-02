// SPDX-License-Identifier: Apache-2.0

use super::add_polygon_hole;
use super::adjacent_quad_sheet;
use super::assert_planar_sheet_round_trip;
use super::planar_tetrahedron;
use super::polygon_sheet;

use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Point;

use super::write_and_decode;
use crate::RhinoArchiveVersion;

#[test]
fn planar_sheet_round_trips_object_attributes() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    ir.geometry.bodies[0].name = Some("named sheet".into());
    ir.geometry.bodies[0].color = Some(
        cadmpeg_ir::topology::Color::new(64.0 / 255.0, 128.0 / 255.0, 1.0, 192.0 / 255.0)
            .expect("valid color"),
    );
    ir.geometry.bodies[0].visible = Some(false);
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        let body = &decoded.ir().geometry.bodies[0];
        assert_eq!(body.name.as_deref(), Some("named sheet"), "{version:?}");
        assert_eq!(body.color, ir.geometry.bodies[0].color, "{version:?}");
        assert_eq!(body.visible, Some(false), "{version:?}");
    }
}

#[test]
fn planar_sheet_with_hole_round_trips_connected_topology() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(4.0, 3.0, 0.0),
        Point3::new(0.0, 3.0, 0.0),
    ]);
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(3.0, 2.0, 0.0),
            Point3::new(3.0, 1.0, 0.0),
        ],
    );
    assert_planar_sheet_round_trip(&ir, 2, 8);
}

#[test]
fn adjacent_planar_faces_round_trip_shared_edge_and_domains() {
    let ir = adjacent_quad_sheet();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1, "{version:?}");
        assert_eq!(
            decoded.ir().geometry.bodies[0].kind,
            cadmpeg_ir::topology::BodyKind::Sheet,
            "{version:?}"
        );
        assert_eq!(decoded.ir().geometry.shells.len(), 1, "{version:?}");
        assert_eq!(decoded.ir().geometry.faces.len(), 2, "{version:?}");
        assert_eq!(decoded.ir().geometry.loops.len(), 2, "{version:?}");
        assert_eq!(decoded.ir().geometry.coedges.len(), 8, "{version:?}");
        assert_eq!(decoded.ir().geometry.edges.len(), 7, "{version:?}");
        assert_eq!(decoded.ir().geometry.vertices.len(), 6, "{version:?}");
        assert!(decoded.ir().geometry.edges.iter().all(|edge| edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
            == Some([2.0, 3.0])));
        let shared = decoded
            .ir()
            .geometry
            .edges
            .iter()
            .find(|edge| {
                decoded
                    .ir()
                    .geometry
                    .coedges
                    .iter()
                    .filter(|coedge| coedge.edge == edge.id)
                    .count()
                    == 2
            })
            .expect("one shared edge");
        let uses = decoded
            .ir()
            .geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == shared.id)
            .collect::<Vec<_>>();
        assert_ne!(uses[0].sense, uses[1].sense);
        assert_eq!(uses[0].radial_next, uses[1].id);
        assert_eq!(uses[1].radial_next, uses[0].id);
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

fn tetrahedron_with_reversed_face() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut ir = planar_tetrahedron();
    let surface = ir.geometry.faces[0].surface.clone();
    let record = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|record| record.id == surface)
        .expect("the face's surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &record.geometry else {
        panic!("a plane");
    };
    let axis = *plane.frame().axis().as_raw();
    let reference = *plane.frame().reference().as_raw();
    record.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            plane.origin().get(),
            cadmpeg_ir::math::Vector3::new(-axis.x, -axis.y, -axis.z),
            reference,
        )
        .expect("a plane frame"),
    ));
    ir.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;
    ir
}

#[test]
fn closed_solid_with_a_reversed_surface_face_decodes_as_one_joined_solid() {
    use cadmpeg_ir::topology::{BodyKind, Sense};

    let ir = tetrahedron_with_reversed_face();
    let (decoded, losses) = super::written(&ir);
    let geometry = &decoded.geometry;
    assert_eq!(geometry.bodies.len(), 1, "{losses:?}");
    assert_eq!(geometry.bodies[0].kind, BodyKind::Solid, "{losses:?}");
    assert_eq!(geometry.faces.len(), 4);
    assert_eq!(geometry.edges.len(), 6);
    assert_eq!(
        geometry
            .faces
            .iter()
            .filter(|face| face.sense == Sense::Reversed)
            .count(),
        1
    );
    for edge in &geometry.edges {
        let uses = geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == edge.id)
            .collect::<Vec<_>>();
        let [first, second] = uses.as_slice() else {
            panic!("edge {} has {} uses", edge.id.as_str(), uses.len());
        };
        assert_ne!(first.sense, second.sense, "{}", edge.id.as_str());
        assert_eq!(first.radial_next, second.id);
        assert_eq!(second.radial_next, first.id);
    }
    let validation =
        cadmpeg_check::validate::validate_neutral(&decoded).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("writer.record-omitted")
                && !loss.contains("writer.edge-unjoined")
                && !loss.contains("writer.body-split")),
        "{losses:?}"
    );
}

#[test]
fn planar_tetrahedron_round_trips_as_closed_solid() {
    let ir = planar_tetrahedron();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1, "{version:?}");
        assert_eq!(
            decoded.ir().geometry.bodies[0].kind,
            cadmpeg_ir::topology::BodyKind::Solid,
            "{version:?}"
        );
        assert_eq!(decoded.ir().geometry.shells.len(), 1, "{version:?}");
        assert_eq!(decoded.ir().geometry.faces.len(), 4, "{version:?}");
        assert_eq!(decoded.ir().geometry.loops.len(), 4, "{version:?}");
        assert_eq!(decoded.ir().geometry.coedges.len(), 12, "{version:?}");
        assert_eq!(decoded.ir().geometry.edges.len(), 6, "{version:?}");
        assert_eq!(decoded.ir().geometry.vertices.len(), 4, "{version:?}");
        for (actual, expected) in decoded.ir().geometry.edges.iter().zip(&ir.geometry.edges) {
            assert_eq!(actual.param_range(), expected.param_range(), "{version:?}");
            assert_eq!(
                decoded
                    .ir()
                    .geometry
                    .coedges
                    .iter()
                    .filter(|coedge| coedge.edge == actual.id)
                    .count(),
                2,
                "{version:?}"
            );
        }
        assert!(decoded
            .ir()
            .geometry
            .coedges
            .iter()
            .all(|coedge| coedge.radial_next != coedge.id));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn multiple_brep_objects_round_trip_in_one_archive() {
    let mut ir = polygon_sheet(&[
        Point3::new(-2.0, 0.0, 0.0),
        Point3::new(-1.0, 0.0, 0.0),
        Point3::new(-1.5, 1.0, 0.0),
    ]);
    let mut adjacent = adjacent_quad_sheet();
    ir.geometry.bodies.append(&mut adjacent.geometry.bodies);
    ir.geometry.regions.append(&mut adjacent.geometry.regions);
    ir.geometry.shells.append(&mut adjacent.geometry.shells);
    ir.geometry.faces.append(&mut adjacent.geometry.faces);
    ir.geometry.loops.append(&mut adjacent.geometry.loops);
    ir.geometry.coedges.append(&mut adjacent.geometry.coedges);
    ir.geometry.edges.append(&mut adjacent.geometry.edges);
    ir.geometry.vertices.append(&mut adjacent.geometry.vertices);
    ir.geometry.points.append(&mut adjacent.geometry.points);
    ir.geometry.surfaces.append(&mut adjacent.geometry.surfaces);
    ir.geometry.curves.append(&mut adjacent.geometry.curves);
    ir.geometry.pcurves.append(&mut adjacent.geometry.pcurves);
    ir.finalize();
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
        assert_eq!(decoded.ir().geometry.bodies.len(), 2, "{version:?}");
        assert_eq!(decoded.ir().geometry.faces.len(), 3, "{version:?}");
        assert_eq!(decoded.ir().geometry.edges.len(), 10, "{version:?}");
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn brep_and_free_geometry_round_trip_in_one_archive() {
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, SurfaceId};
    use cadmpeg_ir::math::Vector3;

    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    ir.geometry.points.push(Point::new(
        PointId::mint("cadir:model:point#free").expect("identity grammar"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(5.0, 6.0, 7.0))
            .expect("a finite position is a point"),
        None,
    ));
    ir.geometry.curves.push(Curve::new(
        CurveId::mint("cadir:model:curve#free").expect("identity grammar"),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(5.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.surfaces.push(Surface::new(
        SurfaceId::mint("cadir:model:surface#free").expect("identity grammar"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.finalize();
    for version in [
        RhinoArchiveVersion::V5,
        RhinoArchiveVersion::V6,
        RhinoArchiveVersion::V7,
        RhinoArchiveVersion::V8,
    ] {
        let (_, decoded) = write_and_decode(&ir, version);
        assert_eq!(decoded.ir().geometry.bodies.len(), 2, "{version:?}");
        assert!(decoded
            .ir()
            .geometry
            .points
            .iter()
            .any(|point| point.position().get() == Point3::new(5.0, 6.0, 7.0)));
        assert!(decoded
            .ir()
            .geometry
            .curves
            .iter()
            .any(|curve| matches!(curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) if { circle_curve.radius().get() == 2.0 })));
        assert!(decoded.ir().geometry.surfaces.iter().any(
            |surface| matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
            if {
                let origin = plane_surface.origin();
                origin.z == 3.0
            })
        ));
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn open_planar_solid_is_written_as_an_open_brep_and_named() {
    let mut ir = adjacent_quad_sheet();
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Solid;
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 1);
    assert_eq!(
        decoded.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
    assert_eq!(decoded.geometry.faces.len(), 2);
    assert!(
        losses
            .iter()
            .any(|loss| loss.starts_with("export/record.invalid")
                && loss.contains("written as an open Brep")),
        "{losses:?}"
    );
}

const EPS_BELOW_WRITE_BOUND: f64 = 1.0e-12;

#[test]
fn sub_resolution_edge_tolerance_is_written_unchanged() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    ir.geometry.edges[0].tolerance = Some(
        cadmpeg_ir::scalar::PositiveLength::new(EPS_BELOW_WRITE_BOUND)
            .expect("positive finite tolerance"),
    );
    let (decoded, _) = super::written(&ir);
    assert!(decoded.geometry.edges.iter().any(|edge| edge
        .tolerance
        .is_some_and(|tolerance| tolerance.get() == EPS_BELOW_WRITE_BOUND)));
}

#[test]
fn planar_solid_orientation_is_translation_and_scale_invariant() {
    use crate::writer::{model::WritableModel, planar_solid_orientation};
    let ir = planar_tetrahedron();
    for (scale, translation) in [(1.0, 0.0), (1.0, 1e8), (1e200, 0.0), (1e-200, 0.0)] {
        let mut model = WritableModel::try_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ir,
            &crate::writer::model::TrimChecks::default(),
            true,
        )
        .unwrap();
        for vertex in &mut model.vertices {
            vertex.point = Point3::new(
                2.0 * scale * vertex.point.x + translation,
                scale * vertex.point.y + translation,
                scale * vertex.point.z + translation,
            );
        }
        assert_eq!(planar_solid_orientation(&model), 1);
        for loop_ in &mut model.loops {
            loop_.coedges.reverse();
        }
        assert_eq!(planar_solid_orientation(&model), 2);
    }
}

/// The two sides of one tilted polygon enclose nothing, whichever vertex each
/// ring starts at.
#[test]
fn a_flat_solid_has_no_orientation() {
    use crate::writer::{model::WritableModel, planar_solid_orientation};
    let ir = planar_tetrahedron();
    let flat = [[0.1, 0.2], [0.7, 0.3], [0.9, 0.8], [0.3, 0.6]]
        .map(|[x, y]| Point3::new(x, y, 0.3 * x + 0.7 * y + 0.1));
    for start in 0..4 {
        let mut model = WritableModel::try_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ir,
            &crate::writer::model::TrimChecks::default(),
            true,
        )
        .unwrap();
        for (index, vertex) in model.vertices.iter_mut().enumerate() {
            vertex.point = flat[(index + start) % 4];
        }
        assert_eq!(planar_solid_orientation(&model), 0, "from vertex {start}");
    }
}

fn adjacent_sheet_with_reversed_face() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let mut ir = adjacent_quad_sheet();
    ir.geometry.surfaces[1].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane frame"),
    ));
    ir.geometry.faces[1].sense = cadmpeg_ir::topology::Sense::Reversed;
    ir
}

fn shared_edge_senses(ir: &cadmpeg_ir::document::CadIr) -> Vec<cadmpeg_ir::topology::Sense> {
    let shared = ir
        .geometry
        .edges
        .iter()
        .find(|edge| {
            ir.geometry
                .coedges
                .iter()
                .filter(|coedge| coedge.edge == edge.id)
                .count()
                == 2
        })
        .expect("the faces share an edge");
    ir.geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == shared.id)
        .map(|coedge| coedge.sense)
        .collect()
}

#[test]
fn reversed_face_of_a_consistent_shell_keeps_its_shared_edge() {
    let ir = adjacent_sheet_with_reversed_face();
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 1, "{losses:?}");
    assert_eq!(decoded.geometry.faces.len(), 2);
    assert_eq!(decoded.geometry.edges.len(), 7);
    assert_eq!(
        decoded
            .geometry
            .faces
            .iter()
            .map(|face| face.sense)
            .collect::<Vec<_>>(),
        [
            cadmpeg_ir::topology::Sense::Forward,
            cadmpeg_ir::topology::Sense::Reversed
        ]
    );
    let senses = shared_edge_senses(&decoded);
    assert_ne!(senses[0], senses[1]);
    let validation =
        cadmpeg_check::validate::validate_neutral(&decoded).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:?}", validation.findings);
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("writer.record-omitted")
                && !loss.contains("writer.edge-unjoined")),
        "{losses:?}"
    );
}

#[test]
fn shared_edge_with_equal_uses_is_written_as_two_edges() {
    use cadmpeg_ir::topology::Sense;

    let mut ir = adjacent_sheet_with_reversed_face();
    let ring = ir.geometry.loops[1]
        .coedges()
        .iter()
        .rev()
        .cloned()
        .collect();
    ir.geometry.loops[1]
        .replace_ring(ring, Vec::new())
        .expect("the reversed ring");
    for coedge in &mut ir.geometry.coedges[4..8] {
        coedge.sense = match coedge.sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
    }
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 2, "{losses:?}");
    assert_eq!(decoded.geometry.faces.len(), 2);
    assert_eq!(decoded.geometry.edges.len(), 8);
    assert!(
        losses.iter().any(|loss| loss
            .contains(crate::loss::RhinoLossCode::WriterEdgeUnjoined.code())
            && loss.contains("cadir:model:edge#adjacent.1")),
        "{losses:?}"
    );
    assert!(
        losses.iter().any(|loss| loss.contains("writer.body-split")),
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
fn shared_edge_whose_uses_are_not_each_others_radial_next_is_written_as_two_edges() {
    let mut ir = adjacent_quad_sheet();
    for index in [1, 7] {
        let coedge = &mut ir.geometry.coedges[index];
        coedge.radial_next = coedge.id.clone();
    }
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 2, "{losses:?}");
    assert_eq!(decoded.geometry.faces.len(), 2);
    assert_eq!(decoded.geometry.edges.len(), 8);
    assert!(
        losses.iter().any(|loss| loss
            .contains(crate::loss::RhinoLossCode::WriterEdgeUnjoined.code())
            && loss.contains("are not each other's radial next")
            && loss.contains("cadir:model:edge#adjacent.1")),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("writer.record-omitted")),
        "{losses:?}"
    );
}

fn adjacent_sheet_with_fin() -> cadmpeg_ir::document::CadIr {
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, SurfaceId, VertexId};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Sense, Vertex};

    let mut ir = adjacent_quad_sheet();
    let shell = ir.geometry.shells[0].id.clone();
    let face = FaceId::mint("cadir:model:face#adjacent.2").expect("identity grammar");
    let loop_id = LoopId::mint("cadir:model:loop#adjacent.2").expect("identity grammar");
    let surface = SurfaceId::mint("cadir:model:surface#adjacent.2").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(1.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .expect("a plane frame"),
        )),
    ));
    ir.geometry.faces.push(Face::new(
        face.clone(),
        shell,
        surface,
        Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
    ));
    let raised = [Point3::new(1.0, 1.0, 1.0), Point3::new(1.0, 0.0, 1.0)];
    for (index, position) in raised.into_iter().enumerate() {
        let point = PointId::mint(format!("cadir:model:point#adjacent.{}", 6 + index))
            .expect("identity grammar");
        ir.geometry.points.push(Point::new(
            point.clone(),
            cadmpeg_ir::scalar::FinitePoint3::new(position).expect("a finite position is a point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(
            VertexId::mint(format!("cadir:model:vertex#adjacent.{}", 6 + index))
                .expect("identity grammar"),
            point,
        ));
    }
    let position = |vertex: usize| match vertex {
        1 => Point3::new(1.0, 0.0, 0.0),
        2 => Point3::new(1.0, 1.0, 0.0),
        _ => raised[vertex - 6],
    };
    for (index, (start, end)) in [(2, 6), (6, 7), (7, 1)].into_iter().enumerate() {
        let (from, to) = (position(start), position(end));
        let delta = Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z);
        let curve = CurveId::mint(format!("cadir:model:curve#adjacent.{}", 7 + index))
            .expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            curve.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(
                        from.x - 2.0 * delta.x,
                        from.y - 2.0 * delta.y,
                        from.z - 2.0 * delta.z,
                    ),
                    delta,
                )
                .expect("a line"),
            )),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint(format!("cadir:model:vertex#adjacent.{start}"))
                    .expect("identity grammar"),
                VertexId::mint(format!("cadir:model:vertex#adjacent.{end}"))
                    .expect("identity grammar"),
            )),
            ..Edge::new(
                EdgeId::mint(format!("cadir:model:edge#adjacent.{}", 7 + index))
                    .expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some([2.0, 3.0]))
                    .expect("an edge carrier"),
            )
        });
    }
    let coedges = (8..12)
        .map(|index| {
            CoedgeId::mint(format!("cadir:model:coedge#adjacent.{index}"))
                .expect("identity grammar")
        })
        .collect::<Vec<_>>();
    for (index, edge) in [1, 7, 8, 9].into_iter().enumerate() {
        ir.geometry.coedges.push(Coedge::new(
            coedges[index].clone(),
            loop_id.clone(),
            EdgeId::mint(format!("cadir:model:edge#adjacent.{edge}")).expect("identity grammar"),
            coedges[index].clone(),
            Sense::Forward,
        ));
    }
    ir.geometry.coedges[7].radial_next = coedges[0].clone();
    ir.geometry.coedges[8].radial_next = ir.geometry.coedges[1].id.clone();
    ir.geometry.loops.push(Loop {
        id: loop_id,
        face,
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).expect("valid loop ring"),
        ),
    });
    ir.finalize();
    ir
}

#[test]
fn edge_with_three_uses_is_written_as_one_edge_for_each_use() {
    let ir = adjacent_sheet_with_fin();
    let (decoded, losses) = super::written(&ir);
    assert_eq!(decoded.geometry.bodies.len(), 3, "{losses:?}");
    assert_eq!(decoded.geometry.faces.len(), 3);
    assert_eq!(decoded.geometry.edges.len(), 12);
    assert!(
        losses.iter().any(|loss| loss
            .contains(crate::loss::RhinoLossCode::WriterEdgeUnjoined.code())
            && loss.contains("three or more uses")
            && loss.contains("cadir:model:edge#adjacent.1")),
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
fn unspecified_hole_loop_listed_before_outer_resolves_by_uv_containment() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(4.0, 3.0, 0.0),
        Point3::new(0.0, 3.0, 0.0),
    ]);
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
            Point3::new(3.0, 2.0, 0.0),
            Point3::new(3.0, 1.0, 0.0),
        ],
    );
    let mut reversed = ir.geometry.faces[0]
        .loops
        .stated()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(reversed.len(), 2);
    reversed.reverse();
    let expected_outer = reversed[1].clone();
    ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(reversed);
    ir.finalize();

    let (_, decoded) = write_and_decode(&ir, RhinoArchiveVersion::V5);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.loops.len(), 2);
    let cadmpeg_ir::topology::FaceLoops::Classified { outer, inner } =
        &decoded.ir().geometry.faces[0].loops
    else {
        panic!("decoded Brep face must classify its loops");
    };
    assert_eq!(inner.len(), 1);
    // The decoded outer loop must be the larger boundary (4×3 rectangle), not
    // the inner hole that was listed first.
    let loop_area = |loop_id: &cadmpeg_ir::ids::LoopId| {
        let lp = decoded
            .ir()
            .geometry
            .loops
            .iter()
            .find(|l| &l.id == loop_id)
            .expect("loop");
        let pts = lp
            .coedges()
            .iter()
            .map(|cid| {
                let c = decoded
                    .ir()
                    .geometry
                    .coedges
                    .iter()
                    .find(|c| &c.id == cid)
                    .expect("coedge");
                let e = decoded
                    .ir()
                    .geometry
                    .edges
                    .iter()
                    .find(|e| e.id == c.edge)
                    .expect("edge");
                let ends = e.ends.as_ref().expect("ends");
                let vid = if c.sense == cadmpeg_ir::topology::Sense::Reversed {
                    &ends.end
                } else {
                    &ends.start
                };
                let v = decoded
                    .ir()
                    .geometry
                    .vertices
                    .iter()
                    .find(|v| &v.id == vid)
                    .expect("vertex");
                let p = decoded
                    .ir()
                    .geometry
                    .points
                    .iter()
                    .find(|p| p.id == v.point)
                    .expect("point")
                    .position()
                    .get();
                [p.x, p.y]
            })
            .collect::<Vec<_>>();
        pts.iter()
            .zip(pts.iter().cycle().skip(1))
            .take(pts.len())
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f64>()
            .abs()
    };
    assert!(
        loop_area(outer) > loop_area(&inner[0]),
        "outer loop ({expected_outer:?}) must enclose the inner loop"
    );
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .expect("validate neutral model")
        .is_ok());
}

#[test]
fn disjoint_unspecified_loops_are_not_assigned_by_list_order() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ]);
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
            Point3::new(3.0, 1.0, 0.0),
            Point3::new(2.0, 1.0, 0.0),
        ],
    );
    let (_, losses) = super::written(&ir);
    assert!(
        losses.iter().any(|loss| {
            loss.contains("cannot be uniquely determined from parameter-space containment")
        }),
        "expected refusal without list-order guess: {losses:?}"
    );
}

#[test]
fn concave_outer_loop_rejects_crossing_inner_unspecified_loop() {
    // L-shaped outer boundary covering [0,4]×[0,4] \ (2,4]×(2,4].
    // The inner rectangle has all four vertices inside the L-shape, but its
    // diagonal edges between (1,3) and (3,1) cross the concave notch.
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(4.0, 2.0, 0.0),
        Point3::new(2.0, 2.0, 0.0),
        Point3::new(2.0, 4.0, 0.0),
        Point3::new(0.0, 4.0, 0.0),
    ]);
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(0.5, 3.0, 0.0),
            Point3::new(1.0, 3.0, 0.0),
            Point3::new(3.0, 1.0, 0.0),
            Point3::new(3.0, 0.5, 0.0),
        ],
    );
    let (_, losses) = super::written(&ir);
    assert!(
        losses.iter().any(|loss| {
            loss.contains("cannot be uniquely determined from parameter-space containment")
        }),
        "expected refusal when inner edge crosses concave notch: {losses:?}"
    );
}

#[test]
fn an_unspecified_loop_that_crosses_itself_gets_no_role() {
    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.0, 10.0, 0.0),
        Point3::new(0.0, 10.0, 0.0),
    ]);
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(2.0, 2.0, 0.0),
            Point3::new(6.0, 6.0, 0.0),
            Point3::new(6.0, 2.0, 0.0),
            Point3::new(2.0, 5.0, 0.0),
        ],
    );
    let (_, losses) = super::written(&ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("crosses itself in parameter space")),
        "expected refusal of the crossing loop: {losses:?}"
    );
}

#[test]
fn unspecified_plane_loop_with_overshooting_endpoint_parameter_resolves() {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::EdgeCarrier;

    // For each of these intervals, IEEE-754 `start + (end - start) * (16.0 / 16.0)`
    // rounds 1 ULP past `end`, so unguarded uniform sampling leaves the curve domain.
    for [start, end] in [
        [0.309_233_961_369_433_2_f64, 0.930_011_158_563_252_1],
        [-0.317_284_630_309_970_67, -0.013_291_727_459_917_033],
    ] {
        assert!(
            start + (end - start) * (16.0_f64 / 16.0) > end,
            "interval [{start}, {end}] must reproduce the 1-ULP overshoot"
        );
        let mut ir = polygon_sheet(&[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(4.0, 3.0, 0.0),
            Point3::new(0.0, 3.0, 0.0),
        ]);
        let curve_id = ir.geometry.edges[0].curve().expect("curve").clone();
        let nurbs = NurbsCurve::from_lanes(
            1,
            vec![start, start, end, end],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(4.0, 0.0, 0.0)],
            None,
            false,
        )
        .expect("degree-1 NURBS");
        ir.geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id == curve_id)
            .expect("curve record")
            .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
        ir.geometry.edges[0].carrier =
            EdgeCarrier::new(Some(curve_id), Some([start, end])).expect("carrier");
        add_polygon_hole(
            &mut ir,
            &[
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(1.0, 2.0, 0.0),
                Point3::new(3.0, 2.0, 0.0),
                Point3::new(3.0, 1.0, 0.0),
            ],
        );
        let mut reversed = ir.geometry.faces[0]
            .loops
            .stated()
            .cloned()
            .collect::<Vec<_>>();
        reversed.reverse();
        ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(reversed);
        ir.finalize();

        let (decoded, losses) = super::written(&ir);
        assert_eq!(
            decoded.geometry.faces.len(),
            1,
            "[{start}, {end}]: {losses:?}"
        );
        let cadmpeg_ir::topology::FaceLoops::Classified { inner, .. } =
            &decoded.geometry.faces[0].loops
        else {
            panic!("decoded face must classify its loops");
        };
        assert_eq!(inner.len(), 1);
    }
}

#[test]
fn unclassifiable_unspecified_loop_face_omits_only_that_face() {
    let mut ir = adjacent_quad_sheet();
    add_polygon_hole(
        &mut ir,
        &[
            Point3::new(5.0, 0.0, 0.0),
            Point3::new(6.0, 0.0, 0.0),
            Point3::new(6.0, 1.0, 0.0),
            Point3::new(5.0, 1.0, 0.0),
        ],
    );
    let (decoded, losses) = super::written(&ir);
    assert_eq!(
        decoded.geometry.faces.len(),
        1,
        "valid sibling face must still be written: {losses:?}"
    );
    assert_eq!(
        decoded.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
    assert!(
        losses.iter().any(|loss| {
            loss.contains("cadir:model:face#adjacent.0")
                && loss.contains("cannot be uniquely determined from parameter-space containment")
        }),
        "expected per-face omission loss: {losses:?}"
    );
}

#[test]
fn periodic_band_resolves_multi_coedge_and_v_spanning_rings() {
    use cadmpeg_ir::geometry::{
        nurbs::{NurbsCurve, NurbsSurface},
        pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata},
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
        SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
        LoopRing, PcurveUse, Region, Sense, Shell, Vertex,
    };

    let build_band = |v_spanning: bool, segments: usize| {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let body = BodyId::mint("cadir:model:body#band").expect("id");
        let region = RegionId::mint("cadir:model:region#band").expect("id");
        let shell = ShellId::mint("cadir:model:shell#band").expect("id");
        let face = FaceId::mint("cadir:model:face#band").expect("id");
        let surface = SurfaceId::mint("cadir:model:surface#band").expect("id");
        // Mildly curved non-planar bicubic-free bilinear-plus-bump patch over [0, 1] x [0, 1].
        let poles = vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(0.5, 0.0, 0.5), Point3::new(0.5, 1.0, 0.5)],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        ];
        let nurbs = NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(poles, None),
            false,
        )
        .expect("surface");
        let eval_surface = |u: f64, v: f64| {
            let p = cadmpeg_ir::eval::decode::nurbs_surface_point(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &nurbs,
                u,
                v,
            )
            .expect("point");
            p.get()
        };
        let high_loop = LoopId::mint("cadir:model:loop#high").expect("id");
        let low_loop = LoopId::mint("cadir:model:loop#low").expect("id");
        let mut next_edge = 0_usize;
        for (loop_id, fixed) in [(high_loop.clone(), 0.75_f64), (low_loop.clone(), 0.25_f64)] {
            let mut coedges = Vec::new();
            let mut vertex_ids = Vec::new();
            for s in 0..segments {
                let param = f64::from(u32::try_from(s).expect("u32"))
                    / f64::from(u32::try_from(segments).expect("u32"));
                let (u, v) = if v_spanning {
                    (fixed, param)
                } else {
                    (param, fixed)
                };
                let pid =
                    PointId::mint(format!("cadir:model:point#b.{next_edge}.{s}")).expect("id");
                let vid =
                    VertexId::mint(format!("cadir:model:vertex#b.{next_edge}.{s}")).expect("id");
                ir.geometry.points.push(Point::new(
                    pid.clone(),
                    cadmpeg_ir::scalar::FinitePoint3::new(eval_surface(u, v)).expect("finite"),
                    None,
                ));
                ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
                vertex_ids.push(vid);
            }
            for s in 0..segments {
                let t0 = f64::from(u32::try_from(s).expect("u32"))
                    / f64::from(u32::try_from(segments).expect("u32"));
                let t1 = f64::from(u32::try_from(s + 1).expect("u32"))
                    / f64::from(u32::try_from(segments).expect("u32"));
                let (uv0, uv1) = if v_spanning {
                    (Point2::new(fixed, t0), Point2::new(fixed, t1))
                } else {
                    (Point2::new(t0, fixed), Point2::new(t1, fixed))
                };
                let dir = if v_spanning {
                    Point2::new(0.0, 1.0)
                } else {
                    Point2::new(1.0, 0.0)
                };
                let origin = if v_spanning {
                    Point2::new(fixed, 0.0)
                } else {
                    Point2::new(0.0, fixed)
                };
                let cid = CurveId::mint(format!("cadir:model:curve#b.{next_edge}")).expect("id");
                let eid = EdgeId::mint(format!("cadir:model:edge#b.{next_edge}")).expect("id");
                let ceid = CoedgeId::mint(format!("cadir:model:coedge#b.{next_edge}")).expect("id");
                let pcid = PcurveId::mint(format!("cadir:model:pcurve#b.{next_edge}")).expect("id");
                let p0 = eval_surface(uv0.u, uv0.v);
                let p1 = eval_surface(uv1.u, uv1.v);
                let mid = eval_surface(0.5 * (uv0.u + uv1.u), 0.5 * (uv0.v + uv1.v));
                let ctrl_mid = Point3::new(
                    2.0 * mid.x - 0.5 * (p0.x + p1.x),
                    2.0 * mid.y - 0.5 * (p0.y + p1.y),
                    2.0 * mid.z - 0.5 * (p0.z + p1.z),
                );
                let curve = NurbsCurve::from_lanes(
                    2,
                    vec![t0, t0, t0, t1, t1, t1],
                    vec![p0, ctrl_mid, p1],
                    None,
                    false,
                )
                .expect("edge curve");
                ir.geometry.curves.push(Curve::new(
                    cid.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                ));
                ir.geometry.edges.push(Edge {
                    ends: Some(EdgeEnds::new(
                        vertex_ids[s].clone(),
                        vertex_ids[(s + 1) % segments].clone(),
                    )),
                    ..Edge::new(
                        eid.clone(),
                        EdgeCarrier::new(Some(cid), Some([t0, t1])).expect("carrier"),
                    )
                });
                ir.geometry.pcurves.push(Pcurve {
                    id: pcid.clone(),
                    geometry: PcurveGeometry::Line(
                        LinePcurve::try_new(origin, dir).expect("line pcurve"),
                    ),
                    metadata: PcurveMetadata::general(
                        None,
                        cadmpeg_ir::scalar::FiniteVector::new([t0, t1]),
                        None,
                    ),
                });
                let mut coedge = Coedge::new(
                    ceid.clone(),
                    loop_id.clone(),
                    eid,
                    ceid.clone(),
                    Sense::Forward,
                );
                coedge.pcurves = vec![PcurveUse::new(pcid)];
                ir.geometry.coedges.push(coedge);
                coedges.push(ceid);
                next_edge += 1;
            }
            ir.geometry.loops.push(Loop {
                id: loop_id,
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("ring")),
            });
        }
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        ));
        ir.geometry.faces.push(Face::new(
            face.clone(),
            shell.clone(),
            surface,
            Sense::Forward,
            // Intentionally list the high-parameter ring first.
            FaceLoops::unspecified(vec![high_loop, low_loop]),
        ));
        ir.geometry
            .shells
            .push(Shell::new(shell.clone(), region.clone()));
        ir.geometry
            .regions
            .push(Region::new(region, body.clone(), vec![shell]));
        ir.geometry.bodies.push(Body::new(body, BodyKind::Sheet));
        ir.finalize();
        ir
    };

    for (label, v_spanning, segments) in [
        ("u-spanning 2-coedge rings", false, 2),
        ("v-spanning 1-coedge rings", true, 1),
        ("v-spanning 2-coedge rings", true, 2),
    ] {
        let ir = build_band(v_spanning, segments);
        let model = crate::writer::model::WritableModel::try_new(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ir,
            &crate::writer::model::TrimChecks::default(),
            true,
        )
        .unwrap_or_else(|err| panic!("{label}: {err}"));
        let outer_loop = model.faces[0].loops[0];
        assert_eq!(
            model.loops[outer_loop].source.id.as_str(),
            "cadir:model:loop#low",
            "{label}: lower-parameter ring must be ordered first as outer"
        );
        assert_eq!(
            model.loops[outer_loop].role,
            crate::writer::model::ResolvedLoopRole::Outer,
            "{label}"
        );
    }
}

#[test]
fn off_plane_nurbs_edge_projected_into_plane_is_refused() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(2.0, 2.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    let curve = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 5.0),
            Point3::new(2.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("nurbs curve");
    let curve_id = ir.geometry.edges[0].curve().expect("curve").clone();
    if let Some(c) = ir.geometry.curves.iter_mut().find(|c| c.id == curve_id) {
        c.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    }
    ir.geometry.edges[0].carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([0.0, 1.0])).expect("carrier");
    for coedge in &mut ir.geometry.coedges {
        if coedge.edge == ir.geometry.edges[0].id {
            coedge.pcurves.clear();
        }
    }
    let err = crate::writer::model::WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    )
    .err()
    .expect("off-plane edge must be refused when projected into plane");
    assert!(
        err.to_string().contains("leaves its planar face"),
        "unexpected error: {err}"
    );
}

#[test]
fn slightly_off_plane_nurbs_edge_within_binding_allowance_is_accepted() {
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut ir = polygon_sheet(&[
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(2.0, 2.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
    ]);
    ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(1.0e-6).expect("linear");
    let curve = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 5.0e-5),
            Point3::new(2.0, 0.0, 0.0),
        ],
        None,
        false,
    )
    .expect("nurbs curve");
    let curve_id = ir.geometry.edges[0].curve().expect("curve").clone();
    if let Some(c) = ir.geometry.curves.iter_mut().find(|c| c.id == curve_id) {
        c.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
    }
    ir.geometry.edges[0].carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([0.0, 1.0])).expect("carrier");
    for coedge in &mut ir.geometry.coedges {
        if coedge.edge == ir.geometry.edges[0].id {
            coedge.pcurves.clear();
        }
    }
    if let Err(err) = crate::writer::model::WritableModel::try_new(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &crate::writer::model::TrimChecks::default(),
        true,
    ) {
        panic!("edge within binding_allowance must be accepted: {err}");
    }
}
