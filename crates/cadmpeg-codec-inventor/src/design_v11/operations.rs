// SPDX-License-Identifier: Apache-2.0
//! Typed operations from the admitted Inventor operands.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::InventorLossCode;

mod body;
mod recorded;
mod selections;
mod swept;

pub(super) use selections::edge_witness;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &[crate::feature::PmDcFeature],
    parameters: &[crate::design::PmDcParameter],
    reads: super::Reads<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.product_definitions.is_empty() {
        return Ok(());
    }
    // One arrangement per sketch serves every feature that cuts it.
    let arrangements = cadmpeg_ir::design::regions::Arrangements::default();
    let from_reads = reads
        .sketches
        .entities
        .iter()
        .filter_map(crate::sketch::read::arena_entity)
        .collect::<Vec<_>>();
    let entities = if from_reads.is_empty() {
        ir.model.sketch_entities.as_slice()
    } else {
        from_reads.as_slice()
    };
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
        let Some(recorded) = source
            .native_ref
            .as_deref()
            .and_then(|id| reads.operations.get(id))
        else {
            continue;
        };
        let index = ir
            .design
            .features
            .binary_search_by(|item| item.id.cmp(&source.id))
            .map_err(|_| {
                CodecError::malformed("Inventor v11 feature is absent from its history")
            })?;
        let target = &mut ir.design.features[index];
        ctx.charge_entities(1, "project Inventor v11 operation")?;
        let (operation, reason, partial) = recorded::stated(
            recorded,
            selections::SketchData {
                sketches: ir.model.sketches.as_slice(),
                entities,
                arrangements: Some(&arrangements),
            },
        );
        let mut definition = FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        };
        if let Some(record) = source
            .native_ref
            .as_ref()
            .and_then(|id| records.get(id))
            .and_then(Option::as_ref)
        {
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
            if let FeatureOperation::Extrude(extrude) = &mut definition.operation {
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
                                *amount = Some(Dimension::Parameter(id));
                            }
                        }
                    }
                }
            }
            bind_operands(
                &mut definition.operation,
                source.source_tag.as_deref(),
                &binding,
            );
        }
        target.definition = definition;
        if partial {
            target.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        }
        if let Some(reason) = reason {
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {} has an incomplete operation: {reason}.",
                source.id
            )));
        }
    }
    Ok(())
}

fn bind_operands(
    operation: &mut FeatureOperation,
    tag: Option<&str>,
    binding: &impl Fn(usize) -> Option<cadmpeg_ir::features::ParameterId>,
) {
    use cadmpeg_ir::design::ops::dressup::{HoleBottom, HoleHead, HoleShape};
    use cadmpeg_ir::design::ops::shared::Limit;
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    use cadmpeg_ir::design::options::Thickness;

    fn set<T>(dimension: &mut Option<Dimension<T>>, id: Option<cadmpeg_ir::features::ParameterId>) {
        if let (Some(dimension), Some(id)) = (dimension, id) {
            *dimension = Dimension::Parameter(id);
        }
    }

    match (tag, operation) {
        (Some("hole"), FeatureOperation::Hole(hole)) => {
            if let Some(Limit::Amount(amount)) = &mut hole.extent {
                if let Some(id) = binding(2) {
                    *amount = Dimension::Parameter(id);
                }
            }
            if let HoleShape::Bore(bore) = &mut hole.shape {
                set(&mut bore.diameter, binding(1));
                match &mut bore.head {
                    Some(HoleHead::Counterbore { diameter, depth }) => {
                        set(diameter, binding(3));
                        set(depth, binding(4));
                    }
                    Some(HoleHead::Countersink(cone)) => {
                        set(&mut cone.diameter, binding(3));
                        set(&mut cone.angle, binding(5));
                    }
                    _ => {}
                }
                if let Some(HoleBottom::DrillPoint { angle, .. }) = &mut bore.bottom {
                    set(angle, binding(6));
                }
            }
        }
        (Some("shell"), FeatureOperation::Shell(shell)) => {
            if let Some(Thickness::OneSide { value, .. }) = &mut shell.thickness {
                if let Some(id) = binding(3) {
                    *value = Some(Dimension::Parameter(id));
                }
            }
        }
        (Some("thicken"), FeatureOperation::Thicken(thicken)) => {
            match (&mut thicken.thickness, binding(6)) {
                (Some(Thickness::OneSide { value, .. }), Some(id)) => {
                    *value = Some(Dimension::Parameter(id));
                }
                (Some(Thickness::Symmetric(value)), Some(id)) => {
                    *value = Dimension::Parameter(id);
                }
                _ => {}
            }
        }
        (Some("sheet_metal_face"), FeatureOperation::SheetMetal(sheet)) => {
            if let SheetMetalKind::Wall { thickness, .. } = &mut sheet.kind {
                set(thickness, binding(3));
            }
        }
        _ => {}
    }
}

type Projected<T> = Result<T, &'static str>;

#[cfg(test)]
mod tests;
