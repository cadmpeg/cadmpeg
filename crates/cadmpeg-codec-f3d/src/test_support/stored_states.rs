// SPDX-License-Identifier: Apache-2.0
//! Documents whose stored states give the bodies after each feature.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{EvaluationId, FeatureId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::CadIr;

use crate::design_v11::states::Scope;

/// The Design stream of the item `base` of [`document`].
pub(crate) const STREAM: &str = "f3d:Design/BulkStream.dat";

pub(crate) fn body(key: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep:entity#{key}")).unwrap()
}

pub(crate) fn id(key: &str) -> FeatureId {
    FeatureId::mint(format!("f3d:design:feature#{key}")).unwrap()
}

pub(crate) fn base(suffixes: &[i64]) -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "Base Feature").unwrap(),
        marker: None,
        geometry: None,
        native_options: [(
            cadmpeg_ir::codec_name!("f3d:body_entity_suffixes"),
            NativeOption::List(
                suffixes
                    .iter()
                    .map(|suffix| NativeOption::Integer(Dimension::Literal(*suffix)))
                    .collect(),
            ),
        )]
        .into(),
        source_settings: NativeOptions::new(),
    }
}

/// The document of the timeline `before`, `base`, where each of `states`
/// gives the bodies after one item.
pub(crate) fn document(operation: FeatureOperation, states: &[(&str, &[&str])]) -> (CadIr, Scope) {
    let definition = ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap();
    let mut ir = CadIr::empty();
    let other = FeatureOperation::unresolved(cadmpeg_ir::design::feature::OperationFamily::Extrude);
    ir.design.features = [("before", other), ("base", operation)]
        .into_iter()
        .map(|(key, operation)| Feature {
            id: id(key),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        })
        .collect();
    ir.design.evaluations = states
        .iter()
        .map(|(after, bodies)| Evaluation {
            id: EvaluationId::mint(format!("f3d:eval:evaluation#{after}")).unwrap(),
            scope: definition.clone(),
            configuration: None,
            of: Evaluated::State(Position::After(Member::Feature(id(after)))),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: Topology {
                        bodies: bodies
                            .iter()
                            .map(|key| Body {
                                id: body(key),
                                kind: BodyKind::Solid,
                                transform: None,
                                name: None,
                                color: None,
                                visible: None,
                                unstated: None,
                            })
                            .collect(),
                        ..Topology::default()
                    },
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        })
        .collect();
    let members = ["before", "base"].map(|key| Member::Feature(id(key)));
    let scope = Scope::of_items(
        definition,
        members.to_vec(),
        [(id("base"), (STREAM.to_owned(), 1))].into(),
    );
    (ir, scope)
}
