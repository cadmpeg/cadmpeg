// SPDX-License-Identifier: Apache-2.0

use crate::design::container::{Container, Folder, OrderedKind, Rollback};
use crate::design::feature::OperationFamily;
use crate::design::refs::Member;
use crate::ids::ProductDefinitionId;
use crate::products::{ProductDefinition, Storage};
use crate::topology::Unstated;
use crate::validate::design::fixture::{
    assert_finding, assert_no_design_finding, design_findings, document, feature, id, unresolved,
};

#[test]
fn every_feature_and_container_is_a_member_exactly_once() {
    let mut ir = document();
    ir.design
        .features
        .push(unresolved("orphan", OperationFamily::Hole));
    assert_finding(&ir, "is a member or scope root 0 times");
    let mut ir = document();
    ir.design.scopes[0].roots.push(id("container", "timeline"));
    assert_finding(&ir, "is a member or scope root 2 times");
    let mut ir = document();
    let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    members.push(Member::Feature(feature("missing")));
    assert_finding(&ir, "which is no record of the design");
}

#[test]
fn containers_form_a_tree() {
    let mut ir = document();
    for (this, other) in [("a", "b"), ("b", "a")] {
        ir.design.containers.push(Container::Ordered {
            name: None,
            id: id("container", this),
            kind: OrderedKind::Body,
            members: vec![Member::Container(id("container", other))],
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
    }
    assert_finding(&ir, "is its own ancestor through membership");
}

#[test]
fn rollback_and_folders_stay_within_the_container() {
    let mut ir = document();
    let Container::Ordered {
        rollback, folders, ..
    } = &mut ir.design.containers[0]
    else {
        panic!("unexpected branch")
    };
    *rollback = Some(Rollback::Before(Member::Feature(feature("missing"))));
    folders.push(Folder {
        name: None,
        first: 0,
        last: 2,
    });
    assert_finding(&ir, "which is no member of the container");
    assert_finding(&ir, "is no run of the container's 2 members");
    let mut ir = document();
    let Container::Ordered { folders, .. } = &mut ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    folders.push(Folder {
        name: None,
        first: 0,
        last: 0,
    });
    folders.push(Folder {
        name: None,
        first: 0,
        last: 1,
    });
    assert!(design_findings(&ir).is_empty());
    let mut ir = document();
    ir.design.containers[0] = Container::Ordered {
        name: None,
        id: id("container", "timeline"),
        kind: OrderedKind::Timeline,
        members: vec![
            Member::Feature(feature("extrude")),
            Member::Feature(feature("fillet")),
            Member::Feature(feature("hole")),
        ],
        folders: vec![
            Folder {
                name: None,
                first: 0,
                last: 1,
            },
            Folder {
                name: None,
                first: 1,
                last: 2,
            },
        ],
        rollback: Some(Rollback::Before(Member::Feature(feature("hole")))),
        placement: None,
    };
    ir.design
        .features
        .push(unresolved("hole", OperationFamily::Hole));
    assert_finding(&ir, "neither nest nor are disjoint");
}

/// Part 10: a scope holds a root container with a member, or a record that
/// names it (§5.1).
#[test]
fn a_scope_holds_something() {
    const EMPTY: &str = "design scope holds no member";
    let with_scope = || {
        let mut ir = crate::validate::design::fixture::document();
        let mut scope = ir.design.scopes[0].clone();
        scope.definition = crate::validate::design::fixture::id("definition", "spare");
        scope.roots.clear();
        scope.current.clear();
        scope.active_configuration = None;
        ir.design.scopes.push(scope);
        ir
    };
    let empty = |ir: &crate::CadIr| {
        crate::validate::design::fixture::design_findings(ir)
            .iter()
            .any(|finding| finding.message.contains(EMPTY))
    };
    assert!(!empty(&crate::validate::design::fixture::document()));
    let ir = with_scope();
    assert!(empty(&ir));
    let mut ir = with_scope();
    let mut spare = crate::validate::design::fixture::parameter(
        "spare",
        crate::design::units::ValueKind::Boolean,
    );
    spare.scope = crate::validate::design::fixture::id("definition", "spare");
    ir.design.parameters.push(spare);
    assert!(!empty(&ir));
}

/// The design of an unread container and an unread scope: no rule reads the
/// order of the container's members, or what the scope does not state.
#[test]
fn an_unstated_container_and_a_marked_scope_state_no_order_and_no_current_state() {
    let mut ir = document();
    let Container::Ordered { id, members, .. } = &ir.design.containers[0] else {
        panic!("unexpected branch")
    };
    ir.design.containers[0] = Container::Unstated {
        id: id.clone(),
        members: members.iter().cloned().collect(),
    };
    assert_no_design_finding(&ir);
    ir.design
        .features
        .push(unresolved("unlisted", OperationFamily::Hole));
    assert_no_design_finding(&ir);

    let mut ir = document();
    let scope = &mut ir.design.scopes[0];
    scope.unstated = Some(Unstated::Members);
    scope.active_configuration = None;
    scope.current.clear();
    assert_no_design_finding(&ir);
    ir.design.scopes[0].roots.clear();
    assert_no_design_finding(&ir);
}

#[test]
fn a_marked_definition_may_own_a_body_and_place_a_definition_that_it_does_not_state() {
    let errors = |ir: &crate::document::CadIr| {
        crate::validate::validate_neutral(ir)
            .expect("validation runs")
            .findings
            .into_iter()
            .filter(|finding| finding.severity >= crate::report::Severity::Error)
            .map(|finding| finding.message)
            .collect::<Vec<_>>()
    };
    let mut ir = document();
    let other: ProductDefinitionId = id("definition", "other");
    ir.design.features[0].component = Some(other.clone());
    ir.model
        .product_definitions
        .push(ProductDefinition::new(other, Storage::Embedded));
    ir.finalize();
    let part = ir
        .model
        .product_definitions
        .iter()
        .position(|definition| definition.id == id("definition", "part"))
        .unwrap();
    ir.model.product_definitions[part].bodies.clear();
    assert_ne!(errors(&ir), Vec::<String>::new());
    ir.model.product_definitions[part].unstated = Some(Unstated::Members);
    assert_eq!(errors(&ir), Vec::<String>::new());
}
