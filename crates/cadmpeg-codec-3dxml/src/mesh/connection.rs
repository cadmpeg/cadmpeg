// SPDX-License-Identifier: Apache-2.0
//! `<CATMatConnection>`: a material laid on an occurrence of the assembly. It
//! applies to everything under that occurrence, over what the representations
//! state.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::AppearanceBindingId;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::ThreeDxmlLossCode;
use crate::material_xml::MaterialConnectionRecord;
use crate::mesh::lower::Lowering;
use crate::package::{Package, Sink};
use crate::tessellation::MaterialUse;
use crate::xml_util::{RgbaColor, UniqueKeys};

/// Binds the material of each connection to its occurrence; the highest layer
/// wins where several dress the same one.
pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    connections: &[MaterialConnectionRecord],
    lowering: &mut Lowering<'_>,
    sink: &mut Sink<'_>,
) -> Result<(), CodecError> {
    let mut chosen: BTreeMap<Vec<&str>, &MaterialConnectionRecord> = BTreeMap::new();
    for connection in connections {
        let path: Vec<&str> = connection
            .path
            .iter()
            .map(|step| step.fragment.as_str())
            .collect();
        match chosen.get(&path) {
            Some(held) if held.layer >= connection.layer => drop_layer(sink.losses, connection),
            _ => {
                if let Some(hidden) = chosen.insert(path, connection) {
                    drop_layer(sink.losses, hidden);
                }
            }
        }
    }

    // Index default-view colours once so each connection looks up its path in
    // logarithmic time, keeping the last matching property's colour.
    let mut view_color_by_path: BTreeMap<Vec<&str>, Option<RgbaColor>> = BTreeMap::new();
    for property in &package.inventory.default_view_properties {
        let path: Vec<&str> = property.path.iter().map(|step| step.id.as_str()).collect();
        view_color_by_path.insert(path, property.color);
    }

    let mut ids = UniqueKeys::default();
    let mut replaced: BTreeSet<InstanceTarget<AppearanceTarget>> = BTreeSet::new();
    let mut pending: Vec<AppearanceBinding> = Vec::new();
    for (ordinal, (path, connection)) in chosen.into_iter().enumerate() {
        let sanitized: String = connection
            .id
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
            .collect();
        let stem = if sanitized.is_empty() {
            format!("{ordinal}")
        } else {
            sanitized
        };
        let key = ids.take(&stem, '_');
        let view_color = view_color_by_path.get(&path).copied().flatten();
        if let Some(binding) =
            apply_one(ctx, package, connection, view_color, &key, lowering, sink)?
        {
            replaced.insert(binding.target.clone());
            pending.push(binding);
        }
    }
    if !replaced.is_empty() {
        sink.ir
            .model
            .appearance_bindings
            .retain(|binding| !replaced.contains(&binding.target));
        sink.ir.model.appearance_bindings.extend(pending);
    }
    Ok(())
}

fn drop_layer(losses: &mut Vec<LossNote>, connection: &MaterialConnectionRecord) {
    losses.push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
        "material connection `{}` lies under another on the same occurrence and is not applied",
        connection.id
    )));
}

fn apply_one(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    connection: &MaterialConnectionRecord,
    view_color: Option<RgbaColor>,
    key: &str,
    lowering: &mut Lowering<'_>,
    sink: &mut Sink<'_>,
) -> Result<Option<AppearanceBinding>, CodecError> {
    let label = &connection.id;
    let path: Vec<&str> = connection
        .path
        .iter()
        .map(|step| step.fragment.as_str())
        .collect();
    let path = path.as_slice();
    let graph = package.graph;
    let occurrences = path
        .iter()
        .map(|id| {
            let index = graph.occ_index_by_xml_id.get(*id)?;
            Some(sink.ir.model.occurrences.get(*index)?.id.clone())
        })
        .collect::<Option<Vec<_>>>();
    let mut above = None;
    let target = match (occurrences, path) {
        (Some(mut occurrences), _) if !occurrences.is_empty() => {
            let leaf = occurrences.pop();
            above = (!occurrences.is_empty()).then(|| OccurrencePath::from_iter(occurrences));
            leaf.map(AppearanceTarget::Occurrence)
        }
        // A link to a reference dresses the definition itself.
        (_, [id]) => graph
            .def_index_by_xml_id
            .get(*id)
            .and_then(|index| sink.ir.model.product_definitions.get(*index))
            .map(|definition| AppearanceTarget::Definition(definition.id.clone())),
        _ => None,
    };
    let (Some(entity), Some(material)) = (target, connection.material.clone()) else {
        sink.losses
            .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                "material connection `{label}` names no material or no part of the assembly"
            )));
        return Ok(None);
    };

    let material = MaterialUse {
        target: material,
        channel: None,
    };
    let Some(appearance) = lowering.material(ctx, &material, view_color, sink)? else {
        sink.losses
            .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
                "material connection `{label}` names a material the package does not hold"
            )));
        return Ok(None);
    };
    if connection.moved {
        sink.losses
            .push(ThreeDxmlLossCode::MaterialDecodePending.note(format!(
            "material connection `{label}` moves the mapping of its material, which is not read"
        )));
    }

    let mut full_target = InstanceTarget::new(entity.clone());
    full_target.path = above;

    let id = AppearanceBindingId::mint(format!("3dxml:model:appearance_binding#connection{key}"))
        .map_err(|error| {
        CodecError::malformed(format!("invalid appearance binding id: {error}"))
    })?;
    let mut binding = AppearanceBinding::new(id, entity, appearance);
    binding.target = full_target;
    binding.precedence = Some(AppearancePrecedence::Outer);
    ctx.charge_entities(1, "3DXML material connection binding")?;
    Ok(Some(binding))
}
