// SPDX-License-Identifier: Apache-2.0
//! The expressions an NX operation consumes.
//!
//! A parameter use states no operand role. Where no operand of the design
//! operation states the parameter, it is an option of the operation under the
//! use's own name.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::Sketch;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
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
        None => native_options(&mut stated.operation),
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
            .and_then(option);
        match (key(&parameter_use.id), option, options.as_deref_mut()) {
            (Some(key), Some(option), Some(options)) => {
                options.insert(key, option);
            }
            _ => losses.push(NxLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: parameter use {} of expression {} is not stated in the design operation.",
                operation.id, parameter_use.id, parameter_use.expression
            ))),
        }
    }
}

/// `nx:` plus the use id. The id already starts with the codec, so the name
/// passed to [`CodecName`] is the id without that prefix.
fn key(id: &str) -> Option<CodecName> {
    let name = id.strip_prefix("nx:").unwrap_or(id);
    CodecName::new(&cadmpeg_ir::codec_id!("nx"), name)
}

fn option(parameter: &DesignParameter) -> Option<NativeOption> {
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

/// The options of an operation the decoder states, where its form holds any.
fn native_options(operation: &mut FeatureOperation) -> Option<&mut NativeOptions> {
    Some(match operation {
        FeatureOperation::Datum(value) => &mut value.native_options,
        FeatureOperation::Extrude(value) => &mut value.native_options,
        FeatureOperation::Rib(value) => &mut value.native_options,
        FeatureOperation::Primitive(value) => &mut value.native_options,
        FeatureOperation::Fillet(value) => &mut value.native_options,
        FeatureOperation::Chamfer(value) => &mut value.native_options,
        FeatureOperation::Shell(value) => &mut value.native_options,
        FeatureOperation::Draft(value) => &mut value.native_options,
        FeatureOperation::Thicken(value) => &mut value.native_options,
        FeatureOperation::Offset(value) => &mut value.native_options,
        FeatureOperation::Hole(value) => &mut value.native_options,
        FeatureOperation::Thread(value) => &mut value.native_options,
        FeatureOperation::Pattern(value) => &mut value.native_options,
        FeatureOperation::Combine(value) => &mut value.native_options,
        FeatureOperation::Split(value) => &mut value.native_options,
        FeatureOperation::DeleteBodies(value) => &mut value.native_options,
        FeatureOperation::Extract(value) => &mut value.native_options,
        FeatureOperation::DeleteFaces(value) => &mut value.native_options,
        FeatureOperation::Patch(value) => &mut value.native_options,
        FeatureOperation::Knit(value) => &mut value.native_options,
        FeatureOperation::Extend(value) => &mut value.native_options,
        FeatureOperation::Curve(value) => &mut value.native_options,
        FeatureOperation::Unresolved { native_options, .. }
        | FeatureOperation::Stored { native_options, .. }
        | FeatureOperation::Native { native_options, .. } => native_options,
        _ => return None,
    })
}
