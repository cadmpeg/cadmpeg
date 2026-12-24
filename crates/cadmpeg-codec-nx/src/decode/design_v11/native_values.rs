// SPDX-License-Identifier: Apache-2.0
//! The expressions an NX operation consumes.
//!
//! A parameter use states no operand role. Where no operand of the design
//! operation states the parameter, it is an option of the operation under the
//! use's own name.

use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::Sketch;
use cadmpeg_ir::design::options::{state_option, NativeOption};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::report::loss::LossNote;

use super::operation::Stated;
use crate::loss::NxLossCode;
use crate::native::operation::Operation;

/// States each use of `operation` that no operand states as an option of the
/// design operation, or of the sketch that a sketch operation owns. A use that
/// has no option form charges a loss.
pub(super) fn bind(
    operation: &Operation,
    stated: &mut Stated,
    sketch: Option<&mut Sketch>,
    parameters: &[DesignParameter],
    losses: &mut Vec<LossNote>,
) {
    let mut options = match sketch {
        Some(sketch) => Some(&mut sketch.native_options),
        None => stated.operation.native_options_mut(),
    };
    if !operation.parents.is_empty() {
        let picks = operation
            .parents
            .iter()
            .cloned()
            .map(|parent| Picked {
                target: PickTarget::Feature(parent),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            })
            .collect();
        match (Members::new(picks), options.as_deref_mut()) {
            (Ok(picks), Some(options)) => {
                options.insert(
                    cadmpeg_ir::codec_name!("nx:parents"),
                    NativeOption::OrderedSelection(Selection {
                        at: Anchor::Input,
                        picks: Picks::Named(picks),
                        native: None,
                    }),
                );
            }
            _ => losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: its feature dependencies are not stated in the design operation.",
                operation.id
            ))),
        }
    }
    for parameter_use in &operation.uses {
        if stated.bound.contains(&parameter_use.id) {
            continue;
        }
        let option = crate::native::expression_parameter_id(&parameter_use.expression)
            .and_then(|id| parameters.iter().find(|parameter| parameter.id == id))
            .and_then(NativeOption::of_parameter);
        let is_stated = key(&parameter_use.id)
            .zip(option)
            .zip(options.as_deref_mut())
            .is_some_and(|((key, option), options)| state_option(options, key, option));
        if !is_stated {
            losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: parameter use {} of expression {} is not stated in the design operation.",
                operation.id, parameter_use.id, parameter_use.expression
            )));
        }
    }
}

/// `nx:` plus the use id. The id already starts with the codec, so the name
/// passed to [`CodecName`] is the id without that prefix.
fn key(id: &str) -> Option<CodecName> {
    let name = id.strip_prefix("nx:").unwrap_or(id);
    CodecName::new(&cadmpeg_ir::codec_id!("nx"), name)
}
