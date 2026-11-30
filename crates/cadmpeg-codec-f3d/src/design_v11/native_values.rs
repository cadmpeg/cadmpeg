// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::{FeatureId, FeatureOperation as LegacyOperation};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

pub(super) fn project(
    features: &mut [Feature],
    parameters: &[DesignParameter],
    model: &Model,
    losses: &mut Vec<LossNote>,
) {
    let mut legacy = BTreeMap::new();
    for feature in &model.features {
        legacy
            .entry(&feature.id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(feature));
    }
    let mut by_owner = BTreeMap::<(&FeatureId, &str, &str), Option<&DesignParameter>>::new();
    let projected = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    for parameter in &model.parameters {
        let Some(owner) = &parameter.owner else {
            continue;
        };
        let held = projected.get(&parameter.id).copied().filter(|projected| {
            projected.owner.as_ref() == Some(&ParameterOwner::Feature(owner.clone()))
        });
        by_owner
            .entry((
                owner,
                parameter.name.as_str(),
                parameter.expression.as_str(),
            ))
            .and_modify(|entry| *entry = None)
            .or_insert(held);
    }
    for feature in features {
        let FeatureOperation::Native { native_options, .. } = &mut feature.definition.operation
        else {
            continue;
        };
        let Some(Some(source)) = legacy.get(&feature.id) else {
            continue;
        };
        let operation = source.evaluation.definition().operation();
        let mut bind = |name: &str, expression: &str| {
            let parameter = by_owner
                .get(&(&feature.id, name, expression))
                .copied()
                .flatten();
            let option = parameter.and_then(binding);
            match (CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name), option) {
                (Some(key), Some(value)) if !native_options.contains_key(&key) => {
                    native_options.insert(key, value);
                    true
                }
                (Some(key), Some(value)) if native_options.get(&key) == Some(&value) => true,
                _ => false,
            }
        };
        if let LegacyOperation::Native { parameters, .. } = operation {
            for (name, expression) in parameters {
                if !bind(name.as_str(), expression) {
                    losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
                        "feature {}: native parameter {} is not stated in the design operation.",
                        feature.id, name
                    )));
                }
            }
        }
        for (name, value) in &source.source_properties {
            if name
                .as_str()
                .strip_prefix("parameter:")
                .is_some_and(|name| bind(name, value))
            {
                continue;
            }
            losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: source property {} is not stated in the design operation.",
                feature.id, name
            )));
        }
        if !matches!(
            operation,
            LegacyOperation::Native { .. }
                | LegacyOperation::ReferenceImage { .. }
                | LegacyOperation::TreeNode { .. }
                | LegacyOperation::StoredGeometry { .. }
        ) {
            losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: the native design operation does not state its operands.",
                feature.id
            )));
        }
    }
}

fn binding(parameter: &DesignParameter) -> Option<NativeOption> {
    let id = parameter.id.clone();
    Some(match parameter.kind.as_ref()? {
        ValueKind::Quantity(Quantity::LENGTH) => NativeOption::Length(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::ANGLE) => NativeOption::Angle(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::REAL) => NativeOption::Real(Dimension::Parameter(id)),
        ValueKind::Integer => NativeOption::Integer(Dimension::Parameter(id)),
        ValueKind::Boolean => NativeOption::Bool(Dimension::Parameter(id)),
        ValueKind::Text => NativeOption::Text(Dimension::Parameter(id)),
        ValueKind::Quantity(_) | ValueKind::Native(_) => return None,
    })
}
