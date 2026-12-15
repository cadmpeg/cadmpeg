// SPDX-License-Identifier: Apache-2.0
//! Sketch construction flags and endpoint records in design (§6.1).

use std::collections::HashSet;

use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityDefinition, EntityRole, PlanarCurve};
use cadmpeg_ir::document::CadIr;

use super::state_zero::{entity, project_read, read_fixture as base_fixture};

fn read_fixture(diameter: f64) -> (CadIr, crate::design_read::DesignRead) {
    let (ir, mut read) = base_fixture(diameter);
    for entity in &mut read.sketch_entities {
        if let Some(id) = &mut entity.native_ref {
            if let Some(key) = id.strip_prefix("native:") {
                *id = format!("synthetic:test:record#{key}");
            }
        }
        for id in &mut entity.endpoint_refs {
            if let Some(key) = id.strip_prefix("native:") {
                *id = format!("synthetic:test:record#{key}");
            }
        }
    }
    (ir, read)
}
use crate::design_read::relations::{SketchConstraintDefinitionInput as Kind, SketchLocus};
use crate::design_read::sketches::{EllipseRadii, SketchEntity, SketchGeometryDefinition};
use cadmpeg_ir::scalar::{Angle, Length};

fn design_entity<'a>(
    ir: &'a CadIr,
    id: &cadmpeg_ir::design::ids::SketchEntityId,
) -> &'a cadmpeg_ir::design::ops::sketch::SketchEntity<cadmpeg_ir::design::ops::sketch::Planar> {
    ir.design
        .sketch_entities
        .iter()
        .find(|entity| &entity.id == id)
        .unwrap()
}

/// A line whose stored record states it is not construction geometry is a
/// design entity that states `false`, and a CADIR write carries the flag; a
/// line whose flag the decoder did not read states none.
#[test]
fn a_read_construction_flag_false_is_stated() {
    let (mut ir, mut read) = read_fixture(10.0);
    let (stated, unread) = (entity("l0"), entity("l1"));
    for model in &mut read.sketch_entities {
        if model.id() == &stated {
            model.read_construction(false);
        }
    }
    project_read(&mut ir, &read, &HashSet::new());
    assert_eq!(design_entity(&ir, &stated).construction, Some(false));
    assert_eq!(design_entity(&ir, &unread).construction, None);
}

/// The ends of a line whose endpoint records no point entity of the sketch
/// carries, as B-rep edges of a sketch store them, are points the design
/// states at those ends; a CADIR write carries the line's endpoint records.
#[test]
fn endpoint_records_without_point_entities_are_stated_as_points() {
    let (mut ir, mut read) = read_fixture(10.0);
    let coincidence = read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| matches!(constraint.definition.kind(), Kind::CoincidentLoci { .. }))
        .unwrap();
    coincidence.native_ref = Some("synthetic:test:record#corner-relation".to_owned());
    let coincidence = coincidence.id.clone();
    read.sketch_entities.retain(|model| {
        !matches!(
            model.geometry.definition(),
            SketchGeometryDefinition::Point { .. }
        )
    });
    project_read(&mut ir, &read, &HashSet::new());
    let (first, second) = (entity("l0"), entity("l1"));
    let shared = ir
        .design
        .sketch_entities
        .iter()
        .filter(|point| {
            point
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("synthetic:test:record#b")
        })
        .collect::<Vec<_>>();
    let [shared] = shared.as_slice() else {
        panic!("one point carries the shared corner: {shared:#?}");
    };
    assert!(matches!(
        shared.definition,
        EntityDefinition::Free(PlanarCurve::Point(position))
            if position.get().u == 50.0 && position.get().v == 0.0
    ));
    assert_eq!(
        shared.roles,
        [
            EntityRole {
                of: first.clone(),
                role: DefiningRole::End,
            },
            EntityRole {
                of: second.clone(),
                role: DefiningRole::Start,
            },
        ]
    );
    assert!(!ir
        .design
        .sketch_constraints
        .iter()
        .any(|constraint| constraint.id == coincidence));
    assert!(ir.design.sketch_constraints.iter().any(|constraint| {
        matches!(
            &constraint.relation,
            cadmpeg_ir::design::ops::sketch::SketchRelation::Distance {
                b: cadmpeg_ir::design::ops::sketch::Operand::Entity(id),
                along: Some(cadmpeg_ir::design::ops::sketch::DistanceAxis::Horizontal),
                ..
            } if id == &shared.id
        )
    }));
}

#[test]
fn a_read_flag_takes_precedence_over_outside_profile_inference() {
    let (mut ir, mut read) = read_fixture(10.0);
    let id = entity("diagonal");
    let model = SketchEntity::new(
        id.clone(),
        read.sketches[0].id.clone(),
        SketchGeometryDefinition::Line {
            start: cadmpeg_ir::math::Point2::new(0.0, 0.0),
            end: cadmpeg_ir::math::Point2::new(50.0, 30.0),
        }
        .try_into()
        .unwrap(),
    )
    .with_read_construction(false);
    read.sketch_entities.push(model);
    project_read(&mut ir, &read, &HashSet::from([id.clone()]));
    assert_eq!(design_entity(&ir, &id).construction, Some(false));
}

#[test]
fn a_bounded_ellipse_carries_its_endpoint_records() {
    let (mut ir, mut read) = read_fixture(10.0);
    let id = entity("ellipse");
    let ellipse = SketchEntity::new(
        id.clone(),
        read.sketches[0].id.clone(),
        SketchGeometryDefinition::Ellipse {
            center: cadmpeg_ir::math::Point2::new(10.0, 10.0),
            major_angle: Angle::new(0.0).unwrap(),
            radii: EllipseRadii {
                major_radius: Length::new(3.0).unwrap(),
                minor_radius: Length::new(2.0).unwrap(),
            },
            bounds: Some([
                Angle::new(0.0).unwrap(),
                Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            ]),
        }
        .try_into()
        .unwrap(),
    )
    .with_endpoint_refs(vec![
        "synthetic:test:record#ellipse-start".into(),
        "synthetic:test:record#ellipse-end".into(),
    ]);
    read.sketch_entities.push(ellipse);
    project_read(&mut ir, &read, &HashSet::new());
    let end = ir
        .design
        .sketch_entities
        .iter()
        .find(|point| {
            point
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("synthetic:test:record#ellipse-end")
        })
        .unwrap();
    assert!(matches!(
        end.definition,
        EntityDefinition::Free(PlanarCurve::Point(position))
            if position.u == 10.0 && position.v == 12.0
    ));
    assert_eq!(
        end.roles,
        [EntityRole {
            of: id.clone(),
            role: DefiningRole::End
        }]
    );
}

#[test]
fn nearby_endpoint_witnesses_share_their_stated_record_at_large_coordinates() {
    use cadmpeg_ir::math::Point2;

    let (mut ir, mut read) = read_fixture(10.0);
    ir.tolerances =
        cadmpeg_ir::units::Tolerances::new(0.000_001, ir.tolerances.angular.get()).unwrap();
    for (key, x) in [
        ("first-witness", 10_000.0),
        ("second-witness", 10_000.000_000_005),
    ] {
        read.sketch_entities.push(
            SketchEntity::new(
                entity(key),
                read.sketches[0].id.clone(),
                SketchGeometryDefinition::Line {
                    start: Point2::new(x, 0.0),
                    end: Point2::new(x, 5.0),
                }
                .try_into()
                .unwrap(),
            )
            .with_endpoint_refs(vec![
                "synthetic:test:record#common-start".into(),
                format!("synthetic:test:record#{key}-end"),
            ]),
        );
    }
    project_read(&mut ir, &read, &HashSet::new());
    let point = ir
        .design
        .sketch_entities
        .iter()
        .find(|point| {
            point
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("synthetic:test:record#common-start")
        })
        .unwrap();
    for key in ["first-witness", "second-witness"] {
        assert!(
            point.roles.contains(&EntityRole {
                of: entity(key),
                role: DefiningRole::Start
            }),
            "{point:#?}"
        );
    }
}

#[test]
fn three_coincident_loci_are_restated_by_their_shared_point() {
    use cadmpeg_ir::math::Point2;

    let (mut ir, mut read) = read_fixture(10.0);
    let third = entity("third-at-corner");
    read.sketch_entities.push(
        SketchEntity::new(
            third.clone(),
            read.sketches[0].id.clone(),
            SketchGeometryDefinition::Line {
                start: Point2::new(50.0, 0.0),
                end: Point2::new(60.0, 0.0),
            }
            .try_into()
            .unwrap(),
        )
        .with_endpoint_refs(vec![
            "synthetic:test:record#b".into(),
            "synthetic:test:record#new-end".into(),
        ]),
    );
    let coincidence = read
        .sketch_constraints
        .iter_mut()
        .find(|constraint| matches!(constraint.definition.kind(), Kind::CoincidentLoci { .. }))
        .unwrap();
    coincidence.definition = Kind::CoincidentLoci {
        loci: vec![
            SketchLocus::End(entity("l0")),
            SketchLocus::Start(entity("l1")),
            SketchLocus::Start(third),
        ],
    }
    .try_into()
    .unwrap();
    project_read(&mut ir, &read, &HashSet::new());
    assert_eq!(design_entity(&ir, &entity("b")).roles.len(), 3);
}

#[test]
fn duplicate_corner_point_prefers_stated_endpoint_of_both_lines() {
    use cadmpeg_ir::math::Point2;

    let (mut ir, mut read) = read_fixture(10.0);
    let extra = entity("duplicate-corner");
    read.sketch_entities.push(
        SketchEntity::new(
            extra.clone(),
            read.sketches[0].id.clone(),
            SketchGeometryDefinition::Point {
                position: Point2::new(50.0, 0.0),
            }
            .try_into()
            .unwrap(),
        )
        .with_native_ref(Some("synthetic:test:record#duplicate-b".to_owned())),
    );
    project_read(&mut ir, &read, &HashSet::new());
    let stated = design_entity(&ir, &entity("b"));
    assert_eq!(
        stated.roles,
        [
            EntityRole {
                of: entity("l0"),
                role: DefiningRole::End,
            },
            EntityRole {
                of: entity("l1"),
                role: DefiningRole::Start,
            },
        ]
    );
    assert!(design_entity(&ir, &extra).roles.is_empty());
}

#[test]
fn duplicate_corner_point_sharing_stated_record_remains_ambiguous() {
    use cadmpeg_ir::math::Point2;

    let (mut ir, mut read) = read_fixture(10.0);
    let ambiguous = entity("ambiguous-corner");
    read.sketch_entities.push(
        SketchEntity::new(
            ambiguous.clone(),
            read.sketches[0].id.clone(),
            SketchGeometryDefinition::Point {
                position: Point2::new(50.0, 0.0),
            }
            .try_into()
            .unwrap(),
        )
        .with_native_ref(Some("synthetic:test:record#b".to_owned())),
    );
    project_read(&mut ir, &read, &HashSet::new());
    assert!(design_entity(&ir, &entity("b")).roles.is_empty());
    assert!(design_entity(&ir, &ambiguous).roles.is_empty());
}
