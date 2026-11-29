// SPDX-License-Identifier: Apache-2.0
//! Values of NX operations that remain native in the design layer.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::NxLossCode;

pub(super) fn project(
    features: &mut [Feature],
    parameters: &[DesignParameter],
    model: &Model,
    losses: &mut Vec<LossNote>,
) {
    let projected = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    let mut consumers = BTreeMap::<(&str, &str, &str), Option<&DesignParameter>>::new();
    for parameter in &model.parameters {
        let design = projected.get(&parameter.id).copied();
        for (_, consumer) in parameter
            .properties
            .iter()
            .filter(|(key, _)| key.as_str().starts_with("consumer."))
        {
            consumers
                .entry((
                    consumer.as_str(),
                    parameter.name.as_str(),
                    parameter.expression.as_str(),
                ))
                .and_modify(|known| {
                    if known.map(|known| &known.id) != design.map(|design| &design.id) {
                        *known = None;
                    }
                })
                .or_insert(design);
        }
    }
    let mut legacy = BTreeMap::new();
    for feature in &model.features {
        legacy
            .entry(&feature.id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(feature));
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
        if let LegacyOperation::Native { parameters, .. } = operation {
            for (name, expression) in parameters {
                let option = consumers
                    .get(&(feature.id.as_str(), name.as_str(), expression.as_str()))
                    .copied()
                    .flatten()
                    .and_then(binding);
                let key = CodecName::new(&cadmpeg_ir::codec_id!("nx"), name.as_str());
                match (key, option) {
                    (Some(key), Some(option)) => {
                        native_options.insert(key, option);
                    }
                    _ => losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                        "feature {}: native parameter {} is not stated in the design operation.",
                        feature.id, name
                    ))),
                }
            }
        } else if !matches!(
            operation,
            LegacyOperation::TreeNode { .. } | LegacyOperation::StoredGeometry { .. }
        ) {
            losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: the native design operation does not state its operands.",
                feature.id
            )));
        }
        if !source.source_properties.is_empty() {
            let names = source
                .source_properties
                .keys()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: source properties {} are not stated in the design operation.",
                feature.id, names
            )));
        }
    }
}

fn binding(parameter: &DesignParameter) -> Option<NativeOption> {
    let id = parameter.id.clone();
    Some(match &parameter.kind {
        ValueKind::Quantity(Quantity::LENGTH) => NativeOption::Length(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::ANGLE) => NativeOption::Angle(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::REAL) => NativeOption::Real(Dimension::Parameter(id)),
        ValueKind::Integer => NativeOption::Integer(Dimension::Parameter(id)),
        ValueKind::Boolean => NativeOption::Bool(Dimension::Parameter(id)),
        ValueKind::Text => NativeOption::Text(Dimension::Parameter(id)),
        ValueKind::Quantity(_) | ValueKind::Native(_) => return None,
    })
}
