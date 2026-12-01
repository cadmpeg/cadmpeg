// SPDX-License-Identifier: Apache-2.0
//! A decoder's projection of its records into the v11 design layer.
//!
//! The projection reads no source byte: it restates records the decoder
//! already read. A projection that fails is given up as one part (§3.3 of
//! the CADIR v11 specification): the design layer stays as it was before the
//! projection, and one `record.undecoded` loss names the layer.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

use crate::design::dimension::Dimension;
use crate::design::feature::FeatureOperation;
use crate::design::names::CodecName;
use crate::design::options::NativeOption;
use crate::document::{CadIr, Design};
use crate::report::loss::LossNote;
use crate::unknown::part::Cause;

pub mod fields;
pub mod restated;
mod sketch;

/// Runs `project`, the `codec` decoder's projection of the v11 design layer
/// of `ir`, as one part.
///
/// Where `project` fails with an error that does not end the session, `ir`
/// holds the design records and product definitions it held before the
/// projection, `losses` holds the losses it held before the projection and
/// one `record.undecoded` that names the layer, and the model holds the
/// restatements it held before the projection. The geometry and the model
/// records stand. Where `project` succeeds, each design feature that
/// restates a model feature under its identity states the fields it leaves
/// out ([`restated::restate_features`]).
///
/// # Errors
///
/// An error that ends the session: a refusal in force, a Session-scoped
/// resource refusal, or an I/O error; and a resource refusal while the
/// restatements are stated.
pub fn project_layer(
    ctx: &DecodeContext<'_>,
    codec: &str,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    project: impl FnOnce(&mut CadIr, &mut Vec<LossNote>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let design = ir.design.clone();
    let definitions = ir.model.product_definitions.clone();
    let restated = ir.model.restated.clone();
    let reported = losses.len();
    if let Err(error) = ctx.run_part(|| project(ir, losses))? {
        ir.design = design;
        ir.model.product_definitions = definitions;
        ir.model.restated = restated;
        losses.truncate(reported);
        losses.push(
            Cause::Undecoded.note(format!("{codec} v11 design layer is not stated: {error}")),
        );
    } else {
        name_sketch_owners(&mut ir.design, codec);
        restated::restate_features(ctx, ir)?;
    }
    Ok(())
}

/// Moves the name of each sketch that a sketch feature owns to the feature
/// (§6.1). A sketch name that differs from its feature's is the source
/// setting `<codec>:sketch_name`.
pub fn name_sketch_owners(design: &mut Design, codec: &str) {
    let mut owners = design
        .features
        .iter_mut()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Sketch(_) | FeatureOperation::SpatialSketch(_)
            )
        })
        .map(|feature| (&feature.id, &mut feature.name))
        .collect::<HashMap<_, _>>();
    let sketches = design
        .sketches
        .iter_mut()
        .map(|sketch| (&sketch.owner, &mut sketch.name, &mut sketch.source_settings))
        .chain(
            design
                .spatial_sketches
                .iter_mut()
                .map(|sketch| (&sketch.owner, &mut sketch.name, &mut sketch.source_settings)),
        );
    for (owner, name, settings) in sketches {
        let Some(owner) = owners.get_mut(owner) else {
            continue;
        };
        let Some(name) = name.take() else {
            continue;
        };
        if owner.as_ref() == Some(&name) {
            continue;
        }
        match owner {
            None => **owner = Some(name),
            Some(_) => {
                if let (Ok(key), Some(name)) = (
                    CodecName::try_from(format!("{codec}:sketch_name")),
                    NonBlankString::new(name),
                ) {
                    settings.insert(key, NativeOption::Text(Dimension::Literal(name)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
