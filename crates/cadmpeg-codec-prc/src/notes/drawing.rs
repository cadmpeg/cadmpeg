// SPDX-License-Identifier: Apache-2.0
//! The drawing of one markup or leader: the typed commands of a
//! `PRC_TYPE_TESS_Markup` (`176`) resolved into placed strokes, filled
//! triangles, and text runs.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::fan_indices;

use crate::model::globals::RgbColor;
use crate::model::tess::TessMarkup;
use crate::read::tess::markup::{decode_markup_tess, MarkupBlockMode, MarkupCommand};

use super::fonts::{normalize_line_ends, resolve_font, FontEntry};

/// One filled triangle in model units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawnTriangle {
    pub(crate) corners: [[f64; 3]; 3],
    pub(crate) color: Option<RgbColor>,
}

/// One placed text run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawnText {
    pub(crate) text: String,
    pub(crate) font: Option<FontEntry>,
    pub(crate) width: f64,
    pub(crate) height: f64,
    /// Column-major 4x4 transform active for the run.
    pub(crate) matrix: [f64; 16],
    pub(crate) mode: MarkupBlockMode,
    /// Anchor of the enclosing screen block, in model units.
    pub(crate) block_origin: [f64; 3],
}

/// Everything one markup tessellation draws.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Drawing {
    /// Strokes in model units.
    pub(crate) polylines: Vec<Vec<[f64; 3]>>,
    pub(crate) triangles: Vec<DrawnTriangle>,
    pub(crate) texts: Vec<DrawnText>,
    /// Strokes and triangles that live in a screen block, so they have no
    /// place in model space.
    pub(crate) screen_space: usize,
    /// Symbols, cylinders, patterns, pictures, point marks, and unknown
    /// commands, which have no neutral stroke form.
    pub(crate) unsupported: usize,
    pub(crate) behavior: u8,
}

/// Resolves the commands of `tess`. A malformed command stream costs this
/// drawing only and is reported.
pub(super) fn resolve_drawing(
    ctx: &DecodeContext<'_>,
    tess: &TessMarkup,
    colors: &[RgbColor],
    fonts: &[FontEntry],
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Drawing>, CodecError> {
    ctx.charge_entities(
        u64::try_from(tess.codes.len())
            .map_err(|_| CodecError::malformed("PRC markup command count exceeds 64 bits"))?,
        "PRC markup tessellation commands",
    )?;
    let content = match decode_markup_tess(tess, losses) {
        Ok(content) => content,
        Err(error) => {
            losses.push(
                crate::loss::PrcLossCode::MarkupTessIncomplete
                    .note(format!("PRC {label} drawing unread: {error}")),
            );
            return Ok(None);
        }
    };
    if content.unclosed_matrices > 0 || content.unclosed_modes > 0 || content.trailing_doubles > 0 {
        losses.push(crate::loss::PrcLossCode::MarkupTessIncomplete.note(format!(
            "PRC {label} drawing ends with {} open matrices, {} open blocks, and {} unread doubles",
            content.unclosed_matrices, content.unclosed_modes, content.trailing_doubles
        )));
    }

    let mut drawing = Drawing {
        behavior: u8::from_ne_bytes(tess.behavior.to_ne_bytes()),
        ..Drawing::default()
    };
    let mut color = None;
    let mut font: Option<FontEntry> = None;
    for command in content.commands {
        match command {
            MarkupCommand::Color { color_index, .. } => {
                color = color_index
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| colors.get(index).copied());
            }
            MarkupCommand::Font { font_index } => {
                font = resolve_font(fonts, font_index).cloned();
            }
            MarkupCommand::Text {
                text,
                width,
                height,
                origin,
                transform,
                mode,
                ..
            } => match text {
                Some(text) => drawing.texts.push(DrawnText {
                    text: normalize_line_ends(&text),
                    font: font.clone(),
                    width,
                    height,
                    matrix: transform,
                    mode,
                    block_origin: origin,
                }),
                None => bump(&mut drawing.unsupported),
            },
            MarkupCommand::Polyline {
                points,
                transform,
                mode,
            } => drawing.stroke(points, &transform, mode, false),
            MarkupCommand::Triangles {
                vertices,
                transform,
                mode,
                ..
            } => {
                for corners in vertices.chunks_exact(3) {
                    if let [a, b, c] = corners {
                        drawing.triangle([*a, *b, *c], &transform, mode, color);
                    }
                }
            }
            MarkupCommand::Quads {
                vertices,
                transform,
                mode,
            } => {
                for corners in vertices.chunks_exact(4) {
                    if let [a, b, c, d] = corners {
                        for triangle in fan_indices([*a, *b, *c, *d]) {
                            drawing.triangle(triangle, &transform, mode, color);
                        }
                    }
                }
            }
            MarkupCommand::Polygon {
                points,
                transform,
                mode,
            } => {
                if let [a, b, c] = points[..] {
                    drawing.triangle([a, b, c], &transform, mode, color);
                } else {
                    drawing.stroke(points, &transform, mode, true);
                }
            }
            MarkupCommand::Points { .. }
            | MarkupCommand::Cylinder { .. }
            | MarkupCommand::Pattern { .. }
            | MarkupCommand::Picture { .. }
            | MarkupCommand::Symbol { .. }
            | MarkupCommand::Unsupported { .. } => bump(&mut drawing.unsupported),
            // Block state is already folded into each primitive, and stroke
            // style has no neutral carrier.
            MarkupCommand::MatrixBlockStart { .. }
            | MarkupCommand::MatrixBlockEnd
            | MarkupCommand::FaceViewStart { .. }
            | MarkupCommand::FaceViewEnd
            | MarkupCommand::FrameDrawStart { .. }
            | MarkupCommand::FrameDrawEnd
            | MarkupCommand::FixedSizeStart { .. }
            | MarkupCommand::FixedSizeEnd
            | MarkupCommand::LineStippleTable { .. }
            | MarkupCommand::LineStippleStart { .. }
            | MarkupCommand::LineStippleEnd
            | MarkupCommand::LineWidth { .. } => {}
        }
    }
    Ok(Some(drawing))
}

impl Drawing {
    fn stroke(
        &mut self,
        points: Vec<[f64; 3]>,
        transform: &[f64; 16],
        mode: MarkupBlockMode,
        closed: bool,
    ) {
        if mode != MarkupBlockMode::None {
            bump(&mut self.screen_space);
            return;
        }
        let mut placed: Vec<[f64; 3]> = points
            .into_iter()
            .map(|point| place(transform, point))
            .collect();
        if closed && placed.len() > 2 {
            if let Some(first) = placed.first().copied() {
                placed.push(first);
            }
        }
        if placed.len() > 1 {
            self.polylines.push(placed);
        } else {
            bump(&mut self.unsupported);
        }
    }

    fn triangle(
        &mut self,
        corners: [[f64; 3]; 3],
        transform: &[f64; 16],
        mode: MarkupBlockMode,
        color: Option<RgbColor>,
    ) {
        if mode != MarkupBlockMode::None {
            bump(&mut self.screen_space);
            return;
        }
        self.triangles.push(DrawnTriangle {
            corners: corners.map(|corner| place(transform, corner)),
            color,
        });
    }
}

fn bump(count: &mut usize) {
    super::add(count, 1);
}

fn place(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}
