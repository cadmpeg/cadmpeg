//! Evaluated-geometry matching and locus-fallback tests.

use super::super::resolved_marker_locus;
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::{SketchInputKind, SketchRelationKind};
use crate::resolved_features::transforms::tests::marker;
use crate::resolved_features::typed_relations::marker_relation_contradicts_geometry;
use crate::test_support::sketch_records::marker_links;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use std::collections::HashMap;

#[test]
fn binary_relations_require_matching_evaluated_geometry() {
    use SketchRelationKind::{
        Collinear, Concentric, Coradial, Equal, Parallel, Perpendicular, Tangent,
    };
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entity = |id: &str, geometry| {
        SketchEntity::new(SketchEntityId::mint(id).unwrap(), sketch.clone(), geometry)
    };
    let horizontal = entity(
        "synthetic:test:id#horizontal",
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(4.0, 0.0),
        })
        .unwrap(),
    );
    let parallel = entity(
        "synthetic:test:id#parallel",
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 2.0),
            end: Point2::new(4.0, 2.0),
        })
        .unwrap(),
    );
    let perpendicular = entity(
        "synthetic:test:id#perpendicular",
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(0.0, 4.0),
        })
        .unwrap(),
    );
    let collinear = entity(
        "synthetic:test:id#collinear",
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(6.0, 0.0),
            end: Point2::new(10.0, 0.0),
        })
        .unwrap(),
    );
    let circle = |id: &str, u, v, radius| {
        entity(
            id,
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(u, v),
                radius: Length::new(radius).unwrap(),
            })
            .unwrap(),
        )
    };
    let first_circle = circle("synthetic:test:id#first-circle", 0.0, 2.0, 2.0);
    let equal_circle = circle("synthetic:test:id#equal-circle", 4.0, 2.0, 2.0);
    let concentric_circle = circle("synthetic:test:id#concentric-circle", 0.0, 2.0, 1.0);
    let coradial_circle = circle("synthetic:test:id#coradial-circle", 0.0, 2.0, 2.0);
    let unrelated_circle = circle("synthetic:test:id#unrelated-circle", 8.0, 8.0, 3.0);

    let contradicted = |kind, first: &SketchEntity, second: &SketchEntity| {
        let entities = [first.clone(), second.clone()];
        let [first, second] = [first.id().clone(), second.id().clone()];
        let definition = match kind {
            Parallel => SketchConstraintDefinitionInput::Parallel { first, second },
            Perpendicular => SketchConstraintDefinitionInput::Perpendicular { first, second },
            Collinear => SketchConstraintDefinitionInput::Collinear { first, second },
            Equal => SketchConstraintDefinitionInput::Equal { first, second },
            Concentric => SketchConstraintDefinitionInput::Concentric { first, second },
            Tangent => SketchConstraintDefinitionInput::Tangent { first, second },
            Coradial => SketchConstraintDefinitionInput::Coradial { first, second },
            other => panic!("{other:?} is not a relation of two entities"),
        };
        marker_relation_contradicts_geometry(&definition, &entities)
    };
    for (kind, first, second) in [
        (Parallel, &horizontal, &parallel),
        (Perpendicular, &horizontal, &perpendicular),
        (Collinear, &horizontal, &collinear),
        (Equal, &first_circle, &equal_circle),
        (Concentric, &first_circle, &concentric_circle),
        (Coradial, &first_circle, &coradial_circle),
        (Tangent, &horizontal, &first_circle),
        (Tangent, &first_circle, &equal_circle),
    ] {
        assert!(!contradicted(kind, first, second), "{kind:?}");
    }
    for kind in [
        Parallel,
        Perpendicular,
        Collinear,
        Equal,
        Concentric,
        Tangent,
        Coradial,
    ] {
        assert!(
            contradicted(kind, &horizontal, &unrelated_circle),
            "{kind:?}"
        );
    }
}

#[test]
fn point_handle_does_not_inherit_a_constraint_sibling_locus() {
    let mut point = marker("point", None);
    point.links = marker_links(0, &[(0, "relation")]);
    let mut relation = marker("relation", None);
    relation.reclassify(SketchInputKind::Relation(SketchRelationKind::Distance));
    relation.links = marker_links(0, &[(1, point.id()), (3, "known")]);
    let known = marker("known", None);
    let markers = HashMap::from([
        (point.id(), &point),
        (relation.id(), &relation),
        (known.id(), &known),
    ]);
    let loci = HashMap::from([(
        known.id().to_string(),
        vec![SketchLocus::Start(
            SketchEntityId::mint("synthetic:test:id#line").unwrap(),
        )],
    )]);

    assert_eq!(resolved_marker_locus(point.id(), &markers, &loci,), None);
}
