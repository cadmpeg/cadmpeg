// SPDX-License-Identifier: Apache-2.0
//! The classified effect of a feature's history step on the part solids,
//! stated on the features that stay native
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::CadIr;

use crate::feature::step_effects::StepEffect;

/// State the classified step effect of each feature that stays native as the
/// native option `inventor:step_effect`. A feature whose step is not
/// classified carries no option.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    effects: &BTreeMap<String, StepEffect>,
) -> Result<(), CodecError> {
    for feature in &mut ir.design.features {
        let (FeatureOperation::Native { native_options, .. }
        | FeatureOperation::Unresolved { native_options, .. }) = &mut feature.definition.operation
        else {
            continue;
        };
        let Some(effect) = feature
            .native_ref
            .as_ref()
            .and_then(|native| effects.get(native.as_str()))
            .copied()
        else {
            continue;
        };
        let text = NonBlankString::new(effect.as_str())
            .ok_or_else(|| CodecError::malformed("Inventor step effect name is blank"))?;
        ctx.charge_entities(1, "state an Inventor feature step effect")?;
        native_options.insert(
            cadmpeg_ir::codec_name!("inventor:step_effect"),
            NativeOption::Text(Dimension::Literal(text)),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
