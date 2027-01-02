// SPDX-License-Identifier: Apache-2.0
//! `SolveSpace` `.slvs` `Style` record lowering into neutral `cadmpeg-ir`
//! `Appearance` and `PresentationLayer` records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::ids::{AppearanceId, LayerId};
use cadmpeg_ir::presentation::PresentationLayer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::CadIr;

use crate::loss::SlvsLossCode;
use crate::parser::ParsedSlvs;

/// Lowers parsed `Style` records into `Appearance` and `PresentationLayer`
/// records. Emits `slvs/style.decode-pending` only when a style carries
/// unmapped fields or cannot be represented cleanly.
pub(crate) fn lower_styles(
    ctx: &DecodeContext<'_>,
    parsed: &ParsedSlvs,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    if parsed.styles.is_empty() {
        return Ok(());
    }

    let mut unmapped_count: usize = 0;
    let mut missing_handle_count: usize = 0;

    for (idx, style) in parsed.styles.iter().enumerate() {
        let Some(handle) = style.handle else {
            missing_handle_count = missing_handle_count
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("style counter overflow".to_owned()))?;
            continue;
        };

        if style.has_unmapped_fields {
            unmapped_count = unmapped_count
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("style counter overflow".to_owned()))?;
        }

        let name = style
            .name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("style_{handle:08x}"));

        // Emit PresentationLayer and Appearance inside a part boundary so one bad style never aborts the file.
        let style_outcome = ctx.run_part(|| {
            let layer_id = LayerId::mint(format!("slvs:presentation:layer#s{handle:08x}_{idx}"))
                .map_err(|e| CodecError::Malformed(format!("invalid layer id: {e}")))?;
            ir.model.presentation_layers.push(PresentationLayer {
                visible: style.visible,
                ..PresentationLayer::new(layer_id, name.clone())
            });

            if style.color.is_some() || style.width.is_some() || style.exportable.is_some() {
                let app_id =
                    AppearanceId::mint(format!("slvs:model:appearance#s{handle:08x}_{idx}"))
                        .map_err(|e| {
                            CodecError::Malformed(format!("invalid appearance id: {e}"))
                        })?;
                let mut app = Appearance::new(app_id);
                app.name = Some(name);
                app.schema = Some("slvs_style".to_owned());
                if let Some(raw_color) = style.color {
                    let rgb = raw_color & 0x00ff_ffff;
                    let r = u8::try_from(rgb & 0xff).unwrap_or(0);
                    let g = u8::try_from((rgb >> 8) & 0xff).unwrap_or(0);
                    let b = u8::try_from((rgb >> 16) & 0xff).unwrap_or(0);
                    app.base_color = Some(Color::from_rgba8(r, g, b, 255));
                }
                if let Some(width) = style.width {
                    if let Some(finite) = FiniteReal::new(width) {
                        app.properties
                            .insert(cadmpeg_core::nonblank_const!("slvs.width"), finite);
                    }
                }
                if let Some(exportable) = style.exportable {
                    let val = if exportable { 1.0 } else { 0.0 };
                    if let Some(finite) = FiniteReal::new(val) {
                        if let Some(key) = NonBlankString::new("slvs.exportable".to_owned()) {
                            app.properties.insert(key, finite);
                        }
                    }
                }
                ir.model.appearances.push(app);
            }
            Ok(())
        })?;
        if let Err(error) = style_outcome {
            let part = Part::at("slvs", "style", 0, &[], [ArenaClass::Model])
                .named(format!("style_{handle:08x}"))
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
        }
    }

    let pending_styles = unmapped_count
        .checked_add(missing_handle_count)
        .ok_or_else(|| CodecError::Malformed("style counter overflow".to_owned()))?;

    if pending_styles > 0 {
        let mut details = Vec::new();
        if unmapped_count > 0 {
            details.push(format!("{unmapped_count} with unmapped Style fields"));
        }
        if missing_handle_count > 0 {
            details.push(format!("{missing_handle_count} missing Style handle"));
        }
        losses.push(SlvsLossCode::StylePending.note(format!(
            "{} custom Style record(s) only partially lowered ({})",
            pending_styles,
            details.join(", ")
        )));
    }

    Ok(())
}
