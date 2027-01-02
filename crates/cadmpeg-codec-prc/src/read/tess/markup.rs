// SPDX-License-Identifier: Apache-2.0
//! Reader and typed command decoder for `PRC_TYPE_TESS_Markup` (`176`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::read::common::expect_tag;
use cadmpeg_ir::report::loss::LossNote;

use crate::bits::{BitError, BitReader};
use crate::loss::PrcLossCode;
use crate::model::common::prc_type;
use crate::model::tess::TessMarkup;
use crate::read::common::ReadCtx;

use super::plain::read_content_base_tess_data;

/// Markup code flags from ISO 14739-1.
pub(crate) const MARKUP_IS_MATRIX: u32 = 0x0800_0000;
pub(crate) const MARKUP_IS_EXTRA_DATA: u32 = 0x0400_0000;
pub(crate) const MARKUP_EXTRA_DATA_TYPE_MASK: u32 = 0x03E0_0000;
pub(crate) const MARKUP_EXTRA_DATA_TYPE_SHIFT: u32 = 21;
pub(crate) const MARKUP_INNER_COUNT_MASK: u32 = 0x000F_FFFF;

/// Markup extra-data entity codes.
const ENTITY_PATTERN: u32 = 0;
const ENTITY_PICTURE: u32 = 1;
const ENTITY_TRIANGLES: u32 = 2;
const ENTITY_QUADS: u32 = 3;
const ENTITY_FACE_VIEW_MODE: u32 = 6;
const ENTITY_FRAME_DRAW_MODE: u32 = 7;
const ENTITY_FIXED_SIZE_MODE: u32 = 8;
const ENTITY_SYMBOL: u32 = 9;
const ENTITY_CYLINDER: u32 = 10;
const ENTITY_COLOR: u32 = 11;
const ENTITY_LINE_STIPPLE: u32 = 12;
const ENTITY_FONT: u32 = 13;
const ENTITY_TEXT: u32 = 14;
const ENTITY_POINTS: u32 = 15;
const ENTITY_POLYGON: u32 = 16;
const ENTITY_LINE_WIDTH: u32 = 17;

/// Identity 4x4 column-major matrix.
const IDENTITY_4X4: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Active block drawing mode inside a markup tessellation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkupBlockMode {
    None,
    FaceView,
    FrameDraw,
    FixedSize,
}

/// One typed command decoded from a [`TessMarkup`] code/coordinate stream.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MarkupCommand {
    MatrixBlockStart {
        matrix: [f64; 16],
        declared_inner_codes: u32,
        declared_doubles: u32,
    },
    MatrixBlockEnd,
    FaceViewStart {
        origin: Option<[f64; 3]>,
        declared_inner_codes: u32,
        declared_doubles: u32,
    },
    FaceViewEnd,
    FrameDrawStart {
        origin: Option<[f64; 3]>,
        declared_inner_codes: u32,
        declared_doubles: u32,
    },
    FrameDrawEnd,
    FixedSizeStart {
        origin: Option<[f64; 3]>,
        declared_inner_codes: u32,
        declared_doubles: u32,
    },
    FixedSizeEnd,
    Polyline {
        points: Vec<[f64; 3]>,
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    Triangles {
        vertices: Vec<[f64; 3]>,
        remainder_doubles: u32,
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    Quads {
        vertices: Vec<[f64; 3]>,
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    Polygon {
        points: Vec<[f64; 3]>,
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    Points {
        points: Vec<[f64; 3]>,
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    Cylinder {
        params: [f64; 3],
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    Pattern {
        points: Vec<[f64; 3]>,
        inner_codes: Vec<u32>,
    },
    Picture {
        inner_codes: Vec<u32>,
    },
    Symbol {
        pattern_index: u32,
        point: [f64; 3],
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    /// Color index into the file structure global colors table (`raw_index / 3`
    /// when aligned to a triple).
    Color {
        color_index: Option<u32>,
        raw_index: u32,
    },
    LineStippleTable {
        values: [f64; 10],
    },
    LineStippleStart {
        style_index: u32,
    },
    LineStippleEnd,
    /// One-based font index as stored in the markup stream.
    Font {
        font_index: u32,
    },
    Text {
        string_index: u32,
        text: Option<String>,
        width: f64,
        height: f64,
        origin: [f64; 3],
        transform: [f64; 16],
        mode: MarkupBlockMode,
    },
    LineWidth {
        width: Option<f64>,
    },
    Unsupported {
        extra_data_type: u32,
        inner_codes: Vec<u32>,
        doubles: Vec<f64>,
    },
}

/// Complete typed representation of a decoded [`TessMarkup`] stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct MarkupContent {
    pub(crate) commands: Vec<MarkupCommand>,
    pub(crate) unclosed_matrices: usize,
    pub(crate) unclosed_modes: usize,
    pub(crate) trailing_doubles: usize,
    pub(crate) unsupported_entities: usize,
}

/// Reads one `PRC_TYPE_TESS_Markup` (`176`).
pub(crate) fn read_tess_markup(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<TessMarkup, BitError> {
    expect_tag(reader, prc_type::TESS_MARKUP)?;
    let base = read_content_base_tess_data(reader, ctx)?;
    let n_codes = reader.read_length(1)?;
    let mut codes = ctx.alloc_vec(n_codes, "PRC markup codes")?;
    for _ in 0..n_codes {
        codes.push(reader.read_u32()?);
    }
    let n_strings = reader.read_length(1)?;
    let mut text_strings = ctx.alloc_vec(n_strings, "PRC markup strings")?;
    for _ in 0..n_strings {
        text_strings.push(reader.read_string(Some(ctx.decode))?);
    }
    let label = reader.read_string(Some(ctx.decode))?;
    let behavior = reader.read_i8()?;
    ctx.eval_schema(reader, prc_type::TESS_MARKUP)?;
    Ok(TessMarkup {
        base,
        codes,
        text_strings,
        label,
        behavior,
    })
}

/// Decodes a [`TessMarkup`] command stream into typed [`MarkupCommand`] values,
/// multiplying nested column-major 4x4 matrices and reporting any unsupported
/// entity kinds in `losses`.
pub(crate) fn decode_markup_tess(
    markup: &TessMarkup,
    losses: &mut Vec<LossNote>,
) -> Result<MarkupContent, BitError> {
    let codes = &markup.codes;
    let coords = &markup.base.coordinates;
    let mut commands = Vec::new();
    let mut matrix_stack: Vec<[f64; 16]> = Vec::new();
    let mut mode_stack: Vec<(MarkupBlockMode, [f64; 3])> = Vec::new();
    let mut unsupported_entities: usize = 0;

    let mut ci: usize = 0;
    let mut di: usize = 0;

    while ci < codes.len() {
        let first = *codes
            .get(ci)
            .ok_or_else(|| BitError::invalid(0, "markup code index out of range"))?;
        let dbls_u32 = *codes
            .get(ci.checked_add(1).unwrap_or(codes.len()))
            .ok_or_else(|| BitError::invalid(0, "markup ended mid-entity"))?;
        let dbls = usize::try_from(dbls_u32)
            .map_err(|_| BitError::invalid(0, "markup double count overflows usize"))?;
        let inner_u32 = first & MARKUP_INNER_COUNT_MASK;
        let inner = usize::try_from(inner_u32)
            .map_err(|_| BitError::invalid(0, "markup inner code count overflows usize"))?;
        ci = ci
            .checked_add(2)
            .ok_or_else(|| BitError::invalid(0, "markup code cursor overflow"))?;

        let cur_matrix = matrix_stack.last().copied().unwrap_or(IDENTITY_4X4);
        let (cur_mode, cur_origin) = mode_stack
            .last()
            .copied()
            .unwrap_or((MarkupBlockMode::None, [0.0, 0.0, 0.0]));

        // A block ends with a word that declares neither codes nor doubles.
        let opens_block = inner_u32 != 0 || dbls_u32 != 0;
        if (first & MARKUP_IS_MATRIX) != 0 {
            if opens_block {
                let raw = take_doubles(coords, &mut di, 16)?;
                let mut mat = IDENTITY_4X4;
                mat.copy_from_slice(raw);
                let combined = mul_mat4_col_major(&cur_matrix, &mat);
                matrix_stack.push(combined);
                commands.push(MarkupCommand::MatrixBlockStart {
                    matrix: mat,
                    declared_inner_codes: inner_u32,
                    declared_doubles: dbls_u32,
                });
            } else {
                matrix_stack.pop();
                commands.push(MarkupCommand::MatrixBlockEnd);
            }
            continue;
        }

        if (first & MARKUP_IS_EXTRA_DATA) == 0 {
            let pts = take_points(coords, &mut di, dbls)?;
            commands.push(MarkupCommand::Polyline {
                points: pts,
                transform: cur_matrix,
                mode: cur_mode,
            });
            let inner_end = ci
                .checked_add(inner)
                .ok_or_else(|| BitError::invalid(0, "markup inner code cursor overflow"))?;
            if inner_end > codes.len() {
                return Err(BitError::truncated(
                    0,
                    "markup polyline inner codes truncated",
                ));
            }
            ci = inner_end;
            continue;
        }

        let et = (first & MARKUP_EXTRA_DATA_TYPE_MASK) >> MARKUP_EXTRA_DATA_TYPE_SHIFT;
        match et {
            ENTITY_FACE_VIEW_MODE | ENTITY_FRAME_DRAW_MODE | ENTITY_FIXED_SIZE_MODE => {
                let mode_kind = match et {
                    ENTITY_FACE_VIEW_MODE => MarkupBlockMode::FaceView,
                    ENTITY_FRAME_DRAW_MODE => MarkupBlockMode::FrameDraw,
                    _ => MarkupBlockMode::FixedSize,
                };
                if opens_block {
                    let origin = if dbls >= 3 || et == ENTITY_FRAME_DRAW_MODE {
                        let s = take_doubles(coords, &mut di, 3)?;
                        let &[ox, oy, oz] = s else {
                            return Err(BitError::invalid(0, "markup origin expected 3 doubles"));
                        };
                        Some([ox, oy, oz])
                    } else {
                        None
                    };
                    mode_stack.push((mode_kind, origin.unwrap_or([0.0, 0.0, 0.0])));
                    commands.push(match mode_kind {
                        MarkupBlockMode::FaceView => MarkupCommand::FaceViewStart {
                            origin,
                            declared_inner_codes: inner_u32,
                            declared_doubles: dbls_u32,
                        },
                        MarkupBlockMode::FrameDraw => MarkupCommand::FrameDrawStart {
                            origin,
                            declared_inner_codes: inner_u32,
                            declared_doubles: dbls_u32,
                        },
                        _ => MarkupCommand::FixedSizeStart {
                            origin,
                            declared_inner_codes: inner_u32,
                            declared_doubles: dbls_u32,
                        },
                    });
                } else {
                    mode_stack.pop();
                    commands.push(match mode_kind {
                        MarkupBlockMode::FaceView => MarkupCommand::FaceViewEnd,
                        MarkupBlockMode::FrameDraw => MarkupCommand::FrameDrawEnd,
                        _ => MarkupCommand::FixedSizeEnd,
                    });
                }
            }
            ENTITY_PATTERN => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                let points = take_points(coords, &mut di, dbls)?;
                commands.push(MarkupCommand::Pattern {
                    points,
                    inner_codes,
                });
            }
            ENTITY_PICTURE => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: picture entity carries zero coordinate doubles by spec
                let _ = take_doubles(coords, &mut di, dbls)?;
                commands.push(MarkupCommand::Picture { inner_codes });
            }
            ENTITY_TRIANGLES => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: triangle entities carry no defined inner codes
                let _ = inner_codes;
                let usable = dbls.checked_sub(dbls % 3).map_or(0, |v| v);
                let rem = dbls_u32 % 9;
                let vertices = take_points(coords, &mut di, usable)?;
                if usable < dbls {
                    let tail = dbls.checked_sub(usable).map_or(0, |v| v);
                    // discarded-value: preserve stream alignment across trailing scalar doubles
                    let _ = take_doubles(coords, &mut di, tail)?;
                }
                commands.push(MarkupCommand::Triangles {
                    vertices,
                    remainder_doubles: rem,
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_QUADS => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: quad entities carry no defined inner codes
                let _ = inner_codes;
                let vertices = take_points(coords, &mut di, dbls)?;
                commands.push(MarkupCommand::Quads {
                    vertices,
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_SYMBOL => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                let pattern_index = inner_codes.first().copied().unwrap_or(0);
                let raw = take_doubles(coords, &mut di, dbls)?;
                let &[px, py, pz] = raw else {
                    return Err(BitError::invalid(
                        0,
                        format!("markup symbol expected 3 doubles, got {}", raw.len()),
                    ));
                };
                commands.push(MarkupCommand::Symbol {
                    pattern_index,
                    point: [px, py, pz],
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_CYLINDER => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: cylinder entities carry no defined inner codes
                let _ = inner_codes;
                let raw = take_doubles(coords, &mut di, dbls)?;
                let &[c0, c1, c2] = raw else {
                    return Err(BitError::invalid(
                        0,
                        format!("markup cylinder expected 3 doubles, got {}", raw.len()),
                    ));
                };
                commands.push(MarkupCommand::Cylinder {
                    params: [c0, c1, c2],
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_COLOR => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                let raw_index = inner_codes.first().copied().unwrap_or(0);
                let color_index = (raw_index % 3 == 0).then_some(raw_index / 3);
                commands.push(MarkupCommand::Color {
                    color_index,
                    raw_index,
                });
            }
            ENTITY_LINE_STIPPLE => {
                if dbls == 10 {
                    let raw = take_doubles(coords, &mut di, 10)?;
                    let mut values = [0.0f64; 10];
                    values.copy_from_slice(raw);
                    commands.push(MarkupCommand::LineStippleTable { values });
                } else if dbls == 0 && inner <= 1 {
                    if inner == 1 {
                        let inner_codes = take_codes(codes, &mut ci, 1)?;
                        let style_index = inner_codes.first().copied().unwrap_or(0);
                        commands.push(MarkupCommand::LineStippleStart { style_index });
                    } else {
                        commands.push(MarkupCommand::LineStippleEnd);
                    }
                } else {
                    let inner_codes = take_codes(codes, &mut ci, inner)?;
                    let doubles = take_doubles(coords, &mut di, dbls)?.to_vec();
                    unsupported_entities = unsupported_entities
                        .checked_add(1)
                        .unwrap_or(unsupported_entities);
                    commands.push(MarkupCommand::Unsupported {
                        extra_data_type: et,
                        inner_codes,
                        doubles,
                    });
                }
            }
            ENTITY_FONT => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                let font_index = inner_codes.first().copied().unwrap_or(0);
                commands.push(MarkupCommand::Font { font_index });
            }
            ENTITY_TEXT => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                let string_index = inner_codes.first().copied().unwrap_or(0);
                let raw = take_doubles(coords, &mut di, dbls)?;
                let &[width, height] = raw else {
                    return Err(BitError::invalid(
                        0,
                        format!("markup text expected 2 doubles, got {}", raw.len()),
                    ));
                };
                let text = usize::try_from(string_index)
                    .ok()
                    .and_then(|idx| markup.text_strings.get(idx).cloned());
                commands.push(MarkupCommand::Text {
                    string_index,
                    text,
                    width,
                    height,
                    origin: cur_origin,
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_POINTS => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: point-list entities carry no defined inner codes
                let _ = inner_codes;
                let points = take_points(coords, &mut di, dbls)?;
                commands.push(MarkupCommand::Points {
                    points,
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_POLYGON => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: polygon entities carry no defined inner codes
                let _ = inner_codes;
                let points = take_points(coords, &mut di, dbls)?;
                commands.push(MarkupCommand::Polygon {
                    points,
                    transform: cur_matrix,
                    mode: cur_mode,
                });
            }
            ENTITY_LINE_WIDTH => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                // discarded-value: line-width entities carry no defined inner codes
                let _ = inner_codes;
                let raw = take_doubles(coords, &mut di, dbls)?;
                let width = raw.first().copied();
                commands.push(MarkupCommand::LineWidth { width });
            }
            other => {
                let inner_codes = take_codes(codes, &mut ci, inner)?;
                let doubles = take_doubles(coords, &mut di, dbls)?.to_vec();
                unsupported_entities = unsupported_entities
                    .checked_add(1)
                    .unwrap_or(unsupported_entities);
                commands.push(MarkupCommand::Unsupported {
                    extra_data_type: other,
                    inner_codes,
                    doubles,
                });
            }
        }
    }

    if unsupported_entities > 0 {
        losses.push(
            PrcLossCode::TessellationMarkupEntityUnsupported.note(format!(
            "markup tessellation contains {unsupported_entities} unsupported extra-data entities"
        )),
        );
    }

    Ok(MarkupContent {
        commands,
        unclosed_matrices: matrix_stack.len(),
        unclosed_modes: mode_stack.len(),
        trailing_doubles: coords.len().checked_sub(di).map_or(0, |v| v),
        unsupported_entities,
    })
}

fn take_codes(codes: &[u32], cur: &mut usize, count: usize) -> Result<Vec<u32>, BitError> {
    let end = cur
        .checked_add(count)
        .ok_or_else(|| BitError::invalid(0, "markup inner code cursor overflow"))?;
    let slice = codes
        .get(*cur..end)
        .ok_or_else(|| BitError::truncated(0, "markup inner codes truncated"))?;
    *cur = end;
    Ok(slice.to_vec())
}

fn take_doubles<'a>(
    coords: &'a [f64],
    cur: &mut usize,
    count: usize,
) -> Result<&'a [f64], BitError> {
    let end = cur
        .checked_add(count)
        .ok_or_else(|| BitError::invalid(0, "markup doubles cursor overflow"))?;
    let slice = coords
        .get(*cur..end)
        .ok_or_else(|| BitError::truncated(0, "markup coordinate doubles truncated"))?;
    *cur = end;
    Ok(slice)
}

fn take_points(coords: &[f64], cur: &mut usize, doubles: usize) -> Result<Vec<[f64; 3]>, BitError> {
    if !doubles.is_multiple_of(3) {
        return Err(BitError::invalid(
            0,
            format!("markup point double count {doubles} is not a multiple of 3"),
        ));
    }
    let raw = take_doubles(coords, cur, doubles)?;
    let mut pts = Vec::new();
    pts.try_reserve_exact(doubles / 3)
        .map_err(|_| BitError::invalid(0, "markup points allocation failed"))?;
    for chunk in raw.chunks_exact(3) {
        if let [x, y, z] = chunk {
            pts.push([*x, *y, *z]);
        }
    }
    Ok(pts)
}

fn mul_mat4_col_major(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0f64; 16];
    for (out_column, b_column) in out.chunks_exact_mut(4).zip(b.chunks_exact(4)) {
        for (row, cell) in out_column.iter_mut().enumerate() {
            *cell = a
                .chunks_exact(4)
                .zip(b_column)
                .map(|(a_column, factor)| a_column.get(row).copied().unwrap_or(0.0) * factor)
                .sum();
        }
    }
    out
}
