// SPDX-License-Identifier: Apache-2.0
//! The design parameter of a parameter record, and the parameters of an
//! assembly with the constraint values that they drive (`alibre.md` §4.4 and
//! §5.2.1).

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;

use crate::assembly::{Assembly, Constraint, MateKind};
use crate::equation::{self, stored_value, value_kind};
use crate::history::{Parameter, ParameterKind};
use crate::units::{self, DisplayUnits};

/// The design parameter `id` of the record `parameter`. `expression` is the
/// one of its equation; a parameter without an equation has the literal of
/// its value.
pub(crate) fn design_parameter(
    parameter: &Parameter,
    id: ParameterId,
    scope: ProductDefinitionId,
    owner: Option<ParameterOwner>,
    expression: Option<Expression>,
    display: DisplayUnits,
) -> Result<DesignParameter, CodecError> {
    let unread = || CodecError::malformed("STEP_DATA states a parameter value that is not finite");
    let value = stored_value(parameter).ok_or_else(unread)?;
    let definition = match expression {
        Some(expression) => expression,
        None => units::literal(parameter.kind, parameter.value, display).ok_or_else(unread)?,
    };
    let mut source_settings = NativeOptions::new();
    if let Some(guid) = parameter.guid.as_deref().and_then(NonBlankString::new) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("alibre:guid"),
            NativeOption::Text(Dimension::Literal(guid)),
        );
    }
    Ok(DesignParameter {
        id,
        scope,
        owner,
        position: None,
        name: NonBlankString::new(parameter.name.clone()),
        kind: Some(value_kind(parameter.kind)),
        unit: None,
        definition: ParameterDefinition::Expression(definition),
        value: Some(value),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings,
        native_ref: None,
    })
}

/// The id of the assembly parameter of the record `record`.
fn assembly_id(record: u32) -> ParameterId {
    ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "design", "parameter"),
        record,
    )
}

/// The parameter that holds the value of `constraint`, where it reads as the
/// quantity of the constraint: a length for a distance, and an angle for an
/// angle.
pub(crate) fn driver(model: &Assembly, constraint: &Constraint) -> Option<ParameterId> {
    let kind = match constraint.kind {
        MateKind::Distance => ParameterKind::Length,
        MateKind::Angle => ParameterKind::Angle,
        MateKind::Coincident | MateKind::Concentric => return None,
    };
    let record = constraint.parameter?;
    model
        .parameters
        .iter()
        .any(|parameter| parameter.record == record && parameter.kind == kind)
        .then(|| assembly_id(record))
}

/// The parameters of the assembly `model` in the scope `scope`. `joint` gives
/// the joint of a constraint that states one, which owns the parameter of the
/// constraint. A scope holds one parameter of each name without an owner, and
/// each parameter has a name. A repeated or blank name takes the record number
/// after a `#`, and the setting `alibre:parameter-name` holds the stored name.
pub(crate) fn of_assembly(
    model: &Assembly,
    scope: &ProductDefinitionId,
    joint: impl Fn(&Constraint) -> Option<FeatureId>,
    tolerances: &Tolerances,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignParameter>, CodecError> {
    let ids: Vec<ParameterId> = model
        .parameters
        .iter()
        .map(|parameter| assembly_id(parameter.record))
        .collect();
    let equations = equation::read(&model.parameters, &ids, tolerances)?;
    let mut unowned = BTreeSet::new();
    let mut stated = Vec::new();
    for ((parameter, id), equation) in model.parameters.iter().zip(ids).zip(equations) {
        let expression = equation::expression(parameter, equation, losses);
        let owner = model
            .constraints
            .iter()
            .filter(|constraint| constraint.parameter == Some(parameter.record))
            .find_map(&joint)
            .map(ParameterOwner::Feature);
        let numbered = (owner.is_none() && !unowned.insert(parameter.name.as_str()))
            || parameter.name.trim().is_empty();
        let mut design = design_parameter(
            parameter,
            id,
            scope.clone(),
            owner,
            expression,
            model.display_units,
        )?;
        if numbered {
            let number = format!("{}#{}", parameter.name.trim(), parameter.record);
            let stored = std::mem::replace(&mut design.name, NonBlankString::new(number));
            if let Some(name) = stored {
                design.source_settings.insert(
                    cadmpeg_ir::codec_name!("alibre:parameter-name"),
                    NativeOption::Text(Dimension::Literal(name)),
                );
            }
        }
        stated.push(design);
    }
    Ok(stated)
}

#[cfg(test)]
mod tests;
