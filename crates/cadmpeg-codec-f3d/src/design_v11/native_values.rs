// SPDX-License-Identifier: Apache-2.0
//! The parameters of operations that remain native or unresolved in the design
//! layer.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

/// State each parameter that such a feature owns as an option of its operation,
/// where no option states it. A loss names each that no option can state.
pub(super) fn project(
    features: &mut [Feature],
    parameters: &[DesignParameter],
    losses: &mut Vec<LossNote>,
) {
    let mut owned = BTreeMap::<&FeatureId, Vec<&DesignParameter>>::new();
    for parameter in parameters {
        if let Some(ParameterOwner::Feature(owner)) = &parameter.owner {
            owned.entry(owner).or_default().push(parameter);
        }
    }
    for feature in features {
        let (FeatureOperation::Native { native_options, .. }
        | FeatureOperation::Unresolved { native_options, .. }) = &mut feature.definition.operation
        else {
            continue;
        };
        let mut unstated = Vec::new();
        for parameter in owned.get(&feature.id).into_iter().flatten() {
            let option = binding(parameter);
            if native_options
                .values()
                .any(|held| Some(held) == option.as_ref())
            {
                continue;
            }
            let key = parameter
                .name
                .as_ref()
                .and_then(|name| CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name.as_str()))
                .filter(|key| !native_options.contains_key(key));
            match (key, option) {
                (Some(key), Some(option)) => {
                    native_options.insert(key, option);
                }
                _ => unstated.push(parameter.id.as_str()),
            }
        }
        if !unstated.is_empty() {
            losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: the design operation does not state the parameters {}.",
                feature.id,
                unstated.join(", ")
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
