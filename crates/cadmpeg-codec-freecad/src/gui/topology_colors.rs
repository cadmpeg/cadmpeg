// SPDX-License-Identifier: Apache-2.0
//! The color lists of faces, edges, and vertices.

use std::collections::HashSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceId, IdentityKey};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::SourceProvenance;

use super::color::decode_color;
use super::lists::parse_color_list;
use super::plan::{
    binding_id, edge_appearance_id, vertex_appearance_id, AppearancePlan, PlanStart,
};
use super::shape_index::GuiLookups;
use super::subelements::{Spread, Subelement, Subelements};
use super::{push_gui_appearance_loss, GuiSources};
use crate::loss::FreecadLossCode;

/// The word for `kind` in an identity, and the property that stores its colors.
fn identity(kind: Subelement) -> (&'static str, &'static str) {
    match kind {
        Subelement::Face => ("face", "FCStd DiffuseColor"),
        Subelement::Edge => ("edge", "FCStd LineColorArray"),
        Subelement::Vertex => ("vertex", "FCStd PointColorArray"),
    }
}

pub(super) struct TopologyColorRequest<'a> {
    pub(super) provider_name: &'a str,
    pub(super) provider_key: &'a IdentityKey,
    pub(super) provider_start: PlanStart,
    pub(super) object_id: &'a str,
    pub(super) entry_name: &'a str,
    pub(super) kind: Subelement,
    pub(super) provenance: SourceProvenance,
}

pub(super) fn transfer_topology_colors(
    ir: &CadIr,
    plan: &mut AppearancePlan,
    request: TopologyColorRequest<'_>,
    sources: &GuiSources<'_, '_>,
    lookups: &GuiLookups<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let TopologyColorRequest {
        provider_name,
        provider_key,
        provider_start,
        object_id,
        entry_name,
        kind,
        provenance,
    } = request;
    let entries = sources.entries;
    let requires_alpha_conversion = sources.requires_alpha_conversion;
    let view = *entries.get(entry_name).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "color list references missing entry {entry_name}"
        ))
    })?;
    let colors = parse_color_list(view, entry_name, requires_alpha_conversion)?;
    let count = colors.len();
    if count == 0 {
        return Ok(());
    }
    let subelements = Subelements::of(object_id, kind, lookups)?;
    let spread = subelements.spread(count);
    match spread {
        Spread::Whole | Spread::Each => {}
        Spread::NoShape => return Ok(()),
        Spread::Mismatch { mapped } => {
            push_gui_appearance_loss(
                losses,
                FreecadLossCode::AppearanceTopologyColorCountMismatch,
                format_args!(
                    "FCStd provider {provider_name} {} color count {count} does not match {mapped} mapped subelements; native color list retained and neutral override withheld",
                    kind.name()
                ),
                provenance,
            );
            return Ok(());
        }
    }
    let default_appearance = match kind {
        Subelement::Face => None,
        Subelement::Edge => Some(edge_appearance_id(provider_key)?),
        Subelement::Vertex => Some(vertex_appearance_id(provider_key)?),
    };
    let inherited_properties = default_appearance
        .as_ref()
        .and_then(|id| {
            plan.appearances[provider_start.appearances..]
                .iter()
                .find(|appearance| appearance.id == *id)
        })
        .map(|appearance| appearance.properties.clone())
        .unwrap_or_default();
    if let Some(default_appearance) = default_appearance {
        let overridden = subelements.at(Spread::Whole, 0).collect::<HashSet<_>>();
        let provider_bindings = plan.bindings.split_off(provider_start.bindings);
        plan.bindings
            .extend(provider_bindings.into_iter().filter(|binding| {
                if binding.appearance != default_appearance {
                    return true;
                }
                let topology_id = match &binding.target.entity {
                    AppearanceTarget::Edge(id) => id.as_str(),
                    AppearanceTarget::Vertex(id) => id.as_str(),
                    _ => return true,
                };
                !overridden.contains(topology_id)
            }));
    }
    let (word, schema) = identity(kind);
    for (index, packed) in colors.into_iter().enumerate() {
        let number = index + 1;
        let appearance_id =
            AppearanceId::mint(format!("fcstd:appearance:{word}#{provider_key}:{number}"))
                .map_err(CodecError::malformed)?;
        let bound = subelements.bind(
            ir,
            &lookups.topology,
            plan,
            subelements.at(spread, index),
            &appearance_id,
            object_id,
            |_, topology_id| {
                let topology_key = crate::native::id_key(topology_id);
                binding_id(format_args!(
                    "fcstd:appearance:binding#{word}:{provider_key}:{number}:{topology_key}"
                ))
            },
        )?;
        if bound > 0 || subelements.unbound > 0 {
            plan.appearances.push(Appearance {
                id: appearance_id,
                name: Some(format!(
                    "{provider_name} {}{number} appearance",
                    kind.name()
                )),
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: Some(schema.into()),
                category: None,
                base_color: Some(decode_color(packed, None)?),
                textures: Vec::new(),
                properties: inherited_properties.clone(),
            });
        }
    }
    Ok(())
}
