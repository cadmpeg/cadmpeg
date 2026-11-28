// SPDX-License-Identifier: Apache-2.0
//! Typed operations from the admitted Inventor operands.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::InventorLossCode;

mod body;
mod dressup;
mod selections;
mod sheet_metal;
mod swept;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &[crate::feature::PmDcFeature],
    parameters: &[crate::design::PmDcParameter],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.product_definitions.is_empty() {
        return Ok(());
    }
    // One arrangement per sketch serves every feature that cuts it.
    let arrangements = cadmpeg_ir::design::regions::Arrangements::default();
    let records = cadmpeg_core::decode::unique_index(records.iter().map(|r| (r.id(), r)));
    let parameters = cadmpeg_core::decode::unique_index(parameters.iter().map(|p| {
        (
            (p.identity.segment_token.as_str(), p.identity.record_ordinal),
            p,
        )
    }));
    let values = cadmpeg_core::decode::unique_index(
        ir.model
            .parameters
            .iter()
            .filter_map(|p| Some((p.native_ref.as_deref()?, &p.id))),
    );
    for source in &ir.model.features {
        if let LegacyOperation::Native { parameters, .. } =
            source.evaluation.definition().operation()
        {
            if !parameters.is_empty() {
                losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                    "Feature {} has unstated native operation parameters.",
                    source.id
                )));
            }
        }
        if !projects(source.evaluation.definition().operation()) {
            continue;
        }
        let index = ir
            .design
            .features
            .binary_search_by(|item| item.id.cmp(&source.id))
            .map_err(|_| {
                CodecError::malformed("Inventor v11 feature is absent from its history")
            })?;
        let target = &mut ir.design.features[index];
        ctx.charge_entities(1, "project Inventor v11 operation")?;
        let (mut definition, reason) = definition(
            source,
            selections::SketchData {
                sketches: ir.model.sketches.as_slice(),
                entities: ir.model.sketch_entities.as_slice(),
                arrangements: Some(&arrangements),
            },
            &ir.model.feature_input_topologies,
        )?;
        if let Some(record) = source
            .native_ref
            .as_ref()
            .and_then(|id| records.get(id))
            .and_then(Option::as_ref)
        {
            if let FeatureOperation::Extrude(extrude) = &mut definition.operation {
                let binding = |slot: usize| {
                    let ordinal = record.properties.references().get(slot)?.record_ordinal()?;
                    let parameter = parameters
                        .get(&(record.identity.segment_token.as_str(), ordinal))?
                        .as_ref()?;
                    values
                        .get(parameter.id().as_str())?
                        .as_ref()
                        .copied()
                        .cloned()
                };
                if let Some(span) = &mut extrude.span {
                    use cadmpeg_ir::design::ops::shared::{Limit, Span};
                    let bind = |limit: &mut Limit<_>, slot| {
                        if let (Limit::Amount(amount), Some(id)) = (limit, binding(slot)) {
                            *amount = Dimension::Parameter(id);
                        }
                    };
                    match span {
                        Span::Between { start, end } => {
                            bind(end, 4);
                            bind(start, 27);
                        }
                        Span::Symmetric { amount, .. } => {
                            if let Some(id) = binding(4) {
                                *amount = Dimension::Parameter(id);
                            }
                        }
                    }
                }
            }
        }
        target.definition = definition;
        if let Some(reason) = reason {
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {} has an incomplete operation: {reason}.",
                source.id
            )));
        }
    }
    Ok(())
}

fn projects(operation: &LegacyOperation) -> bool {
    !matches!(
        operation,
        LegacyOperation::Native { .. }
            | LegacyOperation::Unresolved { .. }
            | LegacyOperation::TreeNode { .. }
            | LegacyOperation::Sketch { .. }
            | LegacyOperation::SpatialSketch { .. }
            | LegacyOperation::SketchBlockDefinition { .. }
            | LegacyOperation::DatumPrincipalPlane { .. }
            | LegacyOperation::DatumPlane { .. }
            | LegacyOperation::DatumThreePointPlane { .. }
            | LegacyOperation::DatumOffsetPlane { .. }
            | LegacyOperation::DatumAxis { .. }
            | LegacyOperation::DatumPoint { .. }
            | LegacyOperation::DatumCoordinateSystem { .. }
    )
}

fn definition(
    source: &cadmpeg_ir::features::Feature,
    sketches: selections::SketchData<'_>,
    inputs: &[cadmpeg_ir::features::evaluation::FeatureInputTopology],
) -> Result<(FeatureDefinition, Option<&'static str>), CodecError> {
    let operation = source.evaluation.definition().operation();
    let (mut operation, reason) = match typed(operation, sketches, inputs) {
        Ok(value) => (value, None),
        Err(reason) => {
            let mut partial = operation.clone();
            if let LegacyOperation::Extrude {
                extent,
                inner_wire_taper,
                ..
            } = &mut partial
            {
                match extent {
                    cadmpeg_ir::features::extents::ExtrudeExtent::OneSided { side }
                    | cadmpeg_ir::features::extents::ExtrudeExtent::Symmetric { side } => {
                        side.draft = None;
                    }
                    cadmpeg_ir::features::extents::ExtrudeExtent::TwoSided { first, second } => {
                        first.draft = None;
                        second.draft = None;
                    }
                }
                *inner_wire_taper = None;
                match typed(&partial, sketches, inputs) {
                    Ok(value) if reason == "the extrusion draft sign and neutral plane require a source reading" => (value, Some(reason)),
                    _ => (super::operation(operation)?, Some(reason)),
                }
            } else {
                (super::operation(operation)?, Some(reason))
            }
        }
    };
    if let FeatureOperation::Stored { bodies, .. } = &mut operation {
        *bodies =
            (!source.evaluation.outputs().is_empty()).then(|| source.evaluation.outputs().clone());
    }
    let mut result = FeatureDefinition {
        operation,
        assembly: None,
        refine: None,
        fuzzy_tolerance: None,
    };
    if let cadmpeg_ir::features::FeatureDefinition::PostProcess {
        refine,
        fuzzy_tolerance,
        ..
    } = source.evaluation.definition()
    {
        use cadmpeg_ir::design::feature::FuzzyTolerance;
        result.refine = Some(*refine);
        result.fuzzy_tolerance = Some(match fuzzy_tolerance {
            cadmpeg_ir::features::operation_settings::FuzzyTolerance::KernelDefault => {
                FuzzyTolerance::KernelDefault
            }
            cadmpeg_ir::features::operation_settings::FuzzyTolerance::Automatic => {
                FuzzyTolerance::Automatic
            }
            cadmpeg_ir::features::operation_settings::FuzzyTolerance::Explicit(value) => {
                FuzzyTolerance::Explicit(Dimension::Literal(*value))
            }
        });
    }
    Ok((result, reason))
}

type Projected<T> = Result<T, &'static str>;

fn typed(
    operation: &LegacyOperation,
    sketches: selections::SketchData<'_>,
    inputs: &[cadmpeg_ir::features::evaluation::FeatureInputTopology],
) -> Projected<FeatureOperation> {
    if let Some(value) = swept::operation(operation, sketches) {
        return value;
    }
    if let Some(value) = dressup::operation(operation, sketches, inputs) {
        return value;
    }
    if let Some(value) = body::operation(operation) {
        return value;
    }
    if let Some(value) = sheet_metal::operation(operation, sketches) {
        return value;
    }
    match operation {
        LegacyOperation::StoredGeometry {} => Ok(FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
        }),
        _ => Err("the operation has operands outside the v11 operation contract"),
    }
}

#[cfg(test)]
mod tests;
