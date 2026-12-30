// SPDX-License-Identifier: Apache-2.0
//! Part 10, Assembly operations (§6.7): own-occurrence bases, the order of
//! placements, spans, couplings, participant operands, and the definitions
//! a driven feature belongs to.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    add_occurrence, assert_no_finding, combine, entity, feature, hole, in_context, joint, named,
    own_occurrences, participant, unread, unsolved_construction, with,
};
use crate::validate::design::fixture::assert_finding;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::feature::{Driver, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::assembly::{
    AssemblyContext, ContextEffect, Place, PlaceSet, PlacementBase,
};
use cadmpeg_ir::design::ops::body::NewComponent;
use cadmpeg_ir::design::ops::dressup::StageHole;
use cadmpeg_ir::design::ops::shared::{Coupling, JointConnector, JointKind};
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::test_support::design::id;

fn add_definition(ir: &mut CadIr, key: &str) {
    ir.model.product_definitions.push(ProductDefinition::new(
        id("definition", key),
        Storage::Embedded,
    ));
}

fn place(key: &str, base: PlacementBase) -> FeatureOperation {
    FeatureOperation::Place(Box::new(Place {
        placement: Some(unsolved_construction()),
        base: Some(base),
        ..Place::new(id("occurrence", key))
    }))
}

#[test]
fn an_own_occurrence_base_needs_the_prototypes_own_occurrence() {
    const FRAGMENT: &str = "design.place-base-ownoccurrence-no-occurrence-own";
    let mut ir = with(place("a", PlacementBase::OwnOccurrence));
    own_occurrences(&mut ir, &["a"]);
    assert_finding(&ir, FRAGMENT);
    own_occurrences(&mut ir, &["own"]);
    assert_no_finding(&ir, FRAGMENT);
    let mut parent = with(place("a", PlacementBase::Parent));
    own_occurrences(&mut parent, &["a"]);
    assert_no_finding(&parent, FRAGMENT);
}

fn placed_twice(ordered: bool) -> CadIr {
    let mut ir = with(place("a", PlacementBase::Parent));
    own_occurrences(&mut ir, &["a", "b"]);
    let set = FeatureOperation::PlaceSet(Box::new(PlaceSet {
        occurrences: vec![id("occurrence", "a"), id("occurrence", "b")],
        ..PlaceSet::new()
    }));
    if ordered {
        ir.design.features[1].definition.operation = set;
        return ir;
    }
    let mut grouped =
        cadmpeg_ir::test_support::design::unresolved("set", OperationFamily::PlaceSet);
    grouped.definition.operation = set;
    ir.design.features.push(grouped);
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: id("container", "group"),
        kind: UnorderedKind::Group,
        members: BTreeSet::from([Member::Feature(feature("set"))]),
    });
    ir.design.scopes[0].roots.push(id("container", "group"));
    ir
}

#[test]
fn placements_of_one_occurrence_are_ordered() {
    const FRAGMENT: &str = "design.placements-occurrence-not-ordered-one-container";
    assert_no_finding(&placed_twice(true), FRAGMENT);
    assert_finding(&placed_twice(false), FRAGMENT);
}

fn combined(ordered: bool) -> CadIr {
    let mut ir = placed_twice(ordered);
    let mut creating = combine(
        Some(named(vec![entity(NameKind::Body, 1)])),
        BooleanOp::Join,
    );
    creating.new_component = Some(NewComponent {
        occurrence: id("occurrence", "a"),
    });
    ir.design.features[0].definition.operation = FeatureOperation::Combine(Box::new(creating));
    ir
}

#[test]
fn a_combine_is_before_every_placement_of_its_new_component() {
    const FRAGMENT: &str = "design.occurrence-combine-new-component-creates-named";
    assert_no_finding(&combined(true), FRAGMENT);
    assert_finding(&combined(false), FRAGMENT);
}

fn spanned(twice: bool) -> CadIr {
    let mut ir = cadmpeg_ir::test_support::design::document();
    add_definition(&mut ir, "assembly");
    add_definition(&mut ir, "member");
    add_occurrence(&mut ir, "in-part", "member", "part");
    if twice {
        add_occurrence(&mut ir, "in-assembly", "member", "assembly");
    }
    ir.design.scopes.push(DesignScope {
        definition: id("definition", "assembly"),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir
}

#[test]
fn no_definition_is_spanned_by_two_scopes() {
    const FRAGMENT: &str = "design.scope-spans-scope-spans";
    assert_no_finding(&spanned(false), FRAGMENT);
    assert_finding(&spanned(true), FRAGMENT);
}

#[test]
fn a_coupling_without_joints_picks_its_members() {
    const FRAGMENT: &str = "design.coupling-no-joints-connector-picks-no";
    let coupling = JointKind::Coupling {
        coupling: Coupling::Screw { pitch: None },
        joints: None,
    };
    assert_finding(&with(joint(coupling.clone())), FRAGMENT);
    let mut picking = joint(coupling);
    if let FeatureOperation::Joint(joint) = &mut picking {
        let face = || JointConnector::Entity(named(vec![entity(NameKind::Face, 1)]));
        joint.connectors = [face(), face()];
    }
    assert_no_finding(&with(picking), FRAGMENT);
}

fn series(parts: &[&str], participants: &[&str]) -> CadIr {
    let mut operation = hole(None, true);
    if let FeatureOperation::Hole(hole) = &mut operation {
        hole.series[0].parts = named(parts.iter().map(|key| participant(key)).collect());
        hole.series[0].hole = StageHole::PartFeature(feature("fillet"));
    }
    let members = named(participants.iter().map(|key| participant(key)).collect());
    in_context(operation, members)
}

#[test]
fn a_series_stage_picks_participants() {
    const FRAGMENT: &str = "design.series-stage-picks-part-no-participant";
    let mut ir = series(&["a"], &["a"]);
    own_occurrences(&mut ir, &["a", "b"]);
    assert_no_finding(&ir, FRAGMENT);
    let mut ir = series(&["b"], &["a"]);
    own_occurrences(&mut ir, &["a", "b"]);
    assert_finding(&ir, FRAGMENT);
}

#[test]
fn a_part_feature_stage_names_a_hole_of_a_part_placed_once_among_the_participants() {
    const OTHER: &str = "design.stagehole-partfeature-names-no-feature-part";
    const ONCE: &str = "design.part-partfeature-stage-occurrences-among-participants";
    let mut ir = series(&["a"], &["a"]);
    own_occurrences(&mut ir, &["a"]);
    assert_no_finding(&ir, OTHER);
    assert_no_finding(&ir, ONCE);
    let mut ir = series(&["a"], &["a", "b"]);
    own_occurrences(&mut ir, &["a", "b"]);
    assert_finding(&ir, ONCE);
    let mut ir = series(&["a"], &["a"]);
    add_definition(&mut ir, "other");
    add_occurrence(&mut ir, "a", "other", "part");
    assert_finding(&ir, OTHER);
}

fn driven(prototype: &str) -> CadIr {
    let mut ir = cadmpeg_ir::test_support::design::document();
    add_definition(&mut ir, "assembly");
    if prototype != "part" {
        add_definition(&mut ir, prototype);
    }
    add_occurrence(&mut ir, "a", prototype, "assembly");
    let mut cut = cadmpeg_ir::test_support::design::unresolved("cut", OperationFamily::Extrude);
    cut.definition.assembly = Some(AssemblyContext {
        participants: BTreeMap::from([(
            Some(ContextEffect::Definitions),
            named(vec![participant("a")]),
        )]),
        ..AssemblyContext::new()
    });
    ir.design.features.push(cut);
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: id("container", "assembly"),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature("cut"))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        definition: id("definition", "assembly"),
        roots: vec![id("container", "assembly")],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.features[0].driven_by = Some(Driver::Feature(feature("cut")));
    ir
}

#[test]
fn a_driven_feature_belongs_to_a_definition_its_driver_changes() {
    const FRAGMENT: &str = "design.feature-driven-definitions-participants-resolve-no";
    assert_no_finding(&driven("part"), FRAGMENT);
    assert_finding(&driven("other"), FRAGMENT);
}

#[test]
fn an_unlisted_participant_leaves_the_operand_rules_unchecked() {
    let mut ir = series(&["b"], &[]);
    if let Some(context) = &mut ir.design.features[0].definition.assembly {
        for selection in context.participants.values_mut() {
            *selection = unread();
        }
    }
    own_occurrences(&mut ir, &["a", "b"]);
    assert_no_finding(&ir, "design.series-stage-picks-part-no-participant");
}

#[test]
fn coupling_joints_pick_joint_features() {
    let coupling = || {
        joint(JointKind::Coupling {
            coupling: Coupling::Screw { pitch: None },
            joints: Some(named(vec![
                Picked::new(PickTarget::Feature(feature("fillet"))),
                Picked::new(PickTarget::Feature(feature("other"))),
            ])),
        })
    };
    let mut ir = with(coupling());
    ir.design
        .features
        .push(cadmpeg_ir::test_support::design::unresolved(
            "other",
            OperationFamily::Extrude,
        ));
    assert_finding(&ir, "design.coupling-joints-picks-no-joint-feature");
    for feature in &mut ir.design.features[1..] {
        feature.definition.operation = FeatureOperation::unresolved(OperationFamily::Joint);
    }
    assert_no_finding(&ir, "design.coupling-joints-picks-no-joint-feature");
}

#[test]
fn a_coupling_native_joint_pick_counts_toward_no_two() {
    let coupling = |picks| {
        with(joint(JointKind::Coupling {
            coupling: Coupling::Screw { pitch: None },
            joints: Some(named(picks)),
        }))
    };
    assert_finding(
        &coupling(vec![
            Picked::new(PickTarget::Feature(feature("fillet"))),
            Picked::new(PickTarget::Native { within: None }),
        ]),
        "design.coupling-joints-picks-other-two-other",
    );
}

#[test]
fn a_place_constraint_does_not_match_occurrence_id_in_native_option() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, PickContext, StepRef};
    let mut ir = with(place("a", PlacementBase::Parent));
    own_occurrences(&mut ir, &["a", "b"]);
    let mut other_pick = entity(NameKind::Face, 1);
    other_pick.context = Some(PickContext::Occurrence(OccurrencePath(vec![
        PathStep::new(StepRef::Occurrence(id("occurrence", "b"))),
    ])));
    let mut constraint = cadmpeg_ir::design::ops::shared::Joint::new(
        [
            JointConnector::Entity(named(vec![other_pick.clone()])),
            JointConnector::Entity(named(vec![other_pick])),
        ],
        JointKind::Concentric {
            lock_rotation: None,
        },
    );
    constraint.native_options.insert(
        cadmpeg_ir::codec_name!("test:note"),
        NativeOption::Text(cadmpeg_ir::design::dimension::Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new(
                id::<cadmpeg_ir::ids::OccurrenceId>("occurrence", "a").as_str(),
            )
            .unwrap(),
        )),
    );
    if let FeatureOperation::Place(placed) = &mut ir.design.features[0].definition.operation {
        placed.constraints.push(constraint);
    }
    assert_finding(&ir, "design.place-constraint-no-connector-picks");
}

#[test]
fn a_place_constraint_follows_seeds_of_non_explicit_rules() {
    use cadmpeg_ir::design::selection::{
        Anchor, Members, OccurrencePath, PathStep, PickContext, Picks, RuleTerm, Selection,
        SelectionRule, StepRef,
    };
    for rule in [
        SelectionRule::Of {
            kind: NameKind::Edge,
        },
        SelectionRule::LoopEdges,
        SelectionRule::Boundary,
    ] {
        let mut ir = with(place("a", PlacementBase::Parent));
        own_occurrences(&mut ir, &["a"]);
        let mut seed = entity(NameKind::Face, 1);
        seed.context = Some(PickContext::Occurrence(OccurrencePath(vec![
            PathStep::new(StepRef::Occurrence(id("occurrence", "a"))),
        ])));
        let selection = Selection::new(
            Anchor::Current,
            Picks::Rule {
                terms: vec![RuleTerm::new(rule, Members::new(vec![seed]).unwrap())],
                excluded: Vec::new(),
                resolved: None,
            },
        );
        let constraint = cadmpeg_ir::design::ops::shared::Joint::new(
            [
                JointConnector::Entity(selection.clone()),
                JointConnector::Entity(selection),
            ],
            JointKind::Concentric {
                lock_rotation: None,
            },
        );
        if let FeatureOperation::Place(placed) = &mut ir.design.features[0].definition.operation {
            placed.constraints.push(constraint);
        }
        assert_no_finding(&ir, "design.place-constraint-no-connector-picks");
    }
}

#[test]
fn a_toolform_constraint_does_not_match_tool_definition_in_native_option() {
    use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::DefinitionRef;
    let tool_def =
        cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:definition#tool").unwrap();
    let mut constraint = cadmpeg_ir::design::ops::shared::Joint::new(
        [
            JointConnector::Entity(named(vec![entity(NameKind::Face, 1)])),
            JointConnector::Entity(named(vec![entity(NameKind::Face, 2)])),
        ],
        JointKind::Concentric {
            lock_rotation: None,
        },
    );
    constraint.native_options.insert(
        cadmpeg_ir::codec_name!("test:note"),
        NativeOption::Text(cadmpeg_ir::design::dimension::Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new(tool_def.as_str()).unwrap(),
        )),
    );
    let ir = with(FeatureOperation::SheetMetal(Box::new(SheetMetal::new(
        SheetMetalKind::ToolForm {
            tool: DefinitionRef::new(tool_def),
            placement: None,
            constraints: vec![constraint],
            rule: None,
        },
    ))));
    assert_finding(&ir, "design.toolform-constraint-no-connector-picks-carry");
}
