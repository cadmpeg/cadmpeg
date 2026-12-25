// SPDX-License-Identifier: Apache-2.0
//! The default color and size of the lines and points of a view provider.

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::SourceProvenance;

use super::plan::{
    binding_id, edge_appearance_id, provider_identity_key, vertex_appearance_id, AppearancePlan,
};
use super::push_gui_appearance_loss;
use super::shape_index::GuiLookups;
use super::subelements::Subelement;
use crate::loss::FreecadLossCode;

#[derive(Clone, Copy)]
pub(super) enum PrimitiveStyle {
    Line(PrimitiveSize),
    Point(PrimitiveSize),
}

#[derive(Clone, Copy)]
pub(super) enum PrimitiveSize {
    Absent,
    Admitted(cadmpeg_ir::scalar::FiniteReal),
    NonFinite,
}

impl PrimitiveSize {
    pub(super) fn from_source(value: Option<&str>) -> Self {
        match value.and_then(|text| text.parse::<f64>().ok()) {
            None => Self::Absent,
            Some(value) => {
                cadmpeg_ir::scalar::FiniteReal::new(value).map_or(Self::NonFinite, Self::Admitted)
            }
        }
    }
}

pub(super) struct PrimitiveAppearanceSource<'a> {
    pub(super) provider_name: &'a str,
    pub(super) object_id: &'a str,
    /// Absent where the provider stores a size and no color.
    pub(super) base_color: Option<Color>,
    pub(super) style: PrimitiveStyle,
    pub(super) payload_ids: &'a [&'a str],
    pub(super) provenance: SourceProvenance,
}

pub(super) fn transfer_primitive_appearance(
    ir: &CadIr,
    lookups: &GuiLookups<'_, '_>,
    plan: &mut AppearancePlan,
    losses: &mut Vec<LossNote>,
    source: PrimitiveAppearanceSource<'_>,
) -> Result<(), CodecError> {
    let PrimitiveAppearanceSource {
        provider_name,
        object_id,
        base_color,
        style,
        payload_ids,
        provenance,
    } = source;
    let kind = match style {
        PrimitiveStyle::Line(_) => Subelement::Edge,
        PrimitiveStyle::Point(_) => Subelement::Vertex,
    };
    let targets = kind.index(&lookups.topology).under(payload_ids);
    if targets.is_empty() && lookups.unbound_count(object_id, kind.name()) == 0 {
        return Ok(());
    }
    let provider_key = provider_identity_key(provider_name);
    let (appearance_id, label, property, size, binding_key) = match style {
        PrimitiveStyle::Line(width) => (
            edge_appearance_id(&provider_key)?,
            "line",
            cadmpeg_core::nonblank_literal!("line_width"),
            width,
            cadmpeg_ir::identity_key!("edge"),
        ),
        PrimitiveStyle::Point(size) => (
            vertex_appearance_id(&provider_key)?,
            "point",
            cadmpeg_core::nonblank_literal!("point_size"),
            size,
            cadmpeg_ir::identity_key!("vertex"),
        ),
    };
    let admitted_size = match size {
        PrimitiveSize::Admitted(value) if value.get() >= 0.0 => Some(value),
        PrimitiveSize::Absent | PrimitiveSize::Admitted(_) | PrimitiveSize::NonFinite => None,
    };
    let refused_size = match size {
        PrimitiveSize::Absent => None,
        PrimitiveSize::NonFinite => Some("a non-finite value".to_owned()),
        PrimitiveSize::Admitted(value) => Some(value.get().to_string()),
    }
    .filter(|_| admitted_size.is_none());
    if let Some(refused) = refused_size {
        push_gui_appearance_loss(
            losses,
            FreecadLossCode::AppearancePrimitiveSizeNotTransferred,
            format_args!(
                "FCStd provider {provider_name} {label} size {refused} cannot enter the neutral appearance"
            ),
            provenance,
        );
    }
    if base_color.is_none() && admitted_size.is_none() {
        return Ok(());
    }
    plan.appearances.push(Appearance {
        id: appearance_id.clone(),
        name: Some(format!("{provider_name} {label} appearance")),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: Some(format!("FCStd ViewProvider {label} style")),
        category: None,
        base_color,
        textures: Vec::new(),
        properties: admitted_size
            .map(|width| [(property, width)].into())
            .unwrap_or_default(),
    });
    for (index, position) in targets.into_iter().enumerate() {
        let id = binding_id(format_args!(
            "fcstd:appearance:binding#{binding_key}:{provider_key}:{index}"
        ))?;
        plan.bind(id, kind.target(ir, position), &appearance_id, object_id);
    }
    Ok(())
}
