// SPDX-License-Identifier: Apache-2.0
//! One appearance for each distinct colour, line style and material.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use crate::materials::ResolvedMaterialSpec;
use crate::xml_util::{rgba_to_ir_color, RgbaColor};

#[derive(Debug, Default)]
pub(crate) struct AppearanceCache {
    by_key: BTreeMap<String, AppearanceId>,
    /// Whether a colour lost a stored alpha outside the unit interval.
    pub(crate) alpha_refused: bool,
}

impl AppearanceCache {
    pub(crate) fn ensure_color(
        &mut self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
        schema: &str,
        color: RgbaColor,
        name: Option<&str>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let Some((ir_color, refused)) = rgba_to_ir_color(color) else {
            return Ok(None);
        };
        self.alpha_refused |= refused;
        let key = format!(
            "color|{schema}|{:016x}|{:016x}|{:016x}|{:016x}|{}",
            color.r.to_bits(),
            color.g.to_bits(),
            color.b.to_bits(),
            color.a.to_bits(),
            name.unwrap_or("")
        );
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let ordinal = self.by_key.len();
        let id = AppearanceId::mint(format!("3dxml:model:appearance#a{ordinal}"))
            .map_err(|err| CodecError::malformed(format!("invalid appearance id: {err}")))?;
        let mut app = Appearance::of_color(id.clone(), schema, ir_color);
        app.name = name.map(str::to_owned);
        ctx.charge_entities(1, "3DXML appearance")?;
        ir.model.appearances.push(app);
        self.by_key.insert(key, id.clone());
        Ok(Some(id))
    }

    pub(crate) fn ensure_line_style(
        &mut self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
        schema: &str,
        color: Option<RgbaColor>,
        width: Option<f64>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let ir_color = color.and_then(rgba_to_ir_color).map(|(ir_color, refused)| {
            self.alpha_refused |= refused;
            ir_color
        });
        let ir_width = width.and_then(FiniteReal::new);
        if ir_color.is_none() && ir_width.is_none() {
            return Ok(None);
        }
        let color_key = match color {
            Some(c) => format!(
                "{:016x}|{:016x}|{:016x}|{:016x}",
                c.r.to_bits(),
                c.g.to_bits(),
                c.b.to_bits(),
                c.a.to_bits()
            ),
            None => "none".to_owned(),
        };
        let width_key = match width {
            Some(w) => format!("{:016x}", w.to_bits()),
            None => "none".to_owned(),
        };
        let key = format!("line|{schema}|{color_key}|{width_key}");
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let ordinal = self.by_key.len();
        let id = AppearanceId::mint(format!("3dxml:model:appearance#a{ordinal}"))
            .map_err(|err| CodecError::malformed(format!("invalid appearance id: {err}")))?;
        let mut app = match ir_color {
            Some(c) => Appearance::of_color(id.clone(), schema, c),
            None => {
                let mut bare = Appearance::new(id.clone());
                bare.schema = Some(schema.to_owned());
                bare
            }
        };
        if let Some(w) = ir_width {
            app.properties
                .insert(cadmpeg_core::nonblank_const!("line_width"), w);
        }
        ctx.charge_entities(1, "3DXML line appearance")?;
        ir.model.appearances.push(app);
        self.by_key.insert(key, id.clone());
        Ok(Some(id))
    }

    pub(crate) fn ensure_material(
        &mut self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
        schema: &str,
        mat_key: &str,
        name: Option<&str>,
        spec: &ResolvedMaterialSpec,
    ) -> Result<AppearanceId, CodecError> {
        let ir_color = spec
            .color
            .and_then(rgba_to_ir_color)
            .map(|(ir_color, refused)| {
                self.alpha_refused |= refused;
                ir_color
            });
        let props_key = spec
            .properties
            .iter()
            .map(|(k, v)| format!("{k}={:016x}", v.get().to_bits()))
            .collect::<Vec<_>>()
            .join(",");
        // The mapping is part of the identity: one picture can be laid on two
        // ways.
        let tex_key = format!("{:?}", spec.textures);
        let key = match spec.color {
            Some(c) => format!(
                "mat|{schema}|{mat_key}|{:016x}|{:016x}|{:016x}|{:016x}|{}|{props_key}|{tex_key}",
                c.r.to_bits(),
                c.g.to_bits(),
                c.b.to_bits(),
                c.a.to_bits(),
                name.unwrap_or("")
            ),
            None => format!(
                "mat|{schema}|{mat_key}|none|{}|{props_key}|{tex_key}",
                name.unwrap_or("")
            ),
        };
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(existing.clone());
        }
        let ordinal = self.by_key.len();
        let id = AppearanceId::mint(format!("3dxml:model:appearance#a{ordinal}"))
            .map_err(|err| CodecError::malformed(format!("invalid appearance id: {err}")))?;
        let mut app = match ir_color {
            Some(c) => Appearance::of_color(id.clone(), schema, c),
            None => {
                let mut bare = Appearance::new(id.clone());
                bare.schema = Some(schema.to_owned());
                bare
            }
        };
        app.name = name.map(str::to_owned);
        app.properties.clone_from(&spec.properties);
        app.textures.clone_from(&spec.textures);
        ctx.charge_entities(1, "3DXML material appearance")?;
        ir.model.appearances.push(app);
        self.by_key.insert(key, id.clone());
        Ok(id)
    }
}
