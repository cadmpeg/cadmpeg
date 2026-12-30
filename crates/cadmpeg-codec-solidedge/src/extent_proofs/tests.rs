// SPDX-License-Identifier: Apache-2.0
//! Extents of synthetic documents against bodies that the tests state.
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::construction::{kinds, Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameEntry, TopoName};
use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle, DraftSet};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, SetSelection, Witness,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, InlineSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::SlopeAngle;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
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
        self.ir.geometry.surfaces.push(Surface::new(
            brep::surface_id(0, index),
            SurfaceGeometry::Solved(surface),
        ));
        let id = brep::face_id(0, index);
        self.ir.geometry.faces.push(Face::new(
            id.clone(),
            brep::shell_id(0, 3),
            brep::surface_id(0, index),
            Sense::Forward,
            FaceLoops::unspecified(Vec::new()),
        ));
        if own {
            let mut names = std::mem::take(&mut self.ir.design.names).into_entries();
            names.insert(
                EntityRef::Face(id.clone()),
                NameEntry {
                    name: Some(face_topo_name(self.feature.clone(), false)),
                    ..NameEntry::new()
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
        self.ir.geometry.curves.push(Curve::new(
            brep::curve_id(0, index),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ));
        self.ir.geometry.edges.push(Edge::new(
            brep::edge_id(0, index),
            EdgeCarrier::Curve(brep::curve_id(0, index)),
        ));
        for face in faces {
            let use_index = self.index();
            let coedge = brep::coedge_id(0, use_index);
            self.ir.geometry.loops.push(Loop {
                id: brep::loop_id(0, use_index),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::single(coedge.clone())),
            });
            self.ir.geometry.coedges.push(Coedge::new(
                coedge.clone(),
                brep::loop_id(0, use_index),
                brep::edge_id(0, index),
                coedge,
                Sense::Forward,
            ));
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

/// A cutout along `+X` whose start and end planes sit at `x = -40` and
/// `x = +40` with normal `+X`.
fn side_cutout() -> Model {
    const YZ: ProfileFrame = ProfileFrame {
        origin: [0.0; 3],
        normal: [1.0, 0.0, 0.0],
        x_axis: [0.0, 1.0, 0.0],
    };
    Model::new(
        limit_plane_document(
            "JMCutoutFunction",
            &YZ,
            &square(),
            [
                ([-0.04, 0.0, 0.0], [1.0, 0.0, 0.0]),
                ([0.04, 0.0, 0.0], [1.0, 0.0, 0.0]),
            ],
        ),
        |operation| matches!(operation, FeatureOperation::Extrude(_)),
    )
}

fn add_draft_face(
    model: &mut Model,
    draft_id: &FeatureId,
    origin: Point3,
    normal: Vector3,
    share_with_cutout: bool,
) -> FaceId {
    let index = model.index();
    let u_axis = *cadmpeg_ir::scalar::reference::ReferenceRule::SOLID_EDGE_TEST_PLANE
        .direction(cadmpeg_ir::scalar::UnitVector3::normalized(normal).unwrap())
        .as_raw();
    let plane = PlaneSurface::try_new(origin, normal, u_axis).unwrap();
    model.ir.geometry.surfaces.push(Surface::new(
        brep::surface_id(0, index),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    let id = brep::face_id(0, index);
    model.ir.geometry.faces.push(Face::new(
        id.clone(),
        brep::shell_id(0, 3),
        brep::surface_id(0, index),
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));
    let name = if share_with_cutout {
        TopoName::Modified {
            feature: draft_id.clone(),
            from: Box::new(face_topo_name(model.feature.clone(), false)),
        }
    } else {
        face_topo_name(draft_id.clone(), false)
    };
    let mut names = std::mem::take(&mut model.ir.design.names).into_entries();
    names.insert(
        EntityRef::Face(id.clone()),
        NameEntry {
            name: Some(name),
            ..NameEntry::new()
        },
    );
    model.ir.design.names = names.into();
    id
}

fn draft_feature(
    id: FeatureId,
    angle_rad: f64,
    neutral_normal: Vector3,
    witness_origins: &[f64],
) -> Feature {
    let picks = witness_origins
        .iter()
        .map(|&x| Picked {
            witness: Some(Witness {
                surface: Some(InlineSurface::Plane(
                    PlaneSurface::try_new(Point3::new(x, 0.0, 0.0), X, Vector3::new(0.0, 1.0, 0.0))
                        .unwrap(),
                )),
                ..Witness::new()
            }),
            ..Picked::new(PickTarget::Native { within: None })
        })
        .collect::<Vec<_>>();
    let draft = Draft {
        sets: vec![DraftSet {
            faces: Some(SetSelection::new(
                Anchor::Input,
                Picks::Named(Members::new(picks).unwrap()),
            )),
            angle: Some(DraftAngle::One(Dimension::Literal(
                SlopeAngle::new(angle_rad).unwrap(),
            ))),
            ..DraftSet::new()
        }],
        neutral: Some(Construction::<kinds::Plane> {
            resolved: Some(PlaneValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                normal: UnitVector3::normalized(neutral_normal).unwrap(),
                x_axis: UnitVector3::normalized(X).unwrap(),
            }),
            ..Construction::default()
        }),
        ..Draft::new()
    };
    Feature::new(
        id,
        FeatureDefinition::new(FeatureOperation::Draft(Box::new(draft))),
    )
}

#[test]
fn drafted_faces_confirm_limit_planes_via_witness_and_hinge() {
    let angle = 3.0_f64.to_radians();
    let draft_id = crate::feature_list::feature_id(900);
    let mut model = side_cutout();
    model
        .ir
        .design
        .features
        .push(draft_feature(draft_id.clone(), angle, UP, &[-40.0, 40.0]));
    let left_n = Vector3::new(-angle.cos(), 0.0, angle.sin());
    let right_n = Vector3::new(angle.cos(), 0.0, angle.sin());
    add_draft_face(
        &mut model,
        &draft_id,
        Point3::new(-40.0, 0.0, 0.0),
        left_n,
        true,
    );
    assert_eq!(model.charged(), ["feature.limit-planes-assumed"]);
    add_draft_face(
        &mut model,
        &draft_id,
        Point3::new(40.0, 0.0, 0.0),
        right_n,
        true,
    );
    assert!(model.charged().is_empty());
}

#[test]
fn mismatched_draft_does_not_confirm_limit_plane() {
    let angle = 3.0_f64.to_radians();
    let wrong_angle = 5.0_f64.to_radians();
    let draft_id = crate::feature_list::feature_id(901);

    for (witness_xs, neutral_n, face_x, face_angle, share, insert_before) in [
        // Wrong witness position.
        (&[-40.0, 42.0][..], UP, 40.0, angle, true, false),
        // Wrong resulting angle.
        (&[-40.0, 40.0][..], UP, 40.0, wrong_angle, true, false),
        // Resulting face misses hinge line.
        (&[-40.0, 40.0][..], UP, 40.5, angle, true, false),
        // Unshared provenance.
        (&[-40.0, 40.0][..], UP, 40.0, angle, false, false),
        // Neutral plane parallel to limit plane (no hinge).
        (&[-40.0, 40.0][..], X, 40.0, angle, true, false),
        // Draft ordered before the extrude.
        (&[-40.0, 40.0][..], UP, 40.0, angle, true, true),
    ] {
        let mut model = side_cutout();
        let feat = draft_feature(draft_id.clone(), angle, neutral_n, witness_xs);
        if insert_before {
            model.ir.design.features.insert(0, feat);
        } else {
            model.ir.design.features.push(feat);
        }
        let left_n = Vector3::new(-angle.cos(), 0.0, angle.sin());
        let right_n = Vector3::new(face_angle.cos(), 0.0, face_angle.sin());
        add_draft_face(
            &mut model,
            &draft_id,
            Point3::new(-40.0, 0.0, 0.0),
            left_n,
            true,
        );
        add_draft_face(
            &mut model,
            &draft_id,
            Point3::new(face_x, 0.0, 0.0),
            right_n,
            share,
        );
        assert_eq!(model.charged(), ["feature.limit-planes-assumed"]);
    }
}
