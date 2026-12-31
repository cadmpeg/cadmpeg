// SPDX-License-Identifier: Apache-2.0
//! Part parameters, the programs that set them, and the rows of the table that
//! configures them (§5.11 to §5.14).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::parameter::{listed_positions, DesignParameter, ParameterOwner};
use cadmpeg_ir::design::program::ParameterProgram;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use crate::formula::record::{Parameter, Program, Table};
use crate::ids::neutral_history_id;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    parameters: &[Parameter],
    scope: &ProductDefinitionId,
) -> Result<(), CodecError> {
    let user = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    let places = listed_positions(
        user.values()
            .map(|parameter| ((), (), &parameter.id, Some(parameter.ordinal))),
    );
    for parameter in user.values() {
        ctx.charge_entities(1, "project a CATIA v11 parameter")?;
        ir.design.parameters.push(DesignParameter {
            position: places.get(&parameter.id).copied(),
            name: NonBlankString::new(parameter.name.clone()),
            value: parameter.value.clone(),
            kind: Some(parameter.kind.clone()),
            tolerance: parameter.tolerance.clone(),
            native_options: parameter.options.clone(),
            native_ref: parameter.native_ref.clone().and_then(native_record_id),
            ..DesignParameter::new(
                parameter.id.clone(),
                scope.clone(),
                parameter.definition.clone(),
            )
        });
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

pub(super) fn programs(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    programs: &[Program],
    scope: &ProductDefinitionId,
) -> Result<(), CodecError> {
    for program in programs {
        ctx.charge_entities(1, "project a CATIA parameter program")?;
        ir.design.programs.push(ParameterProgram {
            name: program.name.clone(),
            ..ParameterProgram::new(program.id.clone(), scope.clone(), program.body.clone())
        });
    }
    ir.design.programs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

pub(super) fn configurations(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    table: &Table,
    scope: &ProductDefinitionId,
) -> Result<Option<ConfigurationId>, CodecError> {
    let table_id = neutral_history_id(
        &table.native_ref,
        &cadmpeg_ir::identity_component!("configuration"),
    )?;
    let mut in_force = None;
    for (position, row) in table.rows.iter().enumerate() {
        ctx.charge_entities(1, "project a CATIA configuration")?;
        let id = ConfigurationId::mint(format!("{}-{position:010}", table_id.as_str()))
            .map_err(CodecError::malformed)?;
        let active = position == table.active;
        if active {
            in_force = Some(id.clone());
        }
        ir.design.configurations.push(DesignConfiguration {
            position: u32::try_from(position).ok(),
            unstated: (!row.complete).then_some(Unstated::Members),
            native_ref: native_record_id(table.native_ref.clone()),
            ..DesignConfiguration::new(
                id,
                scope.clone(),
                Overrides {
                    parameters: if active {
                        BTreeMap::default()
                    } else {
                        row.cells.clone()
                    },
                    ..Overrides::default()
                },
            )
        });
    }
    ir.design.configurations.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(in_force)
}

pub(super) fn own(design: &mut Design, admitted: &[Parameter]) {
    let features = design
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect::<BTreeSet<_>>();
    let owners = admitted
        .iter()
        .filter_map(|parameter| Some((&parameter.id, parameter.feature.as_ref()?)))
        .filter(|(_, feature)| features.contains(feature))
        .collect::<BTreeMap<_, _>>();
    // A parameter that moves to its feature is not of the list that orders the
    // parameters of that feature.
    let places = listed_positions(design.parameters.iter().filter_map(|parameter| {
        match &parameter.owner {
            Some(ParameterOwner::Feature(feature)) => {
                Some((feature, false, parameter.id.clone(), parameter.position))
            }
            None => owners
                .get(&parameter.id)
                .map(|feature| (*feature, true, parameter.id.clone(), None)),
            Some(_) => None,
        }
    }));
    for parameter in &mut design.parameters {
        if let (None, Some(feature)) = (&parameter.owner, owners.get(&parameter.id)) {
            parameter.owner = Some(ParameterOwner::Feature((*feature).clone()));
        }
        if matches!(parameter.owner, Some(ParameterOwner::Feature(_))) {
            parameter.position = places.get(&parameter.id).copied();
        }
    }
}

#[cfg(test)]
mod tests;
