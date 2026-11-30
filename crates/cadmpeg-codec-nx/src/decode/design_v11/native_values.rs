// SPDX-License-Identifier: Apache-2.0
//! Values of NX operations that remain native in the design layer.

use std::collections::{BTreeMap, BTreeSet};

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
    uses: &[crate::native::StatedParameterUse],
    model: &Model,
    losses: &mut Vec<LossNote>,
) {
    let projected = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    let mut legacy = BTreeMap::new();
    for feature in &model.features {
        legacy
            .entry(&feature.id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(feature));
    }
    for feature in features {
        let feature_id = feature.id.clone();
        let FeatureOperation::Native { native_options, .. } = &mut feature.definition.operation
        else {
            continue;
        };
        let mut bound = BTreeSet::new();
        for parameter_use in uses
            .iter()
            .filter(|parameter_use| parameter_use.consumer == feature_id.as_str())
        {
            let Some(id) = crate::native::expression_parameter_id(&parameter_use.expression) else {
                continue;
            };
            let Some(parameter) = projected.get(&id).copied() else {
                continue;
            };
            let Some(option) = binding(parameter) else {
                continue;
            };
            let Some(key) = consumer_key(&parameter_use.id) else {
                continue;
            };
            if let Some(name) = parameter.name.as_ref() {
                bound.insert(name.as_str());
            }
            native_options.insert(key, option);
        }
        let Some(Some(source)) = legacy.get(&feature_id) else {
            continue;
        };
        let operation = source.evaluation.definition().operation();
        if let LegacyOperation::Native { parameters, .. } = operation {
            for name in parameters.keys() {
                if bound.contains(name.as_str()) {
                    continue;
                }
                losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                    "feature {feature_id}: native parameter {name} is not stated in the design operation."
                )));
            }
        } else if !matches!(
            operation,
            LegacyOperation::TreeNode { .. } | LegacyOperation::StoredGeometry { .. }
        ) {
            losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {feature_id}: the native design operation does not state its operands."
            )));
        }
    }
}

/// `nx:` plus the use id. The id already starts with the codec, so the name
/// passed to [`CodecName`] is the id without that prefix.
fn consumer_key(id: &str) -> Option<CodecName> {
    let name = id.strip_prefix("nx:").unwrap_or(id);
    CodecName::new(&cadmpeg_ir::codec_id!("nx"), name)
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
