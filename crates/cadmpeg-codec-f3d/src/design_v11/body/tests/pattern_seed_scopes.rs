// SPDX-License-Identifier: Apache-2.0
//! The features that the seed records of a pattern name.

use super::*;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::Member;

#[test]
fn a_seed_record_of_a_listed_scope_seeds_that_feature() {
    let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
    seed.try_edit(|draft| draft.history_state_id = Some(3))
        .unwrap();
    let id = crate::record_ids::neutral_feature_id(&seed);
    let holder = crate::record_ids::neutral_feature_id(&circular(false));
    let groups = || [group(0, 100, &[101], DesignOperandRole::BODIES_A)];
    let seeds = |scopes: Vec<DesignParameterScope>,
                 order: &[&cadmpeg_ir::design::ids::FeatureId]| {
        let mut document = Document::new(scopes)
            .groups(groups())
            .entities([entity(101, 40, None)]);
        if !order.is_empty() {
            document.ir.design.containers.push(Container::Ordered {
                name: None,
                id: ContainerId::mint("f3d:design:container#timeline").unwrap(),
                kind: OrderedKind::Timeline,
                members: order
                    .iter()
                    .map(|feature| Member::Feature((*feature).clone()))
                    .collect(),
                folders: Vec::new(),
                rollback: None,
                placement: None,
            });
        }
        let stated = document.stated();
        assert!(stated.complete());
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("expected a pattern")
        };
        pattern.seeds
    };
    for order in [vec![], vec![&id, &holder]] {
        let PatternSeeds::Features { features, .. } =
            seeds(vec![circular(false), seed.clone()], &order)
        else {
            panic!("expected feature seeds")
        };
        assert_eq!(
            picks(&features)[0].target,
            PickTarget::FeatureResult(id.clone())
        );
    }
    // No scope, and a scope later in the timeline than the pattern.
    for (scopes, order) in [
        (vec![circular(false)], vec![]),
        (vec![circular(false), seed.clone()], vec![&holder, &id]),
    ] {
        let PatternSeeds::Faces(faces) = seeds(scopes, &order) else {
            panic!("expected face seeds")
        };
        assert_eq!(names(&faces), [101]);
    }
}

#[test]
fn a_seed_scope_that_is_no_feature_leaves_its_faces_as_seeds_with_a_loss() {
    let code = F3dLossCode::FeaturePatternFeatureSeedSubstituted;
    let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
    seed.try_edit(|draft| draft.history_state_id = Some(3))
        .unwrap();
    let mut document = Document::new([circular(false), seed])
        .groups([group(0, 100, &[101], DesignOperandRole::BODIES_A)])
        .entities([entity(101, 40, None)]);
    assert!(!document.stated().noted(code));
    document.outside_design = vec![40];
    let stated = document.stated();
    assert!(noted_with(&stated, code, "[40]"));
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    let PatternSeeds::Faces(faces) = &pattern.seeds else {
        panic!("expected face seeds")
    };
    assert_eq!(names(faces), [101]);
}

fn body_group_seeds(holder: DesignParameterScope, identities: [u64; 2]) -> PatternSeeds {
    let stated = Document::new([holder, seed_extrude(40), seed_extrude(50)])
        .groups([group(0, 100, &[101, 102], DesignOperandRole::BODIES_B)])
        .entities([
            entity(101, identities[0], None),
            entity(102, identities[1], None),
        ])
        .stated();
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("expected a pattern")
    };
    pattern.seeds
}

fn seed_extrude(record: u32) -> DesignParameterScope {
    let mut seed = scope_at(DesignFeatureKind::Extrude, record);
    seed.try_edit(|draft| draft.history_state_id = Some(i64::from(record)))
        .unwrap();
    seed
}

fn circular_of_seed_kind(kind: Option<u32>) -> DesignParameterScope {
    let mut scope = circular(false);
    let DesignScopePayloadMut::CPattern(Some(stored)) = scope.payload_mut() else {
        panic!("circular pattern scope")
    };
    stored.seed_kind = kind.map(|value| Located { value, offset: 70 });
    scope
}

#[test]
fn a_body_seed_group_whose_members_all_name_scopes_seeds_those_features() {
    for holder in [
        scope(DesignFeatureKind::Mirror),
        circular_of_seed_kind(None),
        circular_of_seed_kind(Some(0)),
        circular_of_seed_kind(Some(1)),
    ] {
        let PatternSeeds::Features { features, .. } = body_group_seeds(holder.clone(), [50, 40])
        else {
            panic!("expected feature seeds")
        };
        let targets = picks(&features)
            .iter()
            .map(|pick| pick.target.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            targets,
            [50, 40].map(|record| {
                PickTarget::FeatureResult(crate::record_ids::neutral_feature_id(&seed_extrude(
                    record,
                )))
            })
        );
        // One member names no scope of the design.
        let PatternSeeds::Bodies { bodies, .. } = body_group_seeds(holder, [50, 60]) else {
            panic!("expected body seeds")
        };
        assert_eq!(names(&bodies), [101, 102]);
    }
}

#[test]
fn a_seed_group_of_role_4_with_whole_body_operands_seeds_bodies() {
    let seeds = |bodies: &[u32]| {
        let mut document = Document::new([scope(DesignFeatureKind::Mirror)]).groups([group(
            0,
            100,
            &[101, 102],
            DesignOperandRole::BODIES_A,
        )]);
        document.records.design_body_recipe_operands = bodies
            .iter()
            .map(|&record| crate::design_v11::hole::tests::body_recipe(record, 1, &[]))
            .collect();
        let FeatureOperation::Pattern(pattern) = document.stated().operation else {
            panic!("expected a pattern")
        };
        pattern.seeds
    };
    let PatternSeeds::Bodies { bodies, .. } = seeds(&[101, 102]) else {
        panic!("expected body seeds")
    };
    assert_eq!(names(&bodies), [101, 102]);
    // One member is no whole-body operand.
    let PatternSeeds::Faces(faces) = seeds(&[101]) else {
        panic!("expected face seeds")
    };
    assert_eq!(names(&faces), [101, 102]);
}

#[test]
fn a_circular_pattern_that_stores_the_body_seed_kind_keeps_its_body_seeds() {
    let PatternSeeds::Bodies { bodies, .. } =
        body_group_seeds(circular_of_seed_kind(Some(2)), [50, 40])
    else {
        panic!("expected body seeds")
    };
    assert_eq!(names(&bodies), [101, 102]);
}
