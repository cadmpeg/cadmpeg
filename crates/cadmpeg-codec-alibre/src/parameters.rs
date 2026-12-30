// SPDX-License-Identifier: Apache-2.0
//! The design parameter of a parameter record, and the parameters of an
//! assembly with the constraint values that they drive (`alibre.md` §4.4 and
//! §5.2.1).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::taken_names::TakenNames;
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
use crate::history::Parameter;
use crate::units::ParameterKind;
use crate::units::{self, DisplayUnits};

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
        owner,
        name: NonBlankString::new(parameter.name.clone()),
        kind: Some(value_kind(parameter.kind)),
        value: Some(value),
        source_settings,
        ..DesignParameter::new(id, scope, ParameterDefinition::Expression(definition))
    })
}

fn assembly_id(record: u32) -> ParameterId {
    ParameterId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "design", "parameter"),
        record,
    )
}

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
    let owners: Vec<Option<FeatureId>> = model
        .parameters
        .iter()
        .map(|parameter| {
            model
                .constraints
                .iter()
                .filter(|constraint| constraint.parameter == Some(parameter.record))
                .find_map(&joint)
        })
        .collect();
    let mut taken: BTreeMap<Option<FeatureId>, TakenNames> = BTreeMap::new();
    for (parameter, owner) in model.parameters.iter().zip(&owners) {
        if !parameter.name.trim().is_empty() {
            taken
                .entry(owner.clone())
                .or_default()
                .keep(parameter.name.as_str());
        }
    }
    let mut stated = Vec::new();
    for (((parameter, id), equation), owner) in
        model.parameters.iter().zip(ids).zip(equations).zip(owners)
    {
        let expression = equation::expression(parameter, equation, losses);
        let names = taken.entry(owner.clone()).or_default();
        let blank = parameter.name.trim().is_empty();
        let numbered = blank || (owner.is_none() && !names.take(parameter.name.as_str()));
        let mut design = design_parameter(
            parameter,
            id,
            scope.clone(),
            owner.map(ParameterOwner::Feature),
            expression,
            model.display_units,
        )?;
        if numbered {
            let base = parameter.name.trim();
            let mut next = u64::from(parameter.record);
            let number = names.take_numbered(&mut next, |record| format!("{base}#{record}"));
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
