// SPDX-License-Identifier: Apache-2.0
//! Extents of synthetic documents against bodies that the tests state.
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Sense,
};
use cadmpeg_ir::CadIr;

use super::charge_unproved;
use crate::brep;
use crate::face_names::face_topo_name;
use crate::test_support::{
    decode, dressup_document, limit_plane_document, square, Dress, HoleProps, Member2d,
    ProfileFrame, Slot,
};

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0; 3],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};
const DOWN: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: -1.0,
};
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

/// A decoded document with one feature under test, to which a test adds the
/// faces of a final body.
struct Model {
    ir: CadIr,
    feature: FeatureId,
    next: u32,
}

impl Model {
    fn new(document: Vec<u8>, tested: fn(&FeatureOperation) -> bool) -> Self {
        let ir = decode(document).ir().clone();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| tested(&feature.definition.operation))
            .unwrap()
            .id
            .clone();
        Self {
            ir,
            feature,
            next: 100,
        }
    }

    fn index(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    /// Adds a face on `surface` that the tested feature made when `own`.
    fn face(&mut self, own: bool, surface: SolvedSurfaceGeometry) -> FaceId {
        let index = self.index();
        self.ir.geometry.surfaces.push(Surface {
            id: brep::surface_id(0, index),
            geometry: SurfaceGeometry::Solved(surface),
            source_object: None,
        });
        let id = brep::face_id(0, index);
        self.ir.geometry.faces.push(Face {
            id: id.clone(),
            shell: brep::shell_id(0, 3),
            surface: brep::surface_id(0, index),
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        if own {
            let mut names = std::mem::take(&mut self.ir.design.names).into_entries();
            names.insert(
                EntityRef::Face(id.clone()),
                NameEntry {
                    name: Some(face_topo_name(self.feature.clone(), false)),
                    native: None,
                },
            );
            self.ir.design.names = names.into();
        }
        id
    }

    fn plane(&mut self, own: bool, z: f64, normal: Vector3) -> FaceId {
        let plane = PlaneSurface::try_new(
            Point3::new(3.0, 5.0, z),
            normal,
            Vector3::new(0.0, 1.0, 0.0),
        );
        self.face(own, SolvedSurfaceGeometry::Plane(plane.unwrap()))
    }

    /// Adds the wall of a hole of radius 2 about the vertical axis through
    /// `at`.
    fn wall(&mut self, at: [f64; 2]) -> FaceId {
        let wall = CylinderSurface::try_new(Point3::new(at[0], at[1], 40.0), DOWN, X, 2.0);
        self.face(true, SolvedSurfaceGeometry::Cylinder(wall.unwrap()))
    }

    /// Adds a circular edge at the height `z` that joins `faces`.
    fn rim(&mut self, at: [f64; 2], z: f64, faces: [&FaceId; 2]) {
        let index = self.index();
        let circle = CircleCurve::try_new(Point3::new(at[0], at[1], z), DOWN, X, 2.0).unwrap();
        self.ir.geometry.curves.push(Curve {
            id: brep::curve_id(0, index),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            parameter_range: None,
            source_object: None,
        });
        self.ir.geometry.edges.push(Edge {
            id: brep::edge_id(0, index),
            carrier: EdgeCarrier::Curve(brep::curve_id(0, index)),
            ends: None,
            tolerance: None,
        });
        for face in faces {
            let use_index = self.index();
            let coedge = brep::coedge_id(0, use_index);
            self.ir.geometry.loops.push(Loop {
                id: brep::loop_id(0, use_index),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::single(coedge.clone())),
            });
            self.ir.geometry.coedges.push(Coedge {
                id: coedge.clone(),
                owner_loop: brep::loop_id(0, use_index),
                edge: brep::edge_id(0, index),
                radial_next: coedge,
                sense: Sense::Forward,
                pcurves: Vec::new(),
                use_curve: None,
            });
        }
    }

    fn charged(&self) -> Vec<String> {
        let mut losses = Vec::new();
        charge_unproved(&self.ir, &mut losses);
        losses
            .iter()
            .map(|loss| loss.code.local_code().to_owned())
            .collect()
    }
}

/// A cutout from the plane z = -3 to the plane z = 4.
fn cutout() -> Model {
    Model::new(
        limit_plane_document(
            "JMCutoutFunction",
            &XY,
            &square(),
            [
                ([0.0, 0.0, -0.003], [0.0, 0.0, 1.0]),
                ([0.5, 0.0, 0.004], [0.0, 0.0, -1.0]),
            ],
        ),
        |operation| matches!(operation, FeatureOperation::Extrude(_)),
    )
}

const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

#[test]
fn faces_of_the_feature_on_both_limit_planes_confirm_the_limits() {
    let mut model = cutout();
    assert_eq!(model.charged(), ["feature.limit-planes-assumed"]);
    model.plane(true, -3.0, UP);
    assert_eq!(model.charged(), ["feature.limit-planes-assumed"]);
    model.plane(true, 4.0, UP);
    assert!(model.charged().is_empty());
}

#[test]
fn a_face_that_is_not_the_feature_or_not_on_the_plane_confirms_no_limit() {
    let tilted = Vector3::new(1.0e-3, 0.0, 1.0).unit().unwrap();
    for (own, z, normal) in [(false, 4.0, UP), (true, 4.01, UP), (true, 4.0, tilted)] {
        let mut model = cutout();
        model.plane(true, -3.0, UP);
        model.plane(own, z, normal);
        assert_eq!(model.charged(), ["feature.limit-planes-assumed"]);
    }
}

const HOLES: [[f64; 2]; 2] = [[10.0, 5.0], [20.0, 5.0]];

/// A hole of extent kind 14 that drills down at each of [`HOLES`].
fn hole() -> Model {
    let props = HoleProps {
        kind: 0,
        diameter: 0.004,
        head_diameter: 0.0,
        head_depth: 0.0,
        sink_degrees: 0.0,
        depth: 0.0,
        thread_depth: 0.0,
        thread: None,
        tap_drill: None,
    };
    Model::new(
        dressup_document(
            "JMHoleFunction",
            Some((
                &XY,
                &HOLES.map(|[x, y]| Member2d::Hole([x / 1000.0, y / 1000.0])),
            )),
            &[
                (96, Dress::Props(props)),
                (208, Dress::Value(Slot::Double(14.0))),
                (236, Dress::Value(Slot::Double(1.0))),
            ],
        ),
        |operation| matches!(operation, FeatureOperation::Hole(_)),
    )
}

#[test]
fn walls_from_the_profile_plane_to_the_next_face_confirm_the_extent() {
    let mut model = hole();
    let top = model.plane(false, 0.0, UP);
    let bottom = model.plane(false, -6.0, UP);
    for at in HOLES {
        assert_eq!(model.charged(), ["feature.hole-extent-assumed"]);
        let wall = model.wall(at);
        model.rim(at, 0.0, [&top, &wall]);
        model.rim(at, -6.0, [&wall, &bottom]);
    }
    assert!(model.charged().is_empty());
}

#[test]
fn a_countersink_inside_the_hole_does_not_end_it() {
    let mut model = hole();
    let top = model.plane(false, 0.0, UP);
    let bottom = model.plane(false, -6.0, UP);
    for at in HOLES {
        let cone = ConeSurface::try_new(
            Point3::new(at[0], at[1], -1.0),
            UP,
            X,
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        );
        let sink = model.face(true, SolvedSurfaceGeometry::Cone(cone.unwrap()));
        let wall = model.wall(at);
        model.rim(at, 0.0, [&top, &sink]);
        model.rim(at, -1.0, [&sink, &wall]);
        model.rim(at, -6.0, [&wall, &bottom]);
    }
    assert!(model.charged().is_empty());
}

#[test]
fn walls_that_do_not_run_to_one_next_face_leave_the_extent_assumed() {
    let through_two_walls: fn(&mut Model, [f64; 2]) = |model, at| {
        for (start, end) in [(0.0, -6.0), (-10.0, -16.0)] {
            let [near, far] = [start, end].map(|z| model.plane(false, z, UP));
            let wall = model.wall(at);
            model.rim(at, start, [&near, &wall]);
            model.rim(at, end, [&wall, &far]);
        }
    };
    let blind: fn(&mut Model, [f64; 2]) = |model, at| {
        let top = model.plane(false, 0.0, UP);
        let floor = model.plane(true, -6.0, UP);
        let wall = model.wall(at);
        model.rim(at, 0.0, [&top, &wall]);
        model.rim(at, -6.0, [&wall, &floor]);
    };
    let below_the_profile: fn(&mut Model, [f64; 2]) = |model, at| {
        let [near, far] = [-2.0, -6.0].map(|z| model.plane(false, z, UP));
        let wall = model.wall(at);
        model.rim(at, -2.0, [&near, &wall]);
        model.rim(at, -6.0, [&wall, &far]);
    };
    let above_the_profile: fn(&mut Model, [f64; 2]) = |model, at| {
        let [near, far] = [0.0, 6.0].map(|z| model.plane(false, z, UP));
        let wall = model.wall(at);
        model.rim(at, 0.0, [&near, &wall]);
        model.rim(at, 6.0, [&wall, &far]);
    };
    for build in [
        through_two_walls,
        blind,
        below_the_profile,
        above_the_profile,
    ] {
        let mut model = hole();
        for at in HOLES {
            build(&mut model, at);
        }
        assert_eq!(model.charged(), ["feature.hole-extent-assumed"]);
    }
}
