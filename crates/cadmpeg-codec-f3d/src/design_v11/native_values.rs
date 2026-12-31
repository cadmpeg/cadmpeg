// SPDX-License-Identifier: Apache-2.0
//! The parameters of operations that remain native or unresolved in the design
//! layer, of component patterns whose layout is not read, and of couplings,
//! whose ratio is the quotient of two parameters.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{JointKind, PatternLayout, Spacing};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;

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
        let native_options = match &mut feature.definition.operation {
            FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Unresolved { native_options, .. } => native_options,
            FeatureOperation::Joint(joint) if matches!(joint.kind, JointKind::Coupling { .. }) => {
                &mut joint.native_options
            }
            FeatureOperation::ComponentPattern(pattern) if unread(&pattern.layout) => {
                &mut pattern.native_options
            }
            _ => continue,
        };
        let mut unstated = Vec::new();
        for parameter in owned.get(&feature.id).into_iter().flatten() {
            let option = NativeOption::of_parameter(parameter);
            if native_options
                .values()
                .any(|held| Some(held) == option.as_ref())
            {
                continue;
            }
            let key = parameter
                .name
                .as_ref()
                .and_then(|name| CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name.as_str()));
            if !key.zip(option).is_some_and(|(key, option)| {
                cadmpeg_ir::design::options::state_option(native_options, key, option)
            }) {
                unstated.push(parameter.id.as_str());
            }
        }
        if !unstated.is_empty() {
            losses.push(
                F3dLossCode::FeatureNativeValueOmitted
                    .note(format!(
                        "feature {}: the design operation does not state the parameters {}.",
                        feature.id,
                        unstated
                            .iter()
                            .collect::<crate::loss::named_records::NamedRecords>()
                    ))
                    .with_entity(feature.id.as_str()),
            );
        }
    }
}

fn unread(layout: &PatternLayout) -> bool {
    match layout {
        PatternLayout::Native(_) => true,
        PatternLayout::Circular(circle) => matches!(
            circle.angular.spacing,
            Spacing::Span {
                count: None,
                span: None
            }
        ),
        _ => false,
    }
}
