use super::{assert_owned_loci_refusal, project_native_marker_with_policy};

#[test]
fn planar_native_marker_refuses_nesting_limit() {
    assert_owned_loci_refusal(project_native_marker_with_policy);
}

/// A marker relation of a feature whose linked point is an entity of a
/// second sketch, as the unbound marker sketch of a feature that stays bound
/// to its stream sketch.
fn project_marker_with_foreign_point(
    kind: crate::records::SketchRelationKind,
) -> Vec<crate::design_read::relations::SketchConstraint> {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink, SketchInputLinks};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    let (sketch, feature, mut lane) = super::planar_fixture();
    lane.relation_instances.clear();
    let mut relation =
        SketchInputEntity::new("relation", "lane", 0, 0, SketchInputKind::Relation(kind));
    relation.feature_ref = Some("feature".into());
    relation.links = SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 3,
            entity_ref: "point".into(),
        }],
    );
    lane.sketch_entities = vec![
        relation,
        SketchInputEntity::new("point", "lane", 1, 1, SketchInputKind::Point),
    ];
    let mut point = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#other-point").unwrap(),
        SketchId::mint("synthetic:test:id#other-sketch").unwrap(),
        SketchGeometry::try_from(SketchGeometryDefinition::Point {
            position: cadmpeg_ir::math::Point2::new(1.0, 2.0),
        })
        .unwrap(),
    );
    point.native_ref = Some("point".into());
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let mut constraints = Vec::new();
    super::project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        &[point],
        &[],
        &[lane],
    )
    .unwrap();
    constraints
}

#[test]
fn a_marker_relation_names_no_entity_of_another_sketch() {
    use crate::design_read::relations::SketchConstraintDefinitionInput;
    use crate::records::SketchRelationKind;

    for kind in [SketchRelationKind::OffsetEdge, SketchRelationKind::Fixed] {
        let constraints = project_marker_with_foreign_point(kind);
        let [constraint] = constraints.as_slice() else {
            panic!("one constraint for {kind:?}: {constraints:?}");
        };
        assert_eq!(constraint.sketch.as_str(), "synthetic:test:id#sketch");
        let SketchConstraintDefinitionInput::Native {
            entities, operands, ..
        } = constraint.definition.kind()
        else {
            panic!("a native relation for {kind:?}: {constraint:?}");
        };
        assert!(entities.is_empty(), "{entities:?}");
        assert_eq!(operands.len(), 1);
    }
}
