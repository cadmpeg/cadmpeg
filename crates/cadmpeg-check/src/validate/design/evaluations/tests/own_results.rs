// SPDX-License-Identifier: Apache-2.0
//! The own result of a member of an unordered container (§5.3, part 10
//! "Containers, positions, evaluations, current geometry").

use crate::validate::design::fixture::{assert_finding, assert_no_finding};
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::test_support::design::{document, feature, id};

fn grouped() -> CadIr {
    let mut ir = document();
    ir.design.containers[0] = Container::Unordered {
        name: None,
        id: id("container", "timeline"),
        kind: UnorderedKind::Group,
        members: [
            Member::Feature(feature("extrude")),
            Member::Feature(feature("fillet")),
        ]
        .into_iter()
        .collect(),
    };
    ir
}

fn places(ir: &mut CadIr, index: usize, family: OperationFamily) {
    ir.design.features[index].definition.operation = FeatureOperation::unresolved(family);
}

#[test]
fn a_current_state_after_a_placing_member_is_an_error() {
    let mut ir = grouped();
    places(&mut ir, 1, OperationFamily::Place);
    assert_finding(&ir, "design.current-state-after-member-without-result");
}

#[test]
fn a_state_base_after_a_member_with_no_result_in_any_configuration_is_an_error() {
    let mut ir = grouped();
    places(&mut ir, 1, OperationFamily::Place);
    assert_finding(&ir, "design.position-after-member-without-result");

    let mut ir = grouped();
    places(&mut ir, 1, OperationFamily::Place);
    ir.design.configurations[1].overrides.features.insert(
        feature("fillet"),
        FeatureStateOverride {
            suppressed: None,
            definition: Some(FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Fillet),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            }),
        },
    );
    assert_no_finding(&ir, "design.position-after-member-without-result");
}

#[test]
fn an_evaluation_after_a_member_with_no_result_in_its_configuration_is_an_error() {
    let mut ir = grouped();
    places(&mut ir, 0, OperationFamily::Joint);
    assert_finding(&ir, "design.evaluation-after-member-without-result");
}

#[test]
fn a_native_member_states_nothing_that_decides_its_result() {
    let mut ir = grouped();
    ir.design.features[1].definition.operation = FeatureOperation::Native {
        kind: cadmpeg_ir::design::names::CodecName::try_from("test:op".to_owned()).unwrap(),
        marker: None,
        native_options: std::collections::BTreeMap::default(),
        source_settings: std::collections::BTreeMap::default(),
    };
    assert_no_finding(&ir, "design.position-after-member-without-result");
    assert_no_finding(&ir, "design.evaluation-after-member-without-result");
    assert_no_finding(&ir, "design.current-state-after-member-without-result");
}

#[test]
fn after_an_unordered_container_names_no_state() {
    let mut ir = grouped();
    ir.design.evaluations[1].of = Evaluated::State(Position::After(Member::Container(id(
        "container",
        "timeline",
    ))));
    assert_finding(&ir, "design.position-after-unordered-container");

    let mut ir = document();
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: id("container", "group"),
        kind: UnorderedKind::Group,
        members: std::collections::BTreeSet::new(),
    });
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    members.push(Member::Container(id("container", "group")));
    ir.design.evaluations[0].content = Some(cadmpeg_ir::test_support::design::stored(
        StateBase::Current(Position::After(Member::Container(id("container", "group")))),
    ));
    assert_finding(&ir, "design.position-after-unordered-container");
}
