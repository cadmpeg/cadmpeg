// SPDX-License-Identifier: Apache-2.0
//! The order rule of names on the current geometry (part 10, Names).

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};

use crate::validate::design::fixture::{assert_finding, assert_no_finding, design_findings};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::{NameEntry, NameTable, TopoName};
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PathStep, Picks, SetSelection, StepRef,
};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::test_support::design::{after, body, document, feature, id, unresolved};
use cadmpeg_ir::CadIr;

const UNORDERED: &str = "design.name-mentions-feature-named-state-does";

fn named_by_prototype(instance: bool) -> CadIr {
    let mut ir = document();
    let body = body(&ir);
    let occurrence: OccurrenceId = id("occurrence", "child");
    let prototype: ProductDefinitionId = id("definition", "child");
    ir.model.product_definitions[0]
        .occurrences
        .push(occurrence.clone());
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence.clone(), prototype.clone(), None));
    ir.model
        .product_definitions
        .push(ProductDefinition::new(prototype.clone(), Storage::Embedded));
    if instance {
        ir.model.product_definitions[0].bodies.clear();
        ir.model.product_definitions[0]
            .instance_bodies
            .push(InstanceBodies {
                occurrence: OccurrencePath(vec![PathStep {
                    occurrence: StepRef::Occurrence(occurrence),
                    configuration: None,
                }]),
                bodies: vec![body],
            });
    }
    ir.design.scopes.push(DesignScope {
        definition: prototype,
        roots: vec![id("container", "child-timeline")],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: id("container", "child-timeline"),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature("proto"))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design
        .features
        .push(unresolved("proto", OperationFamily::Extrude));
    let name: TopoName = json::from_value(cadmpeg_core::json!({
        "kind": "generated",
        "value": {"kind": "face", "feature": feature("proto")},
    }))
    .unwrap();
    ir.design.names = NameTable::from(BTreeMap::from([(
        EntityRef::Face(ir.geometry.faces[0].id.clone()),
        NameEntry {
            name: Some(name),
            native: None,
        },
    )]));
    ir
}

#[test]
fn a_name_on_an_instance_body_mentions_the_features_of_the_placed_prototype() {
    assert_finding(&named_by_prototype(false), UNORDERED);
    let findings = design_findings(&named_by_prototype(true));
    assert!(
        !findings
            .iter()
            .any(|finding| finding.rule.as_str() == UNORDERED),
        "{findings:#?}"
    );
}

fn flat_pattern(position: Position) -> CadIr {
    let mut ir = document();
    let timeline = |key: &str, member: &str| Container::Ordered {
        name: None,
        id: id("container", key),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature(member))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    };
    ir.design.containers[0] = timeline("timeline", "fillet");
    ir.design.containers.push(timeline("folded", "extrude"));
    ir.design.scopes[0].roots.push(id("container", "folded"));
    let fixed = SetSelection {
        at: Anchor::Pinned(position),
        picks: Picks::Unread,
        native: None,
    };
    ir.design.features[1].definition.operation =
        FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::FlatPattern { fixed: Some(fixed) },
            allowance: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }));
    let name: TopoName = json::from_value(cadmpeg_core::json!({
        "kind": "generated",
        "value": {"kind": "face", "feature": feature("extrude")},
    }))
    .unwrap();
    ir.design.names = NameTable::from(BTreeMap::from([(
        EntityRef::Face(ir.geometry.faces[0].id.clone()),
        NameEntry {
            name: Some(name),
            native: None,
        },
    )]));
    ir
}

#[test]
fn a_selection_pinned_outside_its_container_depends_on_the_features_of_that_state() {
    let folded = || Member::Container(id("container", "folded"));
    assert_no_finding(&flat_pattern(Position::After(folded())), UNORDERED);
    assert_no_finding(&flat_pattern(after("extrude")), UNORDERED);
    let start = Position::Start(id("container", "folded"));
    assert_finding(&flat_pattern(start), UNORDERED);
}
