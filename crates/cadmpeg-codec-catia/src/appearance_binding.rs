// SPDX-License-Identifier: Apache-2.0
//! Appearance bindings: the binding of an appearance to its target, and the
//! appearance of a material's rendering.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::physics::PhysicalMaterial;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::CadIr;

use crate::native::material::Rendering;

pub(crate) struct ColorSource<'n> {
    pub(crate) entity: Option<u32>,
    pub(crate) block: &'n str,
}

pub(crate) fn bind_material(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    index: usize,
    material: &PhysicalMaterial,
    rendering: &Rendering,
) -> Result<(), CodecError> {
    let id = format!("catia:appearance:material#{index}");
    let id = AppearanceId::mint(id).map_err(CodecError::malformed)?;
    ctx.charge_entities(1, "admit CATIA material appearance")?;
    ir.model.appearances.push(Appearance {
        name: material.name.clone(),
        schema: Some("CATIA V5 rendering material".to_owned()),
        base_color: rendering.diffuse,
        properties: rendering.properties.clone(),
        ..Appearance::new(id.clone())
    });
    let target = AppearanceTarget::Record {
        arena: nonblank_literal!("physical_materials"),
        id: material.id.clone().into(),
    };
    let binding = format!("catia:appearance:material-binding#{index}");
    insert_binding(ctx, ir, binding, id, target, None, None)
}

pub(crate) fn insert_binding(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    id: String,
    appearance: AppearanceId,
    target: impl Into<InstanceTarget<AppearanceTarget>>,
    precedence: Option<AppearancePrecedence>,
    source: Option<ColorSource<'_>>,
) -> Result<(), CodecError> {
    let id = AppearanceBindingId::mint(id).map_err(CodecError::malformed)?;
    ctx.charge_entities(1, "admit CATIA appearance binding")?;
    ir.model.appearance_bindings.push(AppearanceBinding {
        precedence,
        source_entity_id: source
            .as_ref()
            .and_then(|source| Some(source.entity?.to_string())),
        native_ref: source.and_then(|source| native_record_id(source.block.to_owned())),
        ..AppearanceBinding::new(id, target, appearance)
    });
    Ok(())
}
