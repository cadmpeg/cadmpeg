// SPDX-License-Identifier: Apache-2.0
//! The color lists of faces, edges, and vertices.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceId, IdentityKey};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::SourceProvenance;

use super::lists::parse_color_list;
use super::plan::{
    binding_id, edge_appearance_id, vertex_appearance_id, AppearancePlan, PlanStart,
};
use super::shape_index::{displayed_shape_topology, GuiLookups};
use super::{push_gui_appearance_loss, GuiSources};
use crate::loss::FreecadLossCode;

fn topology_appearance_id(
    kind: TopologyColorKind,
    provider: &IdentityKey,
    index: usize,
) -> Result<AppearanceId, CodecError> {
    let kind = topology_binding_kind(kind);
    AppearanceId::mint(format!("fcstd:appearance:{kind}#{provider}:{}", index + 1))
        .map_err(CodecError::malformed)
}

fn topology_binding_kind(kind: TopologyColorKind) -> IdentityKey {
    match kind {
        TopologyColorKind::Face => cadmpeg_ir::identity_key!("face"),
        TopologyColorKind::Edge => cadmpeg_ir::identity_key!("edge"),
        TopologyColorKind::Vertex => cadmpeg_ir::identity_key!("vertex"),
    }
}

#[derive(Clone, Copy)]
pub(super) enum TopologyColorKind {
    Face,
    Edge,
    Vertex,
}

impl TopologyColorKind {
    fn name(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Edge => "Edge",
            Self::Vertex => "Vertex",
        }
    }

    fn schema(self) -> &'static str {
        match self {
            Self::Face => "FCStd DiffuseColor",
            Self::Edge => "FCStd LineColorArray",
            Self::Vertex => "FCStd PointColorArray",
        }
    }
}

pub(super) struct TopologyColorRequest<'a> {
    pub(super) provider_name: &'a str,
    pub(super) provider_key: &'a IdentityKey,
    pub(super) provider_start: PlanStart,
    pub(super) object_id: &'a str,
    pub(super) entry_name: &'a str,
    pub(super) kind: TopologyColorKind,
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
    let group = displayed_shape_topology(object_id, &lookups.shapes, kind.name())?;
    let unbound = lookups.unbound_count(object_id, kind.name());
    let mapped_count = group.len().max(unbound);
    if mapped_count == 0 && (count == 1 || !lookups.shapes.holds_payload(object_id)?) {
        return Ok(());
    }
    if count != 1 && mapped_count != count {
        push_gui_appearance_loss(
            losses,
            FreecadLossCode::AppearanceTopologyColorCountMismatch,
            format_args!(
                "FCStd provider {provider_name} {} color count {count} does not match {mapped_count} mapped subelements; native color list retained and neutral override withheld",
                kind.name()
            ),
            provenance,
        );
        return Ok(());
    }
    let default_appearance = match kind {
        TopologyColorKind::Face => None,
        TopologyColorKind::Edge => Some(edge_appearance_id(provider_key)?),
        TopologyColorKind::Vertex => Some(vertex_appearance_id(provider_key)?),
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
        let overridden = group.iter().flatten().copied().collect::<HashSet<_>>();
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
    for (index, packed) in colors.into_iter().enumerate() {
        let appearance_id = topology_appearance_id(kind, provider_key, index)?;
        let uniform_names = (count == 1)
            .then_some(&group)
            .into_iter()
            .flat_map(|groups| groups.iter().flatten());
        let indexed_names = group
            .get(index)
            .filter(|_| count != 1)
            .into_iter()
            .flatten();
        let mut emit_appearance = unbound > 0;
        let mut bound_topology = HashSet::<_, FastBuildHasher>::default();
        for &topology_id in uniform_names.chain(indexed_names) {
            if !bound_topology.insert(topology_id) {
                continue;
            }
            let target = match kind {
                TopologyColorKind::Face => lookups
                    .topology
                    .faces
                    .position(topology_id)
                    .map(|index| AppearanceTarget::Face(ir.geometry.faces[index].id.clone())),
                TopologyColorKind::Edge => lookups
                    .topology
                    .edges
                    .position(topology_id)
                    .map(|index| AppearanceTarget::Edge(ir.geometry.edges[index].id.clone())),
                TopologyColorKind::Vertex => lookups
                    .topology
                    .vertices
                    .position(topology_id)
                    .map(|index| AppearanceTarget::Vertex(ir.geometry.vertices[index].id.clone())),
            };
            let Some(target) = target else {
                continue;
            };
            emit_appearance = true;
            let topology_key = crate::native::id_key(topology_id);
            let kind_key = topology_binding_kind(kind);
            plan.bindings.push(AppearanceBinding {
                id: binding_id(format_args!(
                    "fcstd:appearance:binding#{kind_key}:{provider_key}:{}:{topology_key}",
                    index + 1,
                ))?,
                target: target.into(),
                appearance: appearance_id.clone(),
                precedence: None,
                source_entity_id: Some(object_id.to_owned()),
                visible: None,
                channels: BTreeMap::new(),
                native_ref: None,
            });
        }
        if emit_appearance {
            plan.appearances.push(Appearance {
                id: appearance_id,
                name: Some(format!(
                    "{provider_name} {}{} appearance",
                    kind.name(),
                    index + 1
                )),
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: Some(kind.schema().into()),
                category: None,
                base_color: Some(Color::from_rgba8(
                    u8::try_from((packed >> 24) & 0xff).map_err(|_| {
                        CodecError::Malformed("GUI color channel exceeds byte range".into())
                    })?,
                    u8::try_from((packed >> 16) & 0xff).map_err(|_| {
                        CodecError::Malformed("GUI color channel exceeds byte range".into())
                    })?,
                    u8::try_from((packed >> 8) & 0xff).map_err(|_| {
                        CodecError::Malformed("GUI color channel exceeds byte range".into())
                    })?,
                    u8::try_from(packed & 0xff).map_err(|_| {
                        CodecError::Malformed("GUI color channel exceeds byte range".into())
                    })?,
                )),
                textures: Vec::new(),
                properties: inherited_properties.clone(),
            });
        }
    }
    Ok(())
}
