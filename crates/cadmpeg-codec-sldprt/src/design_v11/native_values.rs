// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{BlankText, NativeOption};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::report::loss::LossNote;

use super::parameters::Entries;
use crate::loss::SldprtLossCode;

pub(super) fn project(
    features: &mut [Feature],
    parameters: &[DesignParameter],
    model: &Model,
    entries: &Entries<'_>,
    losses: &mut Vec<LossNote>,
) {
    let mut legacy = BTreeMap::new();
    for feature in &model.features {
        legacy
            .entry(&feature.id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(feature));
    }
    let parameters = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    for feature in features {
        let FeatureOperation::Native { native_options, .. } = &mut feature.definition.operation
        else {
            continue;
        };
        let Some(Some(source)) = legacy.get(&feature.id) else {
            continue;
        };
        let operation = source.evaluation.definition().operation();
        if let LegacyOperation::Native {
            parameters: native, ..
        } = operation
        {
            for name in native.keys() {
                let option = entries
                    .owned(&feature.id, name.as_str())
                    .and_then(|id| parameters.get(id).copied())
                    .and_then(binding);
                let key = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name.as_str());
                match (key, option) {
                    (Some(key), Some(option)) => {
                        native_options.insert(key, option);
                    }
                    _ => losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                        "feature {}: native parameter {} is not stated in the design operation.",
                        feature.id, name
                    ))),
                }
            }
        } else if !matches!(
            operation,
            LegacyOperation::TreeNode { .. } | LegacyOperation::StoredGeometry { .. }
        ) {
            losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                "feature {}: the native design operation does not state its operands.",
                feature.id
            )));
        }
        for (name, value) in &source.source_properties {
            let option = match NonBlankString::new(value.clone()) {
                Some(value) => Some(NativeOption::Text(Dimension::Literal(value))),
                None => BlankText::new(value.clone()).map(NativeOption::Blank),
            };
            let Some((key, option)) =
                CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name.as_str()).zip(option)
            else {
                losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                    "feature {}: source property {} cannot be stated.",
                    feature.id, name
                )));
                continue;
            };
            if let std::collections::btree_map::Entry::Vacant(entry) = native_options.entry(key) {
                entry.insert(option);
            } else {
                losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                    "feature {}: source property {} conflicts with a native parameter.",
                    feature.id, name
                )));
            }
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
