// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::validate::design::fixture::design_findings;
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, ConstructionKind, InputReference,
    InputRole, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
use cadmpeg_ir::test_support::design::{document, id, parameter};

const LINEAR: f64 = 1.0 / 1024.0;

fn construction<K: ConstructionKind>(
    inputs: Vec<ConstructionInput>,
    value: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: value,
        resolved_in: BTreeMap::new(),
    }
}

fn input(
    subject: Subject,
    relation: Relation,
    reference: Option<InputReference>,
    value: Option<ScalarDimension>,
) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole { subject, relation }),
        reference,
        value,
        ..ConstructionInput::new()
    }
}

fn principal(entity: PrincipalEntity) -> InputReference {
    InputReference::Picks(Selection::new(
        Anchor::Input,
        Picks::Named(
            Members::new(vec![Picked::new(PickTarget::Principal {
                entity,
                container: None,
            })])
            .unwrap(),
        ),
    ))
}

fn plane_at(z: f64, normal: [f64; 3]) -> PlaneValue {
    PlaneValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, z)).unwrap(),
        normal: UnitVector3::new(Vector3::new(normal[0], normal[1], normal[2])).unwrap(),
        x_axis: UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    }
}

fn datum(element: DatumElement) -> CadIr {
    let mut ir = document();
    ir.tolerances.linear = PositiveLength::new(LINEAR).unwrap();
    ir.design.features[0].definition.operation =
        FeatureOperation::Datum(Box::new(Datum::new(element)));
    ir
}

fn offset_plane(distance: Dimension<Length>, resolved: PlaneValue) -> Construction<kinds::Plane> {
    construction(
        vec![input(
            Subject::Whole,
            Relation::Offset,
            Some(principal(PrincipalEntity::XyPlane)),
            Some(ScalarDimension::Length(distance)),
        )],
        Some(resolved),
    )
}

fn warnings(ir: &CadIr) -> Vec<String> {
    design_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.severity == Severity::Warning
                && finding.rule.as_str() == "design.construction-misses-input"
        })
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn an_offset_plane_lies_at_its_distance_from_its_reference() {
    let five = || Dimension::Literal(Length::new(5.0).unwrap());
    let offset = |z: f64, normal: [f64; 3]| {
        datum(DatumElement::Plane(offset_plane(
            five(),
            plane_at(z, normal),
        )))
    };
    assert!(warnings(&offset(5.0, [0.0, 0.0, 1.0])).is_empty());
    assert!(warnings(&offset(5.0 + LINEAR, [0.0, 0.0, -1.0])).is_empty());
    assert_eq!(
        warnings(&offset(5.0 + 2.0 * LINEAR, [0.0, 0.0, 1.0])).len(),
        1
    );
    let tilted = [0.0, 0.6, 0.8];
    assert_eq!(warnings(&offset(5.0, tilted)).len(), 1);
}

#[test]
fn a_plane_perpendicular_to_a_line_has_its_normal_along_the_line() {
    let perpendicular = |entity: PrincipalEntity, normal: [f64; 3]| {
        datum(DatumElement::Plane(construction(
            vec![input(
                Subject::Whole,
                Relation::Perpendicular,
                Some(principal(entity)),
                None,
            )],
            Some(plane_at(5.0, normal)),
        )))
    };
    let (along, against) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
    let (tilted, across) = ([0.0, 0.6, 0.8], [0.0, 1.0, 0.0]);
    for normal in [along, against] {
        assert!(warnings(&perpendicular(PrincipalEntity::ZAxis, normal)).is_empty());
    }
    for normal in [tilted, across] {
        assert_eq!(
            warnings(&perpendicular(PrincipalEntity::ZAxis, normal)).len(),
            1
        );
    }
    assert!(warnings(&perpendicular(PrincipalEntity::XyPlane, across)).is_empty());
    assert_eq!(
        warnings(&perpendicular(PrincipalEntity::XyPlane, along)).len(),
        1
    );
}

#[test]
fn a_point_coincides_with_its_built_reference() {
    let at = |z: f64| FinitePoint3::new(Point3::new(1.0, 2.0, z)).unwrap();
    let coincident = |z: f64| {
        let built = AnyConstruction::Point(construction(Vec::new(), Some(at(3.0))));
        datum(DatumElement::Points(vec![construction(
            vec![input(
                Subject::Whole,
                Relation::Coincident,
                Some(InputReference::Built(Box::new(built))),
                None,
            )],
            Some(at(z)),
        )]))
    };
    assert!(warnings(&coincident(3.0)).is_empty());
    assert_eq!(warnings(&coincident(4.0)).len(), 1);
}

#[test]
fn a_plane_meets_its_equation() {
    let real = |value: f64| Dimension::Literal(FiniteReal::new(value).unwrap());
    let equation = |z: f64| {
        datum(DatumElement::Plane(construction(
            vec![input(
                Subject::Whole,
                Relation::Coordinates,
                None,
                Some(ScalarDimension::PlaneEquation {
                    a: real(0.0),
                    b: real(0.0),
                    c: real(2.0),
                    d: Dimension::Literal(Length::new(10.0).unwrap()),
                }),
            )],
            Some(plane_at(z, [0.0, 0.0, 1.0])),
        )))
    };
    assert!(warnings(&equation(5.0)).is_empty());
    assert_eq!(warnings(&equation(6.0)).len(), 1);
}

#[test]
fn a_resolved_in_value_reads_its_configuration() {
    let in_large = |z: f64| {
        let mut plane = offset_plane(
            Dimension::Parameter(id("parameter", "offset")),
            plane_at(5.0, [0.0, 0.0, 1.0]),
        );
        plane
            .resolved_in
            .insert(id("configuration", "large"), plane_at(z, [0.0, 0.0, 1.0]));
        let mut ir = datum(DatumElement::Plane(plane));
        let mut offset = parameter("offset", ValueKind::Quantity(Quantity::LENGTH));
        offset.value = Some(ParameterValue::Number(FiniteReal::new(5.0).unwrap()));
        ir.design.parameters.push(offset);
        let large = ir
            .design
            .configurations
            .iter_mut()
            .find(|configuration| configuration.id.as_str().ends_with("#large"))
            .unwrap();
        large.overrides.parameters.insert(
            id("parameter", "offset"),
            ParameterOverride {
                value: Some(ParameterValue::Number(FiniteReal::new(7.0).unwrap())),
                ..ParameterOverride::new()
            },
        );
        ir
    };
    assert!(warnings(&in_large(7.0)).is_empty());
    let found = warnings(&in_large(5.0));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("resolved_in test:design:configuration#large"));
}

#[test]
fn an_angle_plane_meets_its_angle_in_either_sign_and_its_supplement() {
    let at = |degrees: f64| {
        let normal = [degrees.to_radians().sin(), 0.0, degrees.to_radians().cos()];
        move |angle: f64| {
            datum(DatumElement::Plane(construction(
                vec![input(
                    Subject::Whole,
                    Relation::Angle,
                    Some(principal(PrincipalEntity::XyPlane)),
                    Some(ScalarDimension::Angle(Dimension::Literal(
                        cadmpeg_ir::scalar::Angle::new(angle.to_radians()).unwrap(),
                    ))),
                )],
                Some(plane_at(0.0, normal)),
            )))
        }
    };
    let obtuse = at(110.0);
    for angle in [110.0, -110.0, 70.0, -70.0] {
        assert!(warnings(&obtuse(angle)).is_empty(), "{angle}");
    }
    assert_eq!(warnings(&obtuse(40.0)).len(), 1);
    let acute = at(40.0);
    for angle in [40.0, -40.0, 140.0] {
        assert!(warnings(&acute(angle)).is_empty(), "{angle}");
    }
    assert_eq!(warnings(&acute(110.0)).len(), 1);
}

#[test]
fn a_midway_plane_lies_between_its_reference_planes() {
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let z_faces: Vec<_> = geometry
        .faces
        .iter()
        .filter_map(|face| {
            let surface = geometry.surfaces.iter().find(|s| s.id == face.surface)?;
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry
            else {
                return None;
            };
            (plane.frame().axis().as_raw().z.abs() > 0.9)
                .then(|| (plane.origin().get().z, face.id.clone()))
        })
        .collect();
    assert_eq!(z_faces.len(), 2, "{z_faces:?}");
    let (z_low, z_high) = (
        z_faces[0].0.min(z_faces[1].0),
        z_faces[0].0.max(z_faces[1].0),
    );
    let mid = 0.5 * (z_low + z_high);
    let picks: Vec<Picked> = z_faces
        .into_iter()
        .enumerate()
        .map(|(idx, (_, face_id))| {
            let within = if idx == 0 {
                cadmpeg_ir::test_support::design::feature("extrude")
            } else {
                cadmpeg_ir::test_support::design::feature("fillet")
            };
            let mut pick = Picked::new(PickTarget::Native {
                within: Some(cadmpeg_ir::design::selection::NativeOwner::Feature(within)),
            });
            pick.resolved = Some(vec![EntityRef::Face(face_id)]);
            pick
        })
        .collect();
    let midway = |z: f64, normal: [f64; 3]| {
        let mut ir = datum(DatumElement::Plane(construction(
            vec![input(
                Subject::Whole,
                Relation::Midway,
                Some(InputReference::Picks(Selection::new(
                    Anchor::Current,
                    Picks::Named(Members::new(picks.clone()).unwrap()),
                ))),
                None,
            )],
            Some(plane_at(z, normal)),
        )));
        ir.geometry = geometry.clone();
        ir
    };
    assert!(warnings(&midway(mid, [0.0, 0.0, 1.0])).is_empty());
    assert!(warnings(&midway(mid, [0.0, 0.0, -1.0])).is_empty());
    assert_eq!(warnings(&midway(mid + 0.3, [0.0, 0.0, 1.0])).len(), 1);
    assert_eq!(warnings(&midway(mid, [0.0, 0.6, 0.8])).len(), 1);
}

#[test]
fn an_axis_of_a_conical_face_matches_its_axis() {
    use cadmpeg_ir::design::construction::AxisValue;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::geometry::analytic::ConeSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let mut geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let face_id = geometry.faces[0].id.clone();
    let surface_id = geometry.faces[0].surface.clone();
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
        1.0,
        0.5,
    )
    .unwrap();
    geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == surface_id)
        .unwrap()
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone));
    let mut pick = Picked::new(PickTarget::Native { within: None });
    pick.resolved = Some(vec![EntityRef::Face(face_id)]);
    let axis_of = |dir: [f64; 3]| {
        let mut ir = datum(DatumElement::Axis(construction(
            vec![input(
                Subject::Whole,
                Relation::AxisOf,
                Some(InputReference::Picks(Selection::new(
                    Anchor::Current,
                    Picks::Named(Members::new(vec![pick.clone()]).unwrap()),
                ))),
                None,
            )],
            Some(AxisValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                direction: UnitVector3::new(Vector3::new(dir[0], dir[1], dir[2])).unwrap(),
            }),
        )));
        ir.geometry = geometry.clone();
        ir
    };
    assert!(warnings(&axis_of([0.0, 0.0, 1.0])).is_empty());
    assert_eq!(warnings(&axis_of([1.0, 0.0, 0.0])).len(), 1);
}

#[test]
fn a_center_of_a_conical_face_is_not_compared_to_its_origin() {
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::geometry::analytic::ConeSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let mut geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let face_id = geometry.faces[0].id.clone();
    let surface_id = geometry.faces[0].surface.clone();
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
        1.0,
        0.5,
    )
    .unwrap();
    geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == surface_id)
        .unwrap()
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone));
    let mut pick = Picked::new(PickTarget::Native { within: None });
    pick.resolved = Some(vec![EntityRef::Face(face_id)]);
    let mut ir = datum(DatumElement::Points(vec![construction(
        vec![input(
            Subject::Whole,
            Relation::Center,
            Some(InputReference::Picks(Selection::new(
                Anchor::Current,
                Picks::Named(Members::new(vec![pick]).unwrap()),
            ))),
            None,
        )],
        Some(FinitePoint3::new(Point3::new(9.0, 9.0, 9.0)).unwrap()),
    )]));
    ir.geometry = geometry;
    assert!(warnings(&ir).is_empty());
}

#[test]
fn an_axis_of_a_toroidal_face_matches_its_axis() {
    use cadmpeg_ir::design::construction::AxisValue;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let mut geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let face_id = geometry.faces[0].id.clone();
    let surface_id = geometry.faces[0].surface.clone();
    let torus = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
        1.0,
    )
    .unwrap();
    geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == surface_id)
        .unwrap()
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus));
    let mut pick = Picked::new(PickTarget::Native { within: None });
    pick.resolved = Some(vec![EntityRef::Face(face_id)]);
    let axis_of = |dir: [f64; 3]| {
        let mut ir = datum(DatumElement::Axis(construction(
            vec![input(
                Subject::Whole,
                Relation::AxisOf,
                Some(InputReference::Picks(Selection::new(
                    Anchor::Current,
                    Picks::Named(Members::new(vec![pick.clone()]).unwrap()),
                ))),
                None,
            )],
            Some(AxisValue {
                origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                direction: UnitVector3::new(Vector3::new(dir[0], dir[1], dir[2])).unwrap(),
            }),
        )));
        ir.geometry = geometry.clone();
        ir
    };
    assert!(warnings(&axis_of([0.0, 0.0, 1.0])).is_empty());
    assert_eq!(warnings(&axis_of([1.0, 0.0, 0.0])).len(), 1);
}
