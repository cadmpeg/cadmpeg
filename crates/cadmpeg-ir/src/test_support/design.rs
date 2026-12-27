// SPDX-License-Identifier: Apache-2.0
//! A design document that breaks no part 10 rule, and the builders of its
//! records.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use cadmpeg_core::decode::ContentScope;
use cadmpeg_core::text::NonBlankString;

use super::{bare_feature, driven_parameter};
use crate::design::configuration::{DesignConfiguration, Overrides};
use crate::design::container::{Container, OrderedKind, Rollback};
use crate::design::evaluation::{
    CurrentState, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::feature::{Feature, FeatureOperation, OperationFamily};
use crate::design::ids::FeatureId;
use crate::design::parameter::DesignParameter;
use crate::design::refs::{Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::design::units::ValueKind;
use crate::document::CadIr;
use crate::ids::BodyId;
use crate::products::{ProductDefinition, ProductDefinitionKind, Storage};

pub fn id<T>(kind: &str, key: &str) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:design:{kind}#{key}")).unwrap()
}

pub fn feature(key: &str) -> FeatureId {
    id("feature", key)
}

pub fn after(key: &str) -> Position {
    Position::After(Member::Feature(feature(key)))
}

pub fn unresolved(key: &str, family: OperationFamily) -> Feature {
    bare_feature(feature(key), FeatureOperation::unresolved(family))
}

pub fn configuration(key: &str, parent: Option<&str>) -> DesignConfiguration {
    DesignConfiguration {
        id: id("configuration", key),
        scope: id("definition", "part"),
        name: NonBlankString::new(key.to_owned()),
        position: None,
        parent: parent.map(|parent| id("configuration", parent)),
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    }
}

pub fn evaluation(
    key: &str,
    configuration: &str,
    of: Evaluated,
    content: Option<StateContent>,
) -> Evaluation {
    Evaluation {
        id: id("evaluation", key),
        scope: id("definition", "part"),
        configuration: Some(id("configuration", configuration)),
        of,
        status: if content.is_some() {
            EvaluationStatus::Current
        } else {
            EvaluationStatus::Stale
        },
        content,
        native_ref: None,
    }
}

pub fn stored(base: StateBase) -> StateContent {
    StateContent {
        base,
        delta: StateDelta::default(),
    }
}

pub fn body(ir: &CadIr) -> BodyId {
    ir.geometry.bodies[0].id.clone()
}

pub fn parameter(key: &str, kind: ValueKind) -> DesignParameter {
    DesignParameter {
        name: Some(NonBlankString::new(key).unwrap()),
        kind: Some(kind),
        ..driven_parameter(id("parameter", key), id("definition", "part"))
    }
}

pub fn document() -> CadIr {
    let mut ir = crate::examples::unit_cube().unwrap();
    ir.model.product_definitions.clear();
    ir.set_scope(ContentScope::full());
    let body = body(&ir);
    ir.model.product_definitions.push(ProductDefinition {
        kind: Some(ProductDefinitionKind::Part),
        bodies: vec![body.clone()],
        ..ProductDefinition::new(id("definition", "part"), Storage::Embedded)
    });
    let design = &mut ir.design;
    design.scopes.push(DesignScope {
        roots: vec![id("container", "timeline")],
        active_configuration: Some(id("configuration", "base")),
        current: vec![CurrentState {
            at: after("fillet"),
            bodies: vec![body],
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }],
        ..DesignScope::new(id("definition", "part"))
    });
    design.containers.push(Container::Ordered {
        name: None,
        id: id("container", "timeline"),
        kind: OrderedKind::Timeline,
        members: vec![
            Member::Feature(feature("extrude")),
            Member::Feature(feature("fillet")),
        ],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    design
        .features
        .push(unresolved("extrude", OperationFamily::Extrude));
    design
        .features
        .push(unresolved("fillet", OperationFamily::Fillet));
    design.configurations.push(configuration("base", None));
    design
        .configurations
        .push(configuration("large", Some("base")));
    design.evaluations.push(evaluation(
        "after-extrude",
        "base",
        Evaluated::State(after("extrude")),
        Some(stored(StateBase::Current(after("fillet")))),
    ));
    design.evaluations.push(evaluation(
        "large-after-fillet",
        "large",
        Evaluated::State(after("fillet")),
        None,
    ));
    crate::examples::add_document_root(&mut ir);
    ir
}
