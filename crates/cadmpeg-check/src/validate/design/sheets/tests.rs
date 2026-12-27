// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal state rules on the fixture's timeline.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::test_support::design::id;

use super::super::fixture::{self, design_findings};
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention, ReverseBodies};
use cadmpeg_ir::design::ops::shared::SheetCutNormal;
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SolidOutput};
use cadmpeg_ir::design::refs::{EntityRef, Member};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::PositiveLength;

fn ruled(ir: &CadIr, rule: &str) -> usize {
    design_findings(ir)
        .into_iter()
        .filter(|finding| finding.rule.as_str() == rule)
        .count()
}

fn selection<O: cadmpeg_ir::design::selection::MemberOrder>(index: u32) -> Selection<O> {
    let pick = Picked {
        target: PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Body,
            feature: cadmpeg_ir::test_support::design::feature("extrude"),
            role: None,
            generator: None,
            index: Some(index),
        }),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick]).unwrap()),
        native: None,
    }
}

fn sheet(kind: SheetMetalKind) -> FeatureOperation {
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn cutting() -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        profile: selection(0),
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: Some(SheetCutNormal::Defining),
        output: SolidOutput {
            body: None,
            boolean: Some(Boolean::Apply {
                op: BooleanOp::Cut,
                targets: None,
            }),
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn a_sheet_cut_extrude_follows_a_sheet_metal_feature() {
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = cutting();
    assert_eq!(ruled(&ir, rule), 1);
    ir.design.features[0].definition.operation = sheet(SheetMetalKind::Wall {
        profile: selection(0),
        thickness: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
        side: None,
        rule: None,
    });
    ir.design.features[1].definition.operation = cutting();
    assert_eq!(ruled(&ir, rule), 0);
    ir.design.features[0].definition.operation =
        FeatureOperation::unresolved(OperationFamily::Extrude);
    assert_eq!(ruled(&ir, rule), 0);
}

#[test]
fn two_rules_applied_in_one_unordered_container_govern_no_body_together() {
    let rule = "design.apply-rules-govern-one-body";
    let apply = |key: &str, rule: &str, body: u32| {
        let mut feature =
            cadmpeg_ir::test_support::design::unresolved(key, OperationFamily::SheetMetal);
        feature.definition.operation = sheet(SheetMetalKind::ApplyRule {
            rule: id("sheet-metal-rule", rule),
            bodies: Some(selection(body)),
        });
        feature
    };
    let document = |second: &str, body: u32| {
        let mut ir = cadmpeg_ir::test_support::design::document();
        ir.design.features.push(apply("apply-a", "a", 0));
        ir.design.features.push(apply("apply-b", second, body));
        ir.design.containers.push(Container::Unordered {
            name: None,
            id: id("container", "rules"),
            kind: UnorderedKind::Group,
            members: BTreeSet::from([
                Member::Feature(cadmpeg_ir::test_support::design::feature("apply-a")),
                Member::Feature(cadmpeg_ir::test_support::design::feature("apply-b")),
            ]),
        });
        ir
    };
    assert_eq!(ruled(&document("b", 0), rule), 1);
    assert_eq!(ruled(&document("a", 0), rule), 0);
    assert_eq!(ruled(&document("b", 1), rule), 0);
}

const GOVERN: &str = "design.apply-rules-govern-one-body";

fn wall() -> FeatureOperation {
    sheet(SheetMetalKind::Wall {
        profile: selection(0),
        thickness: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
        side: None,
        rule: None,
    })
}

fn apply(rule: &str, body: Option<u32>) -> FeatureOperation {
    sheet(SheetMetalKind::ApplyRule {
        rule: id("sheet-metal-rule", rule),
        bodies: body.map(selection),
    })
}

fn add(ir: &mut CadIr, key: &str, operation: FeatureOperation) {
    let mut feature =
        cadmpeg_ir::test_support::design::unresolved(key, OperationFamily::SheetMetal);
    feature.definition.operation = operation;
    ir.design.features.push(feature);
}

fn append(ir: &mut CadIr, member: Member) {
    let timeline = ir
        .design
        .containers
        .iter_mut()
        .find_map(|container| match container {
            Container::Ordered { id, members, .. } if id.as_str().ends_with("#timeline") => {
                Some(members)
            }
            _ => None,
        })
        .unwrap();
    timeline.push(member);
}

fn in_large(ir: &mut CadIr, key: &str, operation: FeatureOperation) {
    let feature = cadmpeg_ir::test_support::design::feature(key);
    let mut definition = ir
        .design
        .features
        .iter()
        .find(|record| record.id == feature)
        .unwrap()
        .definition
        .clone();
    definition.operation = operation;
    let large = ir
        .design
        .configurations
        .iter_mut()
        .find(|configuration| configuration.id.as_str().ends_with("#large"))
        .unwrap();
    large.overrides.features.insert(
        feature,
        FeatureStateOverride {
            suppressed: None,
            definition: Some(definition),
        },
    );
}

fn grouped(first: FeatureOperation, second: FeatureOperation) -> CadIr {
    let mut ir = cadmpeg_ir::test_support::design::document();
    add(&mut ir, "first", first);
    add(&mut ir, "second", second);
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: id("container", "rules"),
        kind: UnorderedKind::Group,
        members: BTreeSet::from([
            Member::Feature(cadmpeg_ir::test_support::design::feature("first")),
            Member::Feature(cadmpeg_ir::test_support::design::feature("second")),
        ]),
    });
    append(&mut ir, Member::Container(id("container", "rules")));
    ir
}

#[test]
fn rules_applied_in_force_in_no_one_configuration_govern_no_body_together() {
    let mut ir = grouped(apply("a", Some(0)), wall());
    assert_eq!(ruled(&ir, GOVERN), 0);
    in_large(&mut ir, "second", apply("b", Some(0)));
    assert_eq!(ruled(&ir, GOVERN), 1);
    in_large(&mut ir, "first", wall());
    assert_eq!(ruled(&ir, GOVERN), 0);
}

#[test]
fn rules_applied_in_order_or_to_no_listed_body_are_not_paired() {
    assert_eq!(
        ruled(&grouped(apply("a", None), apply("b", None)), GOVERN),
        0
    );
    let mut ir = cadmpeg_ir::test_support::design::document();
    for (key, rule) in [("first", "a"), ("second", "b")] {
        add(&mut ir, key, apply(rule, Some(0)));
        append(
            &mut ir,
            Member::Feature(cadmpeg_ir::test_support::design::feature(key)),
        );
    }
    assert_eq!(ruled(&ir, GOVERN), 0);
}

fn suppressed_in_large(ir: &mut CadIr, key: &str, suppressed: bool) {
    let large = ir
        .design
        .configurations
        .iter_mut()
        .find(|configuration| configuration.id.as_str().ends_with("#large"))
        .unwrap();
    large.overrides.features.insert(
        cadmpeg_ir::test_support::design::feature(key),
        FeatureStateOverride {
            suppressed: Some(suppressed),
            definition: None,
        },
    );
}

fn feature_mut<'d>(ir: &'d mut CadIr, key: &str) -> &'d mut cadmpeg_ir::design::feature::Feature {
    let feature = cadmpeg_ir::test_support::design::feature(key);
    ir.design
        .features
        .iter_mut()
        .find(|record| record.id == feature)
        .unwrap()
}

#[test]
fn rules_applied_that_are_never_in_force_together_govern_no_body_together() {
    let mut ir = grouped(apply("a", Some(0)), apply("b", Some(0)));
    assert_eq!(ruled(&ir, GOVERN), 1);
    feature_mut(&mut ir, "first").suppressed = Some(Dimension::Literal(true));
    suppressed_in_large(&mut ir, "first", false);
    suppressed_in_large(&mut ir, "second", true);
    assert_eq!(ruled(&ir, GOVERN), 0);
    suppressed_in_large(&mut ir, "second", false);
    assert_eq!(ruled(&ir, GOVERN), 1);
}

#[test]
fn an_arrangement_overriding_a_definition_is_read_over_each_configuration() {
    let mut ir = grouped(apply("a", Some(0)), wall());
    assert_eq!(ruled(&ir, GOVERN), 0);
    let mut definition = feature_mut(&mut ir, "second").definition.clone();
    definition.operation = apply("b", Some(0));
    let mut arrangement = fixture::arrangement(
        "positional",
        cadmpeg_ir::design::configuration::ArrangementKind::Positional,
    );
    arrangement.overrides.features.insert(
        cadmpeg_ir::test_support::design::feature("second"),
        FeatureStateOverride {
            suppressed: None,
            definition: Some(definition),
        },
    );
    ir.design.arrangements.push(arrangement);
    assert_eq!(ruled(&ir, GOVERN), 1);
}

#[test]
fn an_arrangement_suppression_takes_precedence_over_its_configuration() {
    let mut ir = grouped(apply("a", Some(0)), apply("b", Some(0)));
    feature_mut(&mut ir, "first").suppressed = Some(Dimension::Literal(true));
    suppressed_in_large(&mut ir, "first", true);
    assert_eq!(ruled(&ir, GOVERN), 0);
    let large = ir
        .design
        .configurations
        .iter()
        .find(|configuration| configuration.id.as_str().ends_with("#large"))
        .unwrap()
        .id
        .clone();
    let mut arrangement = fixture::arrangement(
        "positional",
        cadmpeg_ir::design::configuration::ArrangementKind::Positional,
    );
    arrangement.configuration = Some(large);
    arrangement.overrides.features.insert(
        cadmpeg_ir::test_support::design::feature("first"),
        FeatureStateOverride {
            suppressed: Some(false),
            definition: None,
        },
    );
    ir.design.arrangements.push(arrangement);
    assert_eq!(ruled(&ir, GOVERN), 1);
}

#[test]
fn a_suppressed_feature_makes_no_sheet_and_cuts_none() {
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = wall();
    ir.design.features[1].definition.operation = cutting();
    assert_eq!(ruled(&ir, rule), 0);
    ir.design.features[0].suppressed = Some(Dimension::Literal(true));
    assert_eq!(ruled(&ir, rule), 1);
    ir.design.features[1].suppressed = Some(Dimension::Literal(true));
    assert_eq!(ruled(&ir, rule), 0);
    suppressed_in_large(&mut ir, "fillet", false);
    assert_eq!(ruled(&ir, rule), 1);
}

/// A suppression bound to a parameter stores no value (§10, Bounded values),
/// and the rules that read it judge no state that holds the feature.
#[test]
fn a_suppression_bound_to_a_parameter_is_not_judged() {
    let bound = || Some(Dimension::Parameter(id("parameter", "p")));
    let mut ir = grouped(apply("a", Some(0)), apply("b", Some(0)));
    feature_mut(&mut ir, "first").suppressed = bound();
    assert_eq!(ruled(&ir, GOVERN), 0);
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = wall();
    ir.design.features[1].definition.operation = cutting();
    ir.design.features[0].suppressed = bound();
    assert_eq!(ruled(&ir, rule), 0);
    ir.design.features[0].suppressed = Some(Dimension::Literal(true));
    assert_eq!(ruled(&ir, rule), 1);
    ir.design.features[1].suppressed = bound();
    assert_eq!(ruled(&ir, rule), 0);
}

fn delete_extrude(retain: Retention, resolved: Option<Vec<EntityRef>>) -> FeatureOperation {
    let pick = Picked {
        target: PickTarget::FeatureResult(cadmpeg_ir::test_support::design::feature("extrude")),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved,
        resolution: None,
    };
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        bodies: Selection {
            at: Anchor::Current,
            picks: Picks::Named(Members::new(vec![pick]).unwrap()),
            native: None,
        },
        retain: Some(retain),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn a_narrowed_delete_removes_no_sheet_whole() {
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = wall();
    let body = EntityRef::Body(ir.geometry.bodies[0].id.clone());
    ir.design.features[1].definition.operation =
        delete_extrude(Retention::DeleteSelected, Some(vec![body]));
    add(&mut ir, "cut", cutting());
    append(
        &mut ir,
        Member::Feature(cadmpeg_ir::test_support::design::feature("cut")),
    );
    assert_eq!(ruled(&ir, rule), 0);
}

#[test]
fn a_feature_after_the_delete_keeps_no_sheet() {
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let document = |then: FeatureOperation, last: FeatureOperation| {
        let mut ir = cadmpeg_ir::test_support::design::document();
        ir.design.features[0].definition.operation = wall();
        ir.design.features[1].definition.operation = then;
        add(&mut ir, "last", last);
        append(
            &mut ir,
            Member::Feature(cadmpeg_ir::test_support::design::feature("last")),
        );
        add(&mut ir, "cut", cutting());
        append(
            &mut ir,
            Member::Feature(cadmpeg_ir::test_support::design::feature("cut")),
        );
        ir
    };
    let delete = || delete_extrude(Retention::DeleteSelected, None);
    assert_eq!(
        ruled(&document(delete(), FeatureOperation::MaterialRemoval), rule),
        1
    );
    assert_eq!(
        ruled(&document(FeatureOperation::MaterialRemoval, delete()), rule),
        0
    );
}

#[test]
fn a_reversal_before_a_delete_keeps_no_sheet() {
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let cut_after = |then: FeatureOperation| {
        let mut ir = cadmpeg_ir::test_support::design::document();
        ir.design.features[0].definition.operation = wall();
        ir.design.features[1].definition.operation = then;
        let delete = delete_extrude(Retention::DeleteSelected, None);
        add(&mut ir, "delete", delete);
        append(
            &mut ir,
            Member::Feature(cadmpeg_ir::test_support::design::feature("delete")),
        );
        add(&mut ir, "cut", cutting());
        append(
            &mut ir,
            Member::Feature(cadmpeg_ir::test_support::design::feature("cut")),
        );
        ir
    };
    let reversal = FeatureOperation::ReverseBodies(Box::new(ReverseBodies {
        bodies: selection(0),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    assert_eq!(ruled(&cut_after(reversal), rule), 1);
    assert_eq!(
        ruled(&cut_after(FeatureOperation::MaterialRemoval), rule),
        0
    );
}

#[test]
fn a_sheet_cut_extrude_cuts_a_sheet_no_feature_before_it_deletes() {
    let rule = "design.sheet-cut-no-sheet-metal-body";
    let deleted = |retain| {
        let mut ir = cadmpeg_ir::test_support::design::document();
        ir.design.features[0].definition.operation = wall();
        ir.design.features[1].definition.operation = delete_extrude(retain, None);
        add(&mut ir, "cut", cutting());
        append(
            &mut ir,
            Member::Feature(cadmpeg_ir::test_support::design::feature("cut")),
        );
        ir
    };
    assert_eq!(ruled(&deleted(Retention::DeleteSelected), rule), 1);
    assert_eq!(ruled(&deleted(Retention::KeepSelected), rule), 0);
    let mut suppressed = deleted(Retention::DeleteSelected);
    suppressed.design.features[1].suppressed = Some(Dimension::Literal(true));
    assert_eq!(ruled(&suppressed, rule), 0);
}
