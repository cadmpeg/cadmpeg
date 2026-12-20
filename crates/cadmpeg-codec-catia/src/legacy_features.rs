// SPDX-License-Identifier: Apache-2.0
//! Features named by a legacy identity's class suffix.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::CadIr;

use crate::ids::neutral_history_id;
use crate::legacy_entity::{self, LegacyEntityRun};
use crate::native::CatiaNative;
use crate::operation::{Operation, Record as OperationRecord};

/// Legacy features admitted from the design run, with the names and the
/// inline parameters those identities own.
#[derive(Default)]
pub(crate) struct Transfer {
    pub(crate) operations: Vec<OperationRecord>,
    names: BTreeMap<FeatureId, String>,
    owners: BTreeMap<ParameterId, FeatureId>,
}

/// Admit class-suffix features when modeling scope is unresolved and exactly
/// one legacy run is bound to `CATPrtCont`.
///
/// A class the feature table does not map stays in the run. An inline value
/// is owned by the feature only when it sits in that feature's identity.
pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    native: &CatiaNative,
    unresolved: bool,
) -> Result<Transfer, CodecError> {
    let Some(native_run) = design_run(native, unresolved) else {
        return Ok(Transfer::default());
    };
    let Some(run) = legacy_entity::parse_runs(bytes)
        .into_iter()
        .find(|run| u64_from_index(run.catalog_offset) == native_run.catalog_offset)
    else {
        return Ok(Transfer::default());
    };
    admit(ctx, bytes, &run, &native_run.id)
}

fn design_run(
    native: &CatiaNative,
    unresolved: bool,
) -> Option<&crate::native::CatiaLegacyEntityRun> {
    if !unresolved {
        return None;
    }
    let mut runs = native.legacy_entity_runs.iter().filter(|run| {
        run.outer_container
            .as_ref()
            .is_some_and(|container| container.class_name == "CATPrtCont")
    });
    let run = runs.next()?;
    runs.next().is_none().then_some(run)
}

fn admit(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    run: &LegacyEntityRun,
    native_ref: &str,
) -> Result<Transfer, CodecError> {
    let identities = run.identities().collect::<Vec<_>>();
    let mut transfer = Transfer::default();
    let mut by_entity = BTreeMap::<u32, FeatureId>::new();
    for (index, identity) in identities.iter().enumerate() {
        let end = identities
            .get(index + 1)
            .map_or(run.catalog_offset, |next| next.offset);
        let Some(name) = bytes
            .get(identity.offset..end)
            .and_then(legacy_entity::class_suffix)
        else {
            continue;
        };
        let Some(operation) = mapped(&name) else {
            continue;
        };
        let id = feature_id(run.catalog_offset, identity.entity_id)?;
        ctx.charge_entities(1, "admit a legacy feature")?;
        by_entity.insert(identity.entity_id, id.clone());
        transfer.names.insert(id.clone(), name);
        transfer.operations.push(OperationRecord {
            id,
            native_ref: native_ref.to_owned(),
            ordinal: u64_from_index(identity.offset),
            operation,
            parents: Vec::new(),
        });
    }
    for value in &run.inline_values {
        let Some(owner) = by_entity.get(&value.entity_id) else {
            continue;
        };
        transfer
            .owners
            .insert(inline_parameter_id(value.offset)?, owner.clone());
    }
    Ok(transfer)
}

fn mapped(name: &str) -> Option<Operation> {
    match crate::design_v11::classes::operation(name) {
        Operation::Native { .. } => None,
        operation => Some(operation),
    }
}

fn feature_id(catalog_offset: usize, entity_id: u32) -> Result<FeatureId, CodecError> {
    let native_key = format!("catia:legacy:entity#{catalog_offset:010}-{entity_id:010}");
    Ok(FeatureId::from(neutral_history_id(
        &native_key,
        &cadmpeg_ir::identity_component!("feature"),
    )?))
}

fn inline_parameter_id(offset: usize) -> Result<ParameterId, CodecError> {
    ParameterId::mint(format!("catia:legacy:parameter#inline-{offset:016}"))
        .map_err(CodecError::malformed)
}

/// Give each admitted feature its stored name, and each same-identity inline
/// parameter that feature as its owner.
pub(crate) fn apply(ir: &mut CadIr, transfer: &Transfer) {
    if transfer.operations.is_empty() {
        return;
    }
    for feature in &mut ir.design.features {
        if feature.name.is_none() {
            if let Some(name) = transfer.names.get(&feature.id) {
                feature.name = Some(name.clone());
            }
        }
    }
    for parameter in &mut ir.design.parameters {
        if parameter.owner.is_none() {
            if let Some(owner) = transfer.owners.get(&parameter.id) {
                parameter.owner = Some(ParameterOwner::Feature(owner.clone()));
            }
        }
    }
}
