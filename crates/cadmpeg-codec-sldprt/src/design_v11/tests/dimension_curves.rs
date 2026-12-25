// SPDX-License-Identifier: Apache-2.0
//! Circles the decoder builds from a dimension record (open item DI-83). One
//! that repeats a stored circle or arc, or that no cylinder of the solid
//! lies on and whose center lies on a stored curve of its radius, is left
//! out and its dimension names that curve; one no relation names is left
//! out; another is construction unless a cylinder of the solid lies on it.

use cadmpeg_core::serde_erase::json;
use std::collections::HashSet;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};

use super::state_zero::{entity, project_read, read_fixture, set_read_profiles};
use super::{assert_no_design_findings, noted};
use crate::design_read::relations::SketchConstraintDefinitionInput as Kind;
use crate::design_read::sketches::{
    SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry, SketchPlacement,
};
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};
use std::ops::{Deref, DerefMut};

const DIAMETER: &str = "sldprt:model:sketch-constraint#test:4";
const NATIVE: &str = "sldprt:model:sketch-constraint#test:3";
const NATIVE_DISTANCE: &str = "sldprt:model:sketch-constraint#test:2";

struct Fixture {
    ir: CadIr,
    read: DesignRead,
}

impl Deref for Fixture {
    type Target = CadIr;
    fn deref(&self) -> &CadIr {
        &self.ir
    }
}
impl DerefMut for Fixture {
    fn deref_mut(&mut self) -> &mut CadIr {
        &mut self.ir
    }
}

fn project(
    fixture: &mut Fixture,
    outside: &HashSet<cadmpeg_ir::design::ids::SketchEntityId>,
) -> (
    cadmpeg_ir::design::ops::swept::Extrude,
    super::super::typed::Typed<'static>,
) {
    project_read(&mut fixture.ir, &fixture.read, outside)
}

fn with_dimension_circle(center: [f64; 2], radius: f64) -> Fixture {
    let (ir, read) = read_fixture(2.0 * radius);
    let mut fixture = Fixture { ir, read };
    push_built(&mut fixture, "built", 2, center, radius);
    let diameter = fixture
        .read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| constraint.id.as_str() == DIAMETER)
        .unwrap();
    let Kind::Diameter { parameter, .. } = diameter.definition.kind().clone() else {
        panic!("expected diameter")
    };
    diameter.definition = Kind::Diameter {
        entity: entity("built"),
        parameter,
    }
    .try_into()
    .unwrap();
    set_read_profiles(
        &mut fixture.read,
        &[
            &[("l0", false), ("l1", false), ("l2", false), ("l3", false)],
            &[("hole", false)],
        ],
    );
    fixture
}

fn push_geometry(
    fixture: &mut Fixture,
    key: &str,
    construction: bool,
    geometry: Geometry,
    geometry_ref: Option<String>,
) {
    let item = SketchEntity::new(
        entity(key),
        fixture.read.sketches[0].id.clone(),
        SketchGeometry::try_from(geometry).unwrap(),
    )
    .with_construction(construction)
    .with_geometry_ref(geometry_ref);
    fixture.read.sketch_entities.push(item);
}

fn push_built(fixture: &mut Fixture, key: &str, relation: u32, center: [f64; 2], radius: f64) {
    push_geometry(
        fixture,
        key,
        false,
        Geometry::Circle {
            center: Point2::new(center[0], center[1]),
            radius: Length::new(radius).unwrap(),
        },
        Some(format!(
            "sldprt:feature-input:relation-instance#test:{relation}"
        )),
    );
}

fn name_by_native(fixture: &mut Fixture, constraint: &str, key: &str) {
    let native = fixture
        .read
        .sketch_constraints
        .iter_mut()
        .find(|candidate| candidate.id.as_str() == constraint)
        .unwrap();
    let mut kind = native.definition.kind().clone();
    let Kind::Native { entities, .. } = &mut kind else {
        panic!("expected native relation")
    };
    *entities = vec![entity(key)];
    native.definition = kind.try_into().unwrap();
}

fn construction(ir: &CadIr, key: &str) -> Option<bool> {
    ir.design
        .sketch_entities
        .iter()
        .find(|candidate| candidate.id == entity(key))
        .unwrap()
        .construction
}

fn in_design(ir: &CadIr, key: &str) -> bool {
    ir.design
        .sketch_entities
        .iter()
        .any(|candidate| candidate.id == entity(key))
}

fn relation(ir: &CadIr, id: &str) -> serde_json::Value {
    ir.design
        .sketch_constraints
        .iter()
        .find(|constraint| constraint.id.as_str() == id)
        .map(|constraint| json::to_value(&constraint.relation).unwrap())
        .unwrap()
}

fn dimensioned(ir: &CadIr) -> String {
    relation(ir, DIAMETER)["value"]["of"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn relation_names(ir: &CadIr, id: &str, key: &str) -> bool {
    relation(ir, id)
        .to_string()
        .contains(&format!("\"{}\"", entity(key).as_str()))
}

fn entry(key: &str, text: &str) -> String {
    format!("{} ({text})", entity(key).as_str())
}

#[track_caller]
fn assert_entry(message: &str, key: &str, text: &str) {
    assert!(message.contains(&entry(key, text)), "{message}");
}

fn note(typed: &super::super::typed::Typed<'_>) -> String {
    let note = typed
        .dimension_circles
        .as_ref()
        .expect("the built circles are reported");
    assert_eq!(
        note.code,
        SldprtLossCode::DesignSketchDimensionCircle.kind()
    );
    assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    note.message.clone()
}

fn cylinder(key: &str, origin: [f64; 3], axis: [f64; 3], radius: f64) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("sldprt:test:surface#{key}")).unwrap(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(axis[0], axis[1], axis[2]),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )),
        source_object: None,
    }
}

#[test]
fn a_dimension_circle_on_a_stored_circle_is_left_out_for_it() {
    let mut ir = with_dimension_circle([25.0, 15.0], 5.0 + 4.0e-9);
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert!(!in_design(&ir, "built"));
    assert_eq!(construction(&ir, "hole"), None);
    assert_eq!(dimensioned(&ir), entity("hole").as_str());
    assert!(
        typed.dimension_circles.is_none(),
        "one stored curve states the circle the dimension names: {:?}",
        typed.dimension_circles
    );
    assert!(noted(
        &typed.operation_notes(),
        SldprtLossCode::DesignExtrudeProfileDiffers
    )
    .is_none());
    assert_no_design_findings(&ir);
}

#[test]
fn a_dimension_circle_centered_on_a_stored_circle_is_left_out_for_it() {
    let mut ir = with_dimension_circle([30.0, 15.0], 5.0);
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert!(!in_design(&ir, "built"));
    assert_eq!(dimensioned(&ir), entity("hole").as_str());
    let message = note(&typed);
    assert_entry(
        &message,
        "built",
        &format!(
            "its center lies on {}, of its radius; left out; the dimension {DIAMETER} \
                 names that curve",
            entity("hole").as_str()
        ),
    );
    assert_no_design_findings(&ir);
}

fn push_arc(ir: &mut Fixture) {
    push_geometry(
        ir,
        "arc",
        true,
        Geometry::Arc {
            center: Point2::new(10.0, 10.0),
            radius: Length::new(3.0).unwrap(),
            start_angle: Angle::new(0.0).unwrap(),
            end_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        },
        None,
    );
}

#[test]
fn a_dimension_circle_at_an_arc_end_names_the_arc_and_one_off_the_arc_stays() {
    let mut ir = with_dimension_circle([13.0, 10.0], 3.0);
    push_arc(&mut ir);
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert!(!in_design(&ir, "built"));
    assert_eq!(dimensioned(&ir), entity("arc").as_str());
    assert!(note(&typed).contains(&format!("its center lies on {}", entity("arc").as_str())));

    let mut ir = with_dimension_circle([7.0, 10.0], 3.0);
    push_arc(&mut ir);
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    let message = note(&typed);
    assert_entry(
        &message,
        "built",
        "no face of the solid lies on it; construction",
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_dimension_circle_on_two_carriers_stays_construction() {
    let mut ir = with_dimension_circle([30.0, 15.0], 5.0);
    push_geometry(
        &mut ir,
        "ring",
        true,
        Geometry::Circle {
            center: Point2::new(35.0, 15.0),
            radius: Length::new(5.0).unwrap(),
        },
        None,
    );
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    assert!(note(&typed).contains(&entry(
        "built",
        "no face of the solid lies on it; construction"
    )));
}

#[test]
fn a_dimension_circle_no_face_lies_on_is_construction_and_its_unnamed_twin_is_left_out() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    push_built(&mut ir, "twin", 9, [40.0, 10.0], 3.0);
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    assert!(!in_design(&ir, "twin"));
    let message = note(&typed);
    for expected in [
        entry(
            "built",
            "no stored curve of its sketch has its radius and no face of the solid lies on it, \
             so the profile lacks the circle its dimension measures; construction",
        ),
        entry(
            "twin",
            "no stored curve of its sketch has its radius and no face of the solid lies on it; \
             left out; no relation names it",
        ),
    ] {
        assert!(message.contains(&expected), "{message}");
    }
    assert!(noted(
        &typed.operation_notes(),
        SldprtLossCode::DesignExtrudeProfileDiffers
    )
    .is_none());
    assert_no_design_findings(&ir);
}

#[test]
fn a_dimension_circle_repeating_an_earlier_one_is_construction() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    push_built(&mut ir, "again", 9, [10.0, 10.0], 3.0);
    name_by_native(&mut ir, NATIVE, "again");
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "again"), Some(true));
    assert!(note(&typed).contains(&entry(
        "again",
        &format!("it repeats {}; construction", entity("built").as_str())
    )));
}

#[test]
fn a_dimension_circle_repeating_a_witnessed_one_is_construction() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    push_built(&mut ir, "again", 9, [10.0, 10.0], 3.0);
    name_by_native(&mut ir, NATIVE, "again");
    ir.geometry
        .surfaces
        .push(cylinder("bore", [10.0, 5.0, -10.0], [0.0, -1.0, 0.0], 3.0));
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), None);
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    assert_eq!(construction(&ir, "again"), Some(true));
    let message = note(&typed);
    assert_entry(
        &message,
        "again",
        &format!("it repeats {}; construction", entity("built").as_str()),
    );
    assert!(
        !message.contains(&format!("{} (", entity("built").as_str())),
        "{message}"
    );
}

#[test]
fn a_dimension_circle_another_relation_names_stays_construction() {
    let mut ir = with_dimension_circle([25.0, 15.0], 5.0);
    name_by_native(&mut ir, NATIVE, "built");
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    let message = note(&typed);
    assert_entry(
        &message,
        "built",
        &format!(
            "it repeats {}; construction; the relation {NATIVE} names it and does not move \
                 to that curve",
            entity("hole").as_str()
        ),
    );
}

#[test]
fn a_native_distance_moves_to_the_curve_its_circle_repeats() {
    let mut ir = with_dimension_circle([25.0, 15.0], 5.0);
    name_by_native(&mut ir, NATIVE_DISTANCE, "built");
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert!(!in_design(&ir, "built"));
    assert_eq!(dimensioned(&ir), entity("hole").as_str());
    assert!(relation_names(&ir, NATIVE_DISTANCE, "hole"));
    assert!(!relation_names(&ir, NATIVE_DISTANCE, "built"));
    assert!(
        typed.dimension_circles.is_none(),
        "one stored curve states the circle both dimensions name: {:?}",
        typed.dimension_circles
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_native_distance_keeps_a_circle_centered_on_a_stored_curve() {
    let mut ir = with_dimension_circle([30.0, 15.0], 5.0);
    name_by_native(&mut ir, NATIVE_DISTANCE, "built");
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    assert!(relation_names(&ir, NATIVE_DISTANCE, "built"));
    let message = note(&typed);
    assert_entry(
        &message,
        "built",
        &format!(
            "its center lies on {}, of its radius; construction; the relation \
                 {NATIVE_DISTANCE} names it and does not move to that curve",
            entity("hole").as_str()
        ),
    );
    assert_no_design_findings(&ir);
}

#[test]
fn a_cylinder_keeps_a_circle_centered_on_a_stored_curve_but_not_a_repeat() {
    let mut ir = with_dimension_circle([30.0, 15.0], 5.0);
    ir.geometry
        .surfaces
        .push(cylinder("bore", [30.0, 5.0, -15.0], [0.0, -1.0, 0.0], 5.0));
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), None);
    assert_eq!(dimensioned(&ir), entity("built").as_str());
    assert!(
        typed.dimension_circles.is_none(),
        "{:?}",
        typed.dimension_circles
    );

    let mut ir = with_dimension_circle([25.0, 15.0], 5.0);
    ir.geometry
        .surfaces
        .push(cylinder("bore", [25.0, 5.0, -15.0], [0.0, -1.0, 0.0], 5.0));
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert!(!in_design(&ir, "built"));
    assert_eq!(dimensioned(&ir), entity("hole").as_str());
    assert!(
        typed.dimension_circles.is_none(),
        "the stored circle states the curve the dimension names: {:?}",
        typed.dimension_circles
    );
}

#[test]
fn a_dimension_circle_repeating_two_arcs_names_the_first() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    push_arc(&mut ir);
    push_geometry(
        &mut ir,
        "arc2",
        true,
        Geometry::Arc {
            center: Point2::new(10.0, 10.0),
            radius: Length::new(3.0).unwrap(),
            start_angle: Angle::new(std::f64::consts::PI).unwrap(),
            end_angle: Angle::new(1.5 * std::f64::consts::PI).unwrap(),
        },
        None,
    );
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert!(!in_design(&ir, "built"));
    assert_eq!(dimensioned(&ir), entity("arc").as_str());
    let message = note(&typed);
    assert_entry(
        &message,
        "built",
        &format!(
            "it repeats {}, the first of 2 such curves on one carrier; left out; the \
                 dimension {DIAMETER} names that curve",
            entity("arc").as_str()
        ),
    );
}

#[test]
fn a_construction_dimension_circle_is_not_reported() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    let built = ir
        .read
        .sketch_entities
        .iter_mut()
        .find(|candidate| candidate.id() == &entity("built"))
        .unwrap();
    built.construction = true;
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert!(
        typed.dimension_circles.is_none(),
        "{:?}",
        typed.dimension_circles
    );
}

#[test]
fn a_dimension_circle_in_an_unplaced_sketch_is_construction() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    ir.read.sketches[0].placement = SketchPlacement::Unresolved {};
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), Some(true));
    assert!(note(&typed).contains(&entry(
        "built",
        "its sketch has no resolved frame to compare with the solid; construction"
    )));
}

#[test]
fn a_dimension_arc_stays_as_decoded() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    let built = ir
        .read
        .sketch_entities
        .iter_mut()
        .find(|candidate| candidate.id() == &entity("built"))
        .unwrap();
    built.geometry = SketchGeometry::try_from(Geometry::Arc {
        center: Point2::new(10.0, 10.0),
        radius: Length::new(3.0).unwrap(),
        start_angle: Angle::new(0.0).unwrap(),
        end_angle: Angle::new(std::f64::consts::PI).unwrap(),
    })
    .unwrap();
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), None);
    assert!(
        typed.dimension_circles.is_none(),
        "{:?}",
        typed.dimension_circles
    );
}

#[test]
fn a_dimension_circle_on_a_coaxial_cylinder_stays() {
    let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
    ir.geometry
        .surfaces
        .push(cylinder("hole", [10.0, 5.0, -10.0], [0.0, -1.0, 0.0], 3.0));
    let (_, typed) = project(&mut ir, &HashSet::new());
    assert_eq!(construction(&ir, "built"), None);
    assert!(
        typed.dimension_circles.is_none(),
        "{:?}",
        typed.dimension_circles
    );
    let notes = typed.operation_notes();
    let note = noted(&notes, SldprtLossCode::DesignExtrudeProfileDiffers)
        .expect("the hole the stored profile leaves out is reported");
    assert!(
        note.message
            .contains("missing region, the pick leaves out a region of the stored profile"),
        "{}",
        note.message
    );
}

#[test]
fn a_cylinder_off_the_dimension_circle_witnesses_nothing() {
    for surface in [
        cylinder("wide", [10.0, 5.0, -10.0], [0.0, -1.0, 0.0], 3.5),
        cylinder("beside", [11.0, 5.0, -10.0], [0.0, -1.0, 0.0], 3.0),
        cylinder("tilted", [10.0, 0.0, -10.0], [0.0, -0.8, 0.6], 3.0),
    ] {
        let mut ir = with_dimension_circle([10.0, 10.0], 3.0);
        let key = surface.id.as_str().to_owned();
        ir.geometry.surfaces.push(surface);
        project(&mut ir, &HashSet::new());
        assert_eq!(construction(&ir, "built"), Some(true), "{key}");
    }
}

#[test]
fn a_construction_dimension_circle_closes_no_state_zero_loop() {
    let mut ir = with_dimension_circle([10.0, 25.0], 3.0);
    push_geometry(
        &mut ir,
        "chord",
        false,
        Geometry::Line {
            start: Point2::new(0.0, 25.0),
            end: Point2::new(50.0, 25.0),
        },
        None,
    );
    let outside = ["l0", "l1", "l2", "l3"]
        .into_iter()
        .map(entity)
        .collect::<HashSet<_>>();
    project(&mut ir, &outside);
    assert_eq!(construction(&ir, "built"), Some(true));
    for key in ["l0", "l1", "l2", "l3"] {
        assert_eq!(construction(&ir, key), None, "{key}");
    }
}
