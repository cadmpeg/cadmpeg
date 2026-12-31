// SPDX-License-Identifier: Apache-2.0
//! Bounded reader for uncompressed HOOPS Stream Format (`.w3d`) opcodes:
//! comment lines (`;`), file info (`I`), segment open/close (`(` / `)`),
//! modelling matrix (`%`), RGB color (`~`), uncompressed triangle shells (`S`),
//! and clean end-of-stream termination (`Z`). Compressed, quantized, connected,
//! and unsupported opcodes report `has_unsupported` so `dwf/w3d.decode-pending`
//! fires honestly.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, OccurrenceId, ProductDefinitionId, TessellationId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::planar::Rgba;

const HSF_PREFIX: &[u8] = b";; HSF V";
const PRECISION_BYTE_VERSION: (u16, u16) = (20, 90);

// resource-cap: MAX_W3D_OPCODES = 4
const MAX_W3D_OPCODES: usize = 65_536;

// resource-cap: MAX_W3D_SEGMENT_DEPTH = 4
const MAX_W3D_SEGMENT_DEPTH: usize = 64;

// resource-cap: MAX_W3D_SHELL_VERTICES = 2
const MAX_W3D_SHELL_VERTICES: usize = 250_000;

// resource-cap: MAX_W3D_SHELL_TRIANGLES = 2
const MAX_W3D_SHELL_TRIANGLES: usize = 500_000;

// resource-cap: MAX_W3D_SHELLS = 2
const MAX_W3D_SHELLS: usize = 4_096;

/// One decoded uncompressed HSF `Shell` primitive.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dShell {
    pub(crate) name: String,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
}

/// Decoded contents of one `.w3d` HSF stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct W3dScene {
    pub(crate) version: Option<(u16, u16)>,
    pub(crate) shells: Vec<W3dShell>,
    pub(crate) has_unsupported: bool,
    pub(crate) unsupported_reason: Option<String>,
}

impl W3dScene {
    fn note_unsupported(&mut self, reason: impl Into<String>) {
        self.has_unsupported = true;
        if self.unsupported_reason.is_none() {
            self.unsupported_reason = Some(reason.into());
        }
    }
}

#[derive(Debug, Clone)]
struct SegmentState {
    name: String,
    matrix: Option<[f32; 12]>,
    color: Option<Rgba>,
}

/// Parses an uncompressed subset of a `.w3d` HOOPS Stream Format stream.
pub(crate) fn parse_w3d_stream(bytes: &[u8]) -> W3dScene {
    let mut scene = W3dScene::default();
    let Some(version) = parse_hsf_version_pair(bytes) else {
        scene.note_unsupported("stream does not start with a valid HSF version header");
        return scene;
    };
    scene.version = Some(version);

    let mut view = View::over_retained(bytes);
    let mut stack: Vec<SegmentState> = vec![SegmentState {
        name: "root".to_owned(),
        matrix: None,
        color: None,
    }];

    for _ in 0..MAX_W3D_OPCODES {
        let Some(opcode) = view.u8() else {
            return scene;
        };
        match opcode {
            b';' => {
                if !skip_comment_line(&mut view) {
                    scene.note_unsupported("unterminated HSF comment");
                    return scene;
                }
            }
            b'I' => {
                if view.u32_le().is_none() {
                    scene.note_unsupported("truncated HSF file-info record");
                    return scene;
                }
            }
            b'(' => {
                let Some(name_bytes) = read_pstr(&mut view) else {
                    scene.note_unsupported("truncated HSF segment open");
                    return scene;
                };
                if stack.len() >= MAX_W3D_SEGMENT_DEPTH {
                    scene.note_unsupported("HSF segment nesting exceeded MAX_W3D_SEGMENT_DEPTH");
                    return scene;
                }
                let name = std::str::from_utf8(name_bytes)
                    .map_or_else(|_| format!("segment-{}", stack.len()), str::to_owned);
                let inherited_color = stack.last().and_then(|s| s.color);
                stack.push(SegmentState {
                    name,
                    matrix: None,
                    color: inherited_color,
                });
            }
            b')' => {
                if stack.len() <= 1 {
                    scene.note_unsupported("unbalanced HSF segment close");
                    return scene;
                }
                stack.pop();
            }
            b'%' => {
                if version >= PRECISION_BYTE_VERSION {
                    match view.u8() {
                        Some(0) => {}
                        _ => {
                            scene.note_unsupported("unsupported HSF modelling matrix precision");
                            return scene;
                        }
                    }
                }
                let Some(mat) = read_f32_array_12(&mut view) else {
                    scene.note_unsupported("truncated HSF modelling matrix");
                    return scene;
                };
                if let Some(current) = stack.last_mut() {
                    current.matrix = Some(mat);
                }
            }
            b'~' => {
                let Some(mask) = view.u8() else {
                    scene.note_unsupported("truncated HSF color mask");
                    return scene;
                };
                if mask & 0x80 != 0 && view.u8().is_none() {
                    scene.note_unsupported("truncated HSF extended color mask");
                    return scene;
                }
                let (Some(r), Some(g), Some(b)) = (view.u8(), view.u8(), view.u8()) else {
                    scene.note_unsupported("truncated HSF color RGB payload");
                    return scene;
                };
                if let Some(current) = stack.last_mut() {
                    current.color = Some(Rgba::rgb(r, g, b));
                }
            }
            b'S' => {
                if scene.shells.len() >= MAX_W3D_SHELLS {
                    scene.note_unsupported("HSF shell count exceeded MAX_W3D_SHELLS");
                    return scene;
                }
                match read_uncompressed_shell(&mut view, version) {
                    Ok((positions, triangles)) => {
                        let current = stack.last();
                        let name = current.map_or_else(
                            || format!("shell-{}", scene.shells.len()),
                            |s| s.name.clone(),
                        );
                        let matrix = stack.iter().rev().find_map(|s| s.matrix);
                        let color = current.and_then(|s| s.color);
                        scene.shells.push(W3dShell {
                            name,
                            positions,
                            triangles,
                            matrix,
                            color,
                        });
                    }
                    Err(reason) => {
                        scene.note_unsupported(reason);
                        return scene;
                    }
                }
            }
            b'Z' => {
                if view.remaining() == 0 {
                    return scene;
                }
                scene.note_unsupported("trailing or compressed bytes after HSF terminator `Z`");
                return scene;
            }
            other => {
                scene.note_unsupported(format!("unsupported HSF opcode 0x{other:02x}"));
                return scene;
            }
        }
    }

    scene.note_unsupported("HSF opcode count exceeded MAX_W3D_OPCODES");
    scene
}

/// Lowers decoded uncompressed [`W3dScene`] shells into `Tessellation`,
/// `ProductDefinition`, `Occurrence`, and `Appearance` records in `ir`.
pub(crate) fn lower_w3d_scene(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root_def_id: &ProductDefinitionId,
    stream_idx: usize,
    scene: &W3dScene,
    scale_to_mm: f64,
) -> Result<(), CodecError> {
    if scene.shells.is_empty() {
        return Ok(());
    }

    let mut appearances: BTreeMap<Rgba, AppearanceId> = BTreeMap::new();
    let mut occ_ids: Vec<OccurrenceId> = Vec::new();
    let mut binding_counter: usize = 0;

    for (shell_idx, shell) in scene.shells.iter().enumerate() {
        let vertices: Vec<FinitePoint3> = shell
            .positions
            .iter()
            .map(|&[x, y, z]| {
                FinitePoint3::new(Point3::new(
                    x * scale_to_mm,
                    y * scale_to_mm,
                    z * scale_to_mm,
                ))
                .ok_or_else(|| CodecError::malformed("non-finite scaled W3D vertex"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mesh = TessellationMesh::List {
            vertices,
            triangles: shell.triangles.clone(),
        };

        let def_id = ProductDefinitionId::mint(format!(
            "dwf:model:product#w3d-{stream_idx}-shell-{shell_idx}"
        ))
        .map_err(|e| CodecError::malformed(format!("invalid W3D product id: {e}")))?;
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        if !shell.name.trim().is_empty() {
            def.source_name = Some(shell.name.clone());
            def.title = Some(shell.name.clone());
        }

        let tess_id = TessellationId::mint(format!(
            "dwf:model:tessellation#w3d-{stream_idx}-shell-{shell_idx}"
        ))
        .map_err(|e| CodecError::malformed(format!("invalid W3D tessellation id: {e}")))?;
        let tess = Tessellation::from_parts(tess_id.clone(), mesh, Vec::new())
            .map_err(|e| CodecError::malformed(format!("invalid W3D tessellation: {e}")))?
            .with_of(Meshed::Definition {
                definition: def_id.clone(),
                name: NonBlankString::new(shell.name.clone()),
                color: None,
                visible: None,
            });

        let transform = shell
            .matrix
            .and_then(|m| matrix_to_transform(m, scale_to_mm));
        let occ_id = OccurrenceId::mint(format!(
            "dwf:model:occurrence#w3d-{stream_idx}-shell-{shell_idx}"
        ))
        .map_err(|e| CodecError::malformed(format!("invalid W3D occurrence id: {e}")))?;
        let mut occ = Occurrence::new(occ_id.clone(), def_id.clone(), transform);
        if !shell.name.trim().is_empty() {
            occ.name = Some(shell.name.clone());
        }

        let lane_bytes = u64_from_index(shell.positions.len())
            .checked_mul(24)
            .and_then(|v| {
                u64_from_index(shell.triangles.len())
                    .checked_mul(12)
                    .and_then(|t| v.checked_add(t))
            })
            .ok_or_else(|| CodecError::malformed("W3D mesh byte estimate overflow"))?;
        ctx.retain_bytes(lane_bytes, "retain W3D uncompressed shell")?;
        ctx.charge_entities(3, "W3D shell product, occurrence, tessellation")?;
        ir.model.product_definitions.push(def);
        ir.model.occurrences.push(occ);
        ir.model.tessellations.push(tess);
        occ_ids.push(occ_id);

        if let Some(rgba) = shell.color {
            let app_id = if let Some(existing) = appearances.get(&rgba) {
                existing.clone()
            } else {
                let id = AppearanceId::mint(format!(
                    "dwf:model:appearance#w3d-rgba-{:02x}{:02x}{:02x}{:02x}",
                    rgba.r, rgba.g, rgba.b, rgba.a
                ))
                .map_err(|e| CodecError::malformed(format!("invalid W3D appearance id: {e}")))?;
                let mut app = Appearance::of_color(
                    id.clone(),
                    "dwf.w3d",
                    Color::from_rgba8(rgba.r, rgba.g, rgba.b, rgba.a),
                );
                app.name = Some(format!("#{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b));
                ctx.charge_entities(1, "W3D appearance asset")?;
                ir.model.appearances.push(app);
                appearances.insert(rgba, id.clone());
                id
            };
            let binding_id = AppearanceBindingId::mint(format!(
                "dwf:model:appearance-binding#w3d-{stream_idx}-{binding_counter}"
            ))
            .map_err(|e| CodecError::malformed(format!("invalid W3D binding id: {e}")))?;
            binding_counter = binding_counter
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("W3D binding count overflow"))?;
            ctx.charge_entities(1, "W3D appearance binding")?;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                binding_id,
                AppearanceTarget::Tessellation(tess_id),
                app_id,
            ));
        }
    }

    if let Some(root_def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == *root_def_id)
    {
        if !occ_ids.is_empty() && root_def.kind.is_none() {
            root_def.kind = Some(ProductDefinitionKind::Assembly);
        }
        root_def.occurrences.extend(occ_ids);
    }

    Ok(())
}

fn parse_hsf_version_pair(bytes: &[u8]) -> Option<(u16, u16)> {
    let rest = bytes.strip_prefix(HSF_PREFIX)?;
    let line_end = rest
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .unwrap_or(rest.len());
    let head = std::str::from_utf8(rest.get(..line_end)?).ok()?;
    let ver_token = head
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ';')
        .next()?;
    let (maj_s, min_s) = ver_token.split_once('.')?;
    let major = maj_s.parse::<u16>().ok()?;
    let minor = min_s.parse::<u16>().ok()?;
    Some((major, minor))
}

fn skip_comment_line(view: &mut View<'_>) -> bool {
    while let Some(byte) = view.u8() {
        if byte == b'\n' {
            return true;
        }
    }
    false
}

fn read_pstr<'a>(view: &mut View<'a>) -> Option<&'a [u8]> {
    let len = usize::from(view.u8()?);
    view.take(len)
}

fn read_f32_array_12(view: &mut View<'_>) -> Option<[f32; 12]> {
    let mut out = [0.0_f32; 12];
    for slot in &mut out {
        let value = view.f32_le()?;
        if !value.is_finite() {
            return None;
        }
        *slot = value;
    }
    Some(out)
}

type ShellGeometry = (Vec<[f64; 3]>, Vec<[u32; 3]>);

fn read_uncompressed_shell(
    view: &mut View<'_>,
    version: (u16, u16),
) -> Result<ShellGeometry, &'static str> {
    if version >= PRECISION_BYTE_VERSION {
        match view.u8() {
            Some(0) => {}
            _ => return Err("unsupported HSF shell precision"),
        }
    }
    let flags = view.u8().ok_or("truncated HSF shell flags")?;
    if flags & 0x01 != 0 {
        return Err("quantized HSF shell points are not decoded");
    }
    if flags & 0x40 != 0 {
        return Err("Edgebreaker-connected HSF shell is not decoded");
    }
    if flags & (0x80 | 0x20 | 0x08) != 0 {
        return Err("unsupported HSF shell attributes or extended flags");
    }
    if flags & 0x10 == 0 && view.u32_le().is_none() {
        return Err("truncated HSF shell refinement index");
    }
    let _subop = view.u8().ok_or("truncated HSF shell sub-opcode")?;
    let vertex_count_u32 = view.u32_le().ok_or("truncated HSF shell vertex count")?;
    let vertex_count =
        usize::try_from(vertex_count_u32).map_err(|_| "HSF vertex count overflow")?;
    if vertex_count > MAX_W3D_SHELL_VERTICES {
        return Err("HSF shell vertex count exceeded MAX_W3D_SHELL_VERTICES");
    }
    let vertex_bytes = vertex_count
        .checked_mul(12)
        .ok_or("HSF vertex byte size overflow")?;
    if vertex_bytes > view.remaining() {
        return Err("truncated HSF shell vertex data");
    }
    let mut positions = Vec::new();
    for _ in 0..vertex_count {
        let (Some(x), Some(y), Some(z)) = (view.f32_le(), view.f32_le(), view.f32_le()) else {
            return Err("truncated HSF shell vertex data");
        };
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Err("non-finite HSF shell vertex");
        }
        positions.push([f64::from(x), f64::from(y), f64::from(z)]);
    }

    let face_encoding = view.u8().ok_or("truncated HSF shell face encoding")?;
    if face_encoding != 1 {
        return Err("unsupported HSF shell face encoding");
    }
    let face_len_u32 = view
        .u32_le()
        .ok_or("truncated HSF shell face list length")?;
    let face_len = usize::try_from(face_len_u32).map_err(|_| "HSF face length overflow")?;
    let face_bytes = view.take(face_len).ok_or("truncated HSF shell face list")?;
    let (&width, values) = face_bytes
        .split_first()
        .ok_or("empty HSF shell face list")?;
    let stride = match width {
        8 => 1_usize,
        16 => 2_usize,
        32 => 4_usize,
        _ => return Err("unsupported HSF face index width"),
    };
    if values.len().checked_rem(stride) != Some(0) {
        return Err("misaligned HSF face list");
    }
    let mut fv = View::over_retained(values);
    let mut remaining = values
        .len()
        .checked_div(stride)
        .ok_or("HSF face stride division error")?;
    let mut triangles = Vec::new();
    let mut strip = Vec::new();

    while remaining > 0 {
        let count_u32 = read_face_int(&mut fv, width).ok_or("truncated HSF face count")?;
        remaining = remaining
            .checked_sub(1)
            .ok_or("HSF face remaining underflow")?;
        let count = usize::try_from(count_u32).map_err(|_| "HSF face count overflow")?;
        if count > remaining {
            return Err("truncated HSF face strip");
        }
        strip.clear();
        for _ in 0..count {
            let idx = read_face_int(&mut fv, width).ok_or("truncated HSF face index")?;
            if idx >= vertex_count_u32 {
                return Err("HSF face index out of bounds");
            }
            strip.push(idx);
        }
        remaining = remaining
            .checked_sub(count)
            .ok_or("HSF face remaining underflow")?;
        for (i, window) in strip.windows(3).enumerate() {
            if triangles.len() >= MAX_W3D_SHELL_TRIANGLES {
                return Err("HSF shell triangle count exceeded MAX_W3D_SHELL_TRIANGLES");
            }
            if let [a, b, c] = *window {
                triangles.push(if i.is_multiple_of(2) {
                    [a, b, c]
                } else {
                    [b, a, c]
                });
            }
        }
    }

    if positions.is_empty() || triangles.is_empty() {
        return Err("HSF shell has no valid triangles");
    }
    Ok((positions, triangles))
}

fn read_face_int(view: &mut View<'_>, width: u8) -> Option<u32> {
    match width {
        8 => view.u8().map(u32::from),
        16 => view.u16_le().map(u32::from),
        32 => view.u32_le(),
        _ => None,
    }
}

fn matrix_to_transform(m: [f32; 12], scale_to_mm: f64) -> Option<Transform> {
    let f = m.map(f64::from);
    Transform::affine([
        [f[0], f[3], f[6], f[9] * scale_to_mm],
        [f[1], f[4], f[7], f[10] * scale_to_mm],
        [f[2], f[5], f[8], f[11] * scale_to_mm],
    ])
}
