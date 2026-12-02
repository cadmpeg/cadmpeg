use super::{native_stream, project_face_selection, ProjectInputs};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::sheet_metal::{
    SheetMetalRefoldConstruction, SheetMetalUnfoldConstruction,
};
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{FeatureDefinition, FeatureOperation},
};
use std::collections::HashMap;

pub(super) fn unfold(
    scope: &DesignParameterScope,
    inputs: &ProjectInputs<'_>,
) -> Result<FeatureDefinition, CodecError> {
    let mut construction = SheetMetalUnfoldConstruction::default();
    if let Some(operation) = scope.unfold_operation() {
        construction.all_bends = match operation.control.value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let selection = |index| -> Result<FaceSelection, CodecError> {
            let mut groups = inputs.construction_groups.iter().filter(|group| {
                group.scope_record_index == scope.record_index
                    && group.record_index == index
                    && native_stream(&group.id) == native_stream(&scope.id)
            });
            let first = groups.next();
            let value = if groups.next().is_none() {
                match first {
                    Some(group) => project_face_selection(
                        scope,
                        group,
                        inputs.face_operands,
                        inputs.histories,
                    )?,
                    None => FaceSelection::Native(scope.id.clone()),
                }
            } else {
                FaceSelection::Native(scope.id.clone())
            };
            Ok(value)
        };
        construction.stationary = Some(selection(operation.stationary_group.value)?);
        construction.bends = Some(selection(operation.bend_group.value)?);
        construction.neutral_factor = operation
            .rule_material_scalar
            .as_ref()
            .map(|value| value.value);
    }
    Ok(FeatureDefinition::Operation(
        FeatureOperation::SheetMetalUnfold { construction },
    ))
}

pub(super) fn refold(
    scope: &DesignParameterScope,
    inputs: &ProjectInputs<'_>,
    ids: &HashMap<(&str, u32), FeatureId>,
    ordinals: &HashMap<(&str, u32), u64>,
) -> FeatureDefinition {
    let source = (|| {
        let operation = scope.refold_operation()?;
        let stream = native_stream(&scope.id)?;
        let [source] = operation.preceding_unfolds.as_slice() else {
            return None;
        };
        if !inputs.scopes.iter().any(|candidate| {
            candidate.record_index == *source
                && native_stream(&candidate.id) == Some(stream)
                && candidate.kind() == DesignFeatureKind::Unfold
        }) {
            return None;
        }
        let source_ordinal = ordinals.get(&(stream, *source))?;
        let target_ordinal = ordinals.get(&(stream, scope.record_index))?;
        if source_ordinal >= target_ordinal {
            return None;
        }
        ids.get(&(stream, *source)).cloned()
    })();
    FeatureDefinition::Operation(FeatureOperation::SheetMetalRefold {
        construction: SheetMetalRefoldConstruction { unfold: source },
    })
}

#[cfg(test)]
mod tests;
