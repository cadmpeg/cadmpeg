// SPDX-License-Identifier: Apache-2.0
//! Part parameters, the programs that set them, and the rows of the table that
//! configures them (§5.11 to §5.14).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::design::program::ParameterProgram;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use crate::formula::record::{Parameter, Program, Table};
use crate::ids::neutral_history_id;

/// State every parameter the decoder admitted as a parameter of `scope`. Each
/// takes its rank in the stored order as its position, where those ranks are
/// distinct.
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
    let ranked = user
        .values()
        .map(|parameter| parameter.ordinal)
        .collect::<BTreeSet<_>>()
        .len()
        == user.len();
    for parameter in user.values() {
        ctx.charge_entities(1, "project a CATIA v11 parameter")?;
        ir.design.parameters.push(DesignParameter {
            id: parameter.id.clone(),
            scope: scope.clone(),
            owner: None,
            position: ranked.then_some(parameter.ordinal),
            name: NonBlankString::new(parameter.name.clone()),
            value: parameter.value.clone(),
            definition: parameter.definition.clone(),
            kind: Some(parameter.kind.clone()),
            unit: None,
            display: None,
            tolerance: parameter.tolerance.clone(),
            decimals: None,
            comment: None,
            native_options: parameter.options.clone(),
            source_settings: BTreeMap::default(),
            native_ref: parameter.native_ref.clone().and_then(native_record_id),
        });
    }
    ir.design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

/// State each rule and law as a program of `scope`.
pub(super) fn programs(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    programs: &[Program],
    scope: &ProductDefinitionId,
) -> Result<(), CodecError> {
    for program in programs {
        ctx.charge_entities(1, "project a CATIA parameter program")?;
        ir.design.programs.push(ParameterProgram {
            id: program.id.clone(),
            scope: scope.clone(),
            owner: None,
            stage: None,
            name: program.name.clone(),
            body: program.body.clone(),
        });
    }
    ir.design.programs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

/// State each row of `table` as a configuration of `scope`, and return the
/// one in force. The stored parameters are the state of that row, so it states
/// no override.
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
            id,
            scope: scope.clone(),
            name: None,
            position: u32::try_from(position).ok(),
            parent: None,
            comment: None,
            overrides: Overrides {
                parameters: if active {
                    BTreeMap::default()
                } else {
                    row.cells.clone()
                },
                ..Overrides::default()
            },
            active_arrangements: BTreeSet::default(),
            materials: Vec::new(),
            unstated: (!row.complete).then_some(Unstated::Members),
            native_ref: native_record_id(table.native_ref.clone()),
        });
    }
    ir.design.configurations.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(in_force)
}

/// Give each parameter without an owner the feature whose record stores it.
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
    for parameter in &mut design.parameters {
        if let (None, Some(feature)) = (&parameter.owner, owners.get(&parameter.id)) {
            parameter.owner = Some(ParameterOwner::Feature((*feature).clone()));
            parameter.position = None;
        }
    }
}

#[cfg(test)]
mod tests;
