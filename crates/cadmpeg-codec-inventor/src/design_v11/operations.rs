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
mod recorded;
mod selections;
mod sheet_metal;
mod swept;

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
        let key = source.native_ref.as_deref().unwrap_or("");
        let cursor = std::cell::RefCell::new(selections::ReadOperands::new(
            &[],
            reads.maps.profiles.get(key).map_or(&[], Vec::as_slice),
        ));
        let recorded = source
            .native_ref
            .as_deref()
            .and_then(|id| reads.operations.get(id));
        let (mut definition, reason, partial) = definition(
            source,
            selections::SketchData {
                sketches: ir.model.sketches.as_slice(),
                entities,
                arrangements: Some(&arrangements),
                operands: reads.recorded.then_some(&cursor),
            },
            &ir.model.feature_input_topologies,
            reads
                .recorded
                .then(|| match reads.maps.stored.get(&source.id) {
                    Some(ids) => ids.as_slice(),
                    None => &[],
                }),
            recorded,
        )?;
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
        if partial || (reads.recorded && cursor.borrow().missed) {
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

fn restore<'a>(sketches: selections::SketchData<'a>, saved: Option<selections::ReadOperands<'a>>) {
    if let (Some(cursor), Some(saved)) = (sketches.operands, saved) {
        *cursor.borrow_mut() = saved;
    }
}

fn definition(
    source: &cadmpeg_ir::features::Feature,
    sketches: selections::SketchData<'_>,
    inputs: &[cadmpeg_ir::features::evaluation::FeatureInputTopology],
    stored: Option<&[cadmpeg_ir::ids::BodyId]>,
    recorded: Option<&crate::feature::operation::Operation>,
) -> Result<(FeatureDefinition, Option<&'static str>, bool), CodecError> {
    let operation = source.evaluation.definition().operation();
    if let Some(recorded) = recorded {
        let (operation, reason, partial) = recorded::stated(recorded, sketches);
        return Ok((finish(source, operation, stored), reason, partial));
    }
    if let Some(family) = crate::feature::operation::family_of(operation) {
        return Ok((
            finish(
                source,
                cadmpeg_ir::design::feature::FeatureOperation::unresolved(family),
                stored,
            ),
            Some("the operation has operands outside the v11 operation contract"),
            false,
        ));
    }
    let saved = sketches.operands.map(|cursor| *cursor.borrow());
    let (operation, reason, partial) = match typed(operation, sketches, inputs) {
        Ok(value) => (value, None, false),
        Err(reason) => {
            restore(sketches, saved);
            let mut partial_operation = operation.clone();
            if let LegacyOperation::Extrude {
                extent,
                inner_wire_taper,
                ..
            } = &mut partial_operation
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
                match typed(&partial_operation, sketches, inputs) {
                    Ok(value) if reason == "the extrusion draft sign and neutral plane require a source reading" => {
                        (value, Some(reason), true)
                    }
                    _ => {
                        restore(sketches, saved);
                        (super::operation(operation)?, Some(reason), false)
                    }
                }
            } else {
                let removed = match &mut partial_operation {
                    LegacyOperation::SheetMetalUnfold { construction } => {
                        construction.neutral_factor.take().is_some()
                    }
                    LegacyOperation::SheetMetalRefold { construction } => {
                        construction.unfold.take().is_some()
                    }
                    LegacyOperation::SheetMetalContourFlange { construction } => {
                        construction.neutral_factor.take().is_some()
                    }
                    _ => false,
                };
                match (removed, typed(&partial_operation, sketches, inputs)) {
                    (true, Ok(value)) => (value, Some(reason), true),
                    _ => {
                        restore(sketches, saved);
                        (super::operation(operation)?, Some(reason), false)
                    }
                }
            }
        }
    };
    Ok((finish(source, operation, stored), reason, partial))
}

fn stored_bodies(
    source: &cadmpeg_ir::features::Feature,
    stored: Option<&[cadmpeg_ir::ids::BodyId]>,
) -> Option<Vec<cadmpeg_ir::ids::BodyId>> {
    match stored {
        Some(ids) => (!ids.is_empty()).then(|| ids.to_vec()),
        None => {
            (!source.evaluation.outputs().is_empty()).then(|| source.evaluation.outputs().clone())
        }
    }
}

fn finish(
    source: &cadmpeg_ir::features::Feature,
    mut operation: FeatureOperation,
    stored: Option<&[cadmpeg_ir::ids::BodyId]>,
) -> FeatureDefinition {
    if let FeatureOperation::Stored { bodies, .. } = &mut operation {
        *bodies = stored_bodies(source, stored);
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
    result
}

type Projected<T> = Result<T, &'static str>;

fn typed(
    operation: &LegacyOperation,
    sketches: selections::SketchData<'_>,
    inputs: &[cadmpeg_ir::features::evaluation::FeatureInputTopology],
) -> Projected<FeatureOperation> {
    if let Some(value) = dressup::operation(operation, sketches, inputs) {
        return value;
    }
    if let Some(value) = body::operation(operation, sketches.operands) {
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
