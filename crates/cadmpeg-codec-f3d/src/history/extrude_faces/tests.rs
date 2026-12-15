// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::face_resolve::tests::start_geometry_fixture;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::Target;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignExtrudeFaceEncoding;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::{distance, extrusion, travel as travel_of};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Face;

const LINEAR_TOLERANCE: f64 = 1.0e-9;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

struct Fixture {
    scope: DesignParameterScope,
    sketch: Sketch,
    group: DesignConstructionOperandGroup,
    operand: DesignFaceOperand,
    faces: Vec<Face>,
    surfaces: Vec<Surface>,
    travel: ExtrudeTravel,
    targets: Targets,
}

fn plane(surface: &Surface, z: f64) -> Surface {
    Surface {
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        ..surface.clone()
    }
}

/// An extrusion that starts at the faces of a group whose operand names the
/// face 10, at 2. Where the operand names candidates, the model also holds the
/// face 11, at 7; a nested operand names none, so the model holds one face.
fn fixture(nested: bool) -> Fixture {
    let (mut operand, mut group, mut faces) = start_geometry_fixture();
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::SelectedStart,
        usage: DesignExtrudeFaceRole::Start,
    };
    let mut other = faces[0].clone();
    other.id = FaceId::mint("f3d:brep:entity#11").unwrap();
    other.surface = cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#other").unwrap();
    let blank = |id: &cadmpeg_ir::ids::SurfaceId| Surface {
        id: id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    };
    let mut surfaces = vec![plane(&blank(&faces[0].surface), 2.0)];
    if !nested {
        surfaces.push(plane(&blank(&other.surface), 7.0));
    }
    if !nested {
        operand.recipe_references.clear();
        operand.candidate_faces = vec![faces[0].id.clone(), other.id.clone()];
    }
    if !nested {
        faces.push(other);
    }
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:id#start-sketch").unwrap(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: Vec::new(),
        native_ref: None,
    };
    let mut travel = travel_of(
        DesignExtrudeOperation::NewBody,
        TravelSides::One(distance(1.0)),
    );
    travel.start = TravelStart::Faces {
        group: group.id.clone(),
        offset: 0.0,
    };
    Fixture {
        scope: DesignParameterScope::empty("f3d:test:scope#100", DesignFeatureKind::Extrude, 100),
        sketch,
        group,
        operand,
        faces,
        surfaces,
        travel,
        targets: Targets::new(),
    }
}

impl Fixture {
    fn end(&mut self) {
        self.group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::Faces,
            usage: DesignExtrudeFaceRole::Termination,
        };
        self.travel.start = TravelStart::ProfilePlane;
        self.travel.sides = TravelSides::One(self.faces_end());
    }

    fn faces_end(&self) -> TravelEnd {
        TravelEnd::Faces {
            group: self.group.id.clone(),
            offset: 0.0,
        }
    }

    fn bind(&mut self) {
        let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(self.sketch.id.clone()));
        bind(
            &[extrusion(&self.scope, profile, self.travel.clone())],
            std::slice::from_ref(&self.sketch),
            &mut Inputs {
                resolution: ExtrudeFaceResolution {
                    faces: &self.faces,
                    surfaces: &self.surfaces,
                    groups: std::slice::from_ref(&self.group),
                    operands: std::slice::from_mut(&mut self.operand),
                    linear_tolerance: LINEAR_TOLERANCE,
                    angular_tolerance: ANGULAR_TOLERANCE,
                },
                targets: &self.targets,
                histories: &[],
                scope_histories: &HashMap::new(),
            },
        )
        .unwrap();
    }

    /// The faces that the operand of the group states.
    fn resolved(&self) -> Vec<FaceId> {
        self.operand
            .resolved_face_slots
            .iter()
            .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
            .chain(self.operand.resolved_active_face.clone())
            .collect()
    }

    fn bound(&self, face: usize) -> Vec<FaceId> {
        vec![self.faces[face].id.clone()]
    }
}

#[test]
fn extrude_start_binds_operand_face() {
    let mut fixture = fixture(false);
    fixture.bind();
    assert_eq!(fixture.resolved(), fixture.bound(0));
    assert_eq!(fixture.operand.resolved_face_slots, [10]);
}

#[test]
fn extrude_start_binds_coincident_selected_face() {
    let mut fixture = fixture(true);
    fixture.bind();
    assert_eq!(fixture.resolved(), fixture.bound(0));
    assert_eq!(
        fixture.operand.resolved_active_face,
        Some(fixture.faces[0].id.clone())
    );
}

#[test]
fn extrude_start_that_an_operand_selects_is_kept() {
    let mut fixture = fixture(false);
    fixture.operand.candidate_faces = vec![fixture.faces[1].id.clone()];
    fixture.bind();
    assert!(fixture.resolved().is_empty());
    assert!(fixture.operand.resolved_face_slots.is_empty());
}

#[test]
fn extrude_target_face_binds_resolved_face() {
    let mut fixture = fixture(false);
    fixture.end();
    fixture.bind();
    assert_eq!(fixture.resolved(), fixture.bound(1));
    assert_eq!(fixture.operand.resolved_face_slots, [11]);
}

#[test]
fn extrude_target_face_of_the_second_side_lies_against_the_profile_normal() {
    let mut fixture = fixture(false);
    fixture.end();
    fixture.travel.sides = TravelSides::Two(distance(1.0), fixture.faces_end());
    fixture.bind();
    assert!(fixture.resolved().is_empty());
    fixture.travel.reversed = Some(true);
    fixture.bind();
    assert_eq!(fixture.resolved(), fixture.bound(1));
}

#[test]
fn extrude_target_face_that_the_caps_select_is_kept() {
    let mut fixture = fixture(false);
    fixture.end();
    let target = |group: &DesignConstructionOperandGroup, face| Target {
        group: group.id.clone(),
        face,
    };
    let scope = fixture.scope.id.clone();
    let capped = target(&fixture.group, Some((6, 10)));
    fixture.targets = Targets::from([(scope.clone(), capped)]);
    fixture.bind();
    assert!(fixture.resolved().is_empty());
    fixture.targets = Targets::from([(scope, target(&fixture.group, None))]);
    fixture.bind();
    assert_eq!(fixture.resolved(), fixture.bound(1));
}

#[test]
fn extrude_start_resolved_far_cap_survives_coincidence_binding() {
    let mut fixture = fixture(false);
    let far = fixture.faces[1].id.clone();
    fixture.operand.candidate_faces = vec![far.clone()];
    let before = selected_limit(
        &fixture.scope,
        &fixture.group,
        std::slice::from_ref(&fixture.operand),
    )
    .unwrap();
    assert!(matches!(&before, FaceSelection::Resolved { faces, .. } if faces == &[far]));
    fixture.bind();
    let after = selected_limit(
        &fixture.scope,
        &fixture.group,
        std::slice::from_ref(&fixture.operand),
    )
    .unwrap();
    assert_eq!(after, before);
    assert!(fixture.resolved().is_empty());
}

#[test]
fn extrude_start_unresolved_far_cap_does_not_select_coincident_near_cap() {
    let mut fixture = fixture(false);
    let (operand, _, _) = start_geometry_fixture();
    fixture.operand = operand;
    fixture.bind();
    assert!(fixture.resolved().is_empty());
    assert!(matches!(
        selected_limit(
            &fixture.scope,
            &fixture.group,
            std::slice::from_ref(&fixture.operand),
        )
        .unwrap(),
        FaceSelection::Native(_)
    ));
}
