// SPDX-License-Identifier: Apache-2.0
//! Bounded reader for HOOPS Stream Format (`.w3d`) opcodes:
//! comment lines (`;`), file info (`I`), segment open/close (`(` / `)`),
//! modelling matrix (`%`), RGB color (`~`), user index/value (`U`),
//! visibility (`V`), include segment (`Y`), camera (`K`), shells (`S` with
//! raw or uniform bbox-quantized points, vertex normals, and per-vertex/face
//! colors), meshes (`m`), wires (`L`, `P`, `C`, `A`, `E`), polygons (`G`),
//! markers (`M`), cylinders (`c`), spheres (`s`), and EOF terminator (`Z`).
//! Compressed/Edgebreaker and unsupported opcodes report `has_unsupported` so
//! `dwf/w3d.decode-pending` fires honestly.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, OccurrenceId, ProductDefinitionId, TessellationId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, Meshed, ShadedVertex, Tessellation, TessellationMesh,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::object_data::NodeBindings;
use crate::planar::Rgba;
use crate::w3d_geom::{
    self, W3dCamera, W3dCurveKind, W3dCylinder, W3dEmitCounters, W3dInclude, W3dMarkerCloud,
    W3dPolygon, W3dSphere, W3dWire, MAX_W3D_POLY_POINTS,
};

const HSF_PREFIX: &[u8] = b";; HSF V";
const PRECISION_BYTE_VERSION: (u16, u16) = (20, 90);

// resource-cap: MAX_W3D_OPCODES = 4
const MAX_W3D_OPCODES: usize = 65_536;

// resource-cap: MAX_W3D_SEGMENT_DEPTH = 4
const MAX_W3D_SEGMENT_DEPTH: usize = 64;

// resource-cap: MAX_W3D_SHELLS = 2
const MAX_W3D_SHELLS: usize = 4_096;

/// One decoded HSF `Shell` (`S`) or `Mesh` (`m`) primitive.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct W3dShell {
    pub(crate) name: String,
    pub(crate) positions: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) vertex_colors: Vec<Rgba>,
    pub(crate) face_colors: Vec<Rgba>,
    pub(crate) matrix: Option<[f32; 12]>,
    pub(crate) color: Option<Rgba>,
    pub(crate) node_id: Option<String>,
    pub(crate) visible: Option<bool>,
}

/// Decoded contents of one `.w3d` HSF stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct W3dScene {
    pub(crate) version: Option<(u16, u16)>,
    pub(crate) shells: Vec<W3dShell>,
    pub(crate) wires: Vec<W3dWire>,
    pub(crate) polygons: Vec<W3dPolygon>,
    pub(crate) markers: Vec<W3dMarkerCloud>,
    pub(crate) cylinders: Vec<W3dCylinder>,
    pub(crate) spheres: Vec<W3dSphere>,
    pub(crate) cameras: Vec<W3dCamera>,
    pub(crate) includes: Vec<W3dInclude>,
    pub(crate) has_unsupported: bool,
    pub(crate) unsupported_reason: Option<String>,
}

impl W3dScene {
    pub(crate) fn is_empty(&self) -> bool {
        self.shells.is_empty()
            && self.wires.is_empty()
            && self.polygons.is_empty()
            && self.markers.is_empty()
            && self.cylinders.is_empty()
            && self.spheres.is_empty()
            && self.cameras.is_empty()
            && self.includes.is_empty()
    }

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
    node_id: Option<String>,
    visible: Option<bool>,
}

type ActiveSegmentState = (
    String,
    Option<[f32; 12]>,
    Option<Rgba>,
    Option<String>,
    Option<bool>,
);

fn active_state(stack: &[SegmentState]) -> ActiveSegmentState {
    let current = stack.last();
    let name = current.map_or_else(|| "root".to_owned(), |s| s.name.clone());
    let matrix = stack.iter().rev().find_map(|s| s.matrix);
    let color = current.and_then(|s| s.color);
    let node_id = stack.iter().rev().find_map(|s| s.node_id.clone());
    let visible = stack.iter().rev().find_map(|s| s.visible);
    (name, matrix, color, node_id, visible)
}

/// Parses a `.w3d` HOOPS Stream Format stream.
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
        node_id: None,
        visible: None,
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
                    node_id: None,
                    visible: None,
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
            b'U' => {
                let Some(kind) = view.u8() else {
                    scene.note_unsupported("truncated HSF user-data kind");
                    return scene;
                };
                let value = match kind {
                    0 => view.u32_le().map(|v| v.to_string()),
                    1 => read_pstr(&mut view)
                        .and_then(|b| std::str::from_utf8(b).ok().map(str::to_owned)),
                    _ => {
                        scene.note_unsupported(format!("unsupported HSF user-data kind {kind}"));
                        return scene;
                    }
                };
                let Some(node_id) = value else {
                    scene.note_unsupported("truncated HSF user-data payload");
                    return scene;
                };
                if let Some(current) = stack.last_mut() {
                    current.node_id = (!node_id.trim().is_empty()).then_some(node_id);
                }
            }
            b'V' => {
                let Some(vis_byte) = view.u8() else {
                    scene.note_unsupported("truncated HSF visibility opcode");
                    return scene;
                };
                if let Some(current) = stack.last_mut() {
                    current.visible = Some(vis_byte != 0);
                }
            }
            b'Y' => {
                let Some(target_bytes) = read_pstr(&mut view) else {
                    scene.note_unsupported("truncated HSF include-segment target");
                    return scene;
                };
                let Ok(target_segment) = std::str::from_utf8(target_bytes) else {
                    scene.note_unsupported("non-UTF-8 HSF include-segment target");
                    return scene;
                };
                let (_, matrix, _, node_id, visible) = active_state(&stack);
                scene.includes.push(W3dInclude {
                    target_segment: target_segment.to_owned(),
                    matrix,
                    node_id,
                    visible,
                });
            }
            b'K' => {
                let (Some(eye), Some(target), Some(up)) = (
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                ) else {
                    scene.note_unsupported("truncated HSF camera vectors");
                    return scene;
                };
                let (Some(fw), Some(fh), Some(proj)) = (view.f32_le(), view.f32_le(), view.u8())
                else {
                    scene.note_unsupported("truncated HSF camera projection fields");
                    return scene;
                };
                if !fw.is_finite() || !fh.is_finite() || fw <= 0.0 || fh <= 0.0 {
                    scene.note_unsupported("invalid HSF camera field dimensions");
                    return scene;
                }
                let (name, _, _, _, _) = active_state(&stack);
                scene.cameras.push(W3dCamera {
                    name,
                    eye,
                    target,
                    up,
                    field_w: f64::from(fw),
                    field_h: f64::from(fh),
                    perspective: proj != 0,
                });
            }
            b'S' => {
                if scene.shells.len() >= MAX_W3D_SHELLS {
                    scene.note_unsupported("HSF shell count exceeded MAX_W3D_SHELLS");
                    return scene;
                }
                match w3d_geom::read_shell_extended(&mut view, version, PRECISION_BYTE_VERSION) {
                    Ok(parsed) => {
                        let (name, matrix, color, node_id, visible) = active_state(&stack);
                        scene.shells.push(W3dShell {
                            name,
                            positions: parsed.positions,
                            triangles: parsed.triangles,
                            normals: parsed.normals,
                            vertex_colors: parsed.vertex_colors,
                            face_colors: parsed.face_colors,
                            matrix,
                            color,
                            node_id,
                            visible,
                        });
                    }
                    Err(reason) => {
                        scene.note_unsupported(reason);
                        return scene;
                    }
                }
            }
            b'm' => {
                if scene.shells.len() >= MAX_W3D_SHELLS {
                    scene.note_unsupported("HSF mesh count exceeded MAX_W3D_SHELLS");
                    return scene;
                }
                match w3d_geom::read_mesh_grid(&mut view) {
                    Ok(parsed) => {
                        let (name, matrix, color, node_id, visible) = active_state(&stack);
                        scene.shells.push(W3dShell {
                            name,
                            positions: parsed.positions,
                            triangles: parsed.triangles,
                            normals: parsed.normals,
                            vertex_colors: parsed.vertex_colors,
                            face_colors: parsed.face_colors,
                            matrix,
                            color,
                            node_id,
                            visible,
                        });
                    }
                    Err(reason) => {
                        scene.note_unsupported(reason);
                        return scene;
                    }
                }
            }
            b'L' => {
                let (Some(p0), Some(p1)) = (
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                ) else {
                    scene.note_unsupported("truncated HSF line opcode");
                    return scene;
                };
                let (name, matrix, color, node_id, visible) = active_state(&stack);
                scene.wires.push(W3dWire {
                    name,
                    kind: W3dCurveKind::Line(p0, p1),
                    matrix,
                    color,
                    node_id,
                    visible,
                });
            }
            b'P' => match w3d_geom::read_point_list_f32(&mut view, MAX_W3D_POLY_POINTS) {
                Ok(pts) => {
                    let (name, matrix, color, node_id, visible) = active_state(&stack);
                    scene.wires.push(W3dWire {
                        name,
                        kind: W3dCurveKind::Polyline(pts),
                        matrix,
                        color,
                        node_id,
                        visible,
                    });
                }
                Err(reason) => {
                    scene.note_unsupported(reason);
                    return scene;
                }
            },
            b'G' => match w3d_geom::read_point_list_f32(&mut view, MAX_W3D_POLY_POINTS) {
                Ok(points) => {
                    let (name, matrix, color, node_id, visible) = active_state(&stack);
                    scene.polygons.push(W3dPolygon {
                        name,
                        points,
                        matrix,
                        color,
                        node_id,
                        visible,
                    });
                }
                Err(reason) => {
                    scene.note_unsupported(reason);
                    return scene;
                }
            },
            b'M' => match w3d_geom::read_point_list_f32(&mut view, MAX_W3D_POLY_POINTS) {
                Ok(positions) => {
                    let (name, matrix, color, node_id, visible) = active_state(&stack);
                    scene.markers.push(W3dMarkerCloud {
                        name,
                        positions,
                        matrix,
                        color,
                        node_id,
                        visible,
                    });
                }
                Err(reason) => {
                    scene.note_unsupported(reason);
                    return scene;
                }
            },
            b'C' | b'A' => {
                let (Some(start), Some(mid), Some(end)) = (
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                ) else {
                    scene.note_unsupported("truncated HSF circle/arc opcode");
                    return scene;
                };
                let (name, matrix, color, node_id, visible) = active_state(&stack);
                let kind = if opcode == b'C' {
                    W3dCurveKind::Circle { start, mid, end }
                } else {
                    W3dCurveKind::Arc { start, mid, end }
                };
                scene.wires.push(W3dWire {
                    name,
                    kind,
                    matrix,
                    color,
                    node_id,
                    visible,
                });
            }
            b'E' => {
                let (Some(center), Some(major), Some(minor)) = (
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                ) else {
                    scene.note_unsupported("truncated HSF ellipse opcode");
                    return scene;
                };
                let (name, matrix, color, node_id, visible) = active_state(&stack);
                scene.wires.push(W3dWire {
                    name,
                    kind: W3dCurveKind::Ellipse {
                        center,
                        major,
                        minor,
                    },
                    matrix,
                    color,
                    node_id,
                    visible,
                });
            }
            b'c' => {
                let (Some(base), Some(apex), Some(radius), Some(caps)) = (
                    w3d_geom::read_vec3_f32(&mut view),
                    w3d_geom::read_vec3_f32(&mut view),
                    view.f32_le(),
                    view.u8(),
                ) else {
                    scene.note_unsupported("truncated HSF cylinder opcode");
                    return scene;
                };
                if !radius.is_finite() || radius <= 0.0 {
                    scene.note_unsupported("invalid HSF cylinder radius");
                    return scene;
                }
                let (name, matrix, color, node_id, visible) = active_state(&stack);
                scene.cylinders.push(W3dCylinder {
                    name,
                    base,
                    apex,
                    radius: f64::from(radius),
                    caps,
                    matrix,
                    color,
                    node_id,
                    visible,
                });
            }
            b's' => {
                let (Some(center), Some(radius)) =
                    (w3d_geom::read_vec3_f32(&mut view), view.f32_le())
                else {
                    scene.note_unsupported("truncated HSF sphere opcode");
                    return scene;
                };
                if !radius.is_finite() || radius <= 0.0 {
                    scene.note_unsupported("invalid HSF sphere radius");
                    return scene;
                }
                let (name, matrix, color, node_id, visible) = active_state(&stack);
                scene.spheres.push(W3dSphere {
                    name,
                    center,
                    radius: f64::from(radius),
                    matrix,
                    color,
                    node_id,
                    visible,
                });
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

struct LowerW3dState {
    appearances: BTreeMap<Rgba, AppearanceId>,
    segment_defs: BTreeMap<String, ProductDefinitionId>,
    new_occ_ids: Vec<OccurrenceId>,
    counters: W3dEmitCounters,
}

struct TargetSpec<'a> {
    tag: &'a str,
    idx: usize,
    name: &'a str,
    node_id: Option<&'a str>,
    matrix: Option<[f32; 12]>,
    visible: Option<bool>,
}

impl LowerW3dState {
    fn new() -> Self {
        Self {
            appearances: BTreeMap::new(),
            segment_defs: BTreeMap::new(),
            new_occ_ids: Vec::new(),
            counters: W3dEmitCounters::default(),
        }
    }

    fn resolve_target_def(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        bindings: &NodeBindings,
        stream_idx: usize,
        scale_to_mm: f64,
        spec: &TargetSpec<'_>,
    ) -> Result<ProductDefinitionId, CodecError> {
        let transform = spec
            .matrix
            .and_then(|m| matrix_to_transform(m, scale_to_mm));
        if let Some((bound_def, bound_occ)) = bindings.match_target(spec.node_id, spec.name) {
            if let Some(tf) = transform {
                NodeBindings::attach_transform(ir, &bound_occ, tf);
            }
            if let Some(vis) = spec.visible {
                if let Some(occ) = ir.model.occurrences.iter_mut().find(|o| o.id == bound_occ) {
                    occ.visible = Some(vis);
                }
            }
            if !spec.name.trim().is_empty() {
                self.segment_defs
                    .entry(spec.name.trim().to_ascii_lowercase())
                    .or_insert_with(|| bound_def.clone());
            }
            return Ok(bound_def);
        }

        let def_id = ProductDefinitionId::mint(format!(
            "dwf:model:product#w3d-{stream_idx}-{}-{}",
            spec.tag, spec.idx
        ))
        .map_err(|e| CodecError::malformed(format!("invalid W3D product id: {e}")))?;
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        if !spec.name.trim().is_empty() {
            def.source_name = Some(spec.name.to_owned());
            def.title = Some(spec.name.to_owned());
            self.segment_defs
                .entry(spec.name.trim().to_ascii_lowercase())
                .or_insert_with(|| def_id.clone());
        }
        let occ_id = OccurrenceId::mint(format!(
            "dwf:model:occurrence#w3d-{stream_idx}-{}-{}",
            spec.tag, spec.idx
        ))
        .map_err(|e| CodecError::malformed(format!("invalid W3D occurrence id: {e}")))?;
        let mut occ = Occurrence::new(occ_id.clone(), def_id.clone(), transform);
        if !spec.name.trim().is_empty() {
            occ.name = Some(spec.name.to_owned());
        }
        occ.visible = spec.visible;
        ctx.charge_entities(2, "W3D product and occurrence")?;
        ir.model.product_definitions.push(def);
        ir.model.occurrences.push(occ);
        self.new_occ_ids.push(occ_id);
        Ok(def_id)
    }
}

/// Lowers decoded [`W3dScene`] primitives into CADIR `Tessellation`, `Body`,
/// `PointCloud`, `SavedView`, `ProductDefinition`, `Occurrence`, and
/// `Appearance` records, binding matched node IDs directly to `bindings`.
pub(crate) fn lower_w3d_scene(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root_def_id: &ProductDefinitionId,
    stream_idx: usize,
    scene: &W3dScene,
    scale_to_mm: f64,
    bindings: &NodeBindings,
) -> Result<(), CodecError> {
    if scene.is_empty() {
        return Ok(());
    }
    let mut state = LowerW3dState::new();

    // Shells and mesh grids.
    for (shell_idx, shell) in scene.shells.iter().enumerate() {
        let def_id = state.resolve_target_def(
            ctx,
            ir,
            bindings,
            stream_idx,
            scale_to_mm,
            &TargetSpec {
                tag: "shell",
                idx: shell_idx,
                name: &shell.name,
                node_id: shell.node_id.as_deref(),
                matrix: shell.matrix,
                visible: shell.visible,
            },
        )?;
        let mesh = if shell.normals.len() == shell.positions.len() && !shell.normals.is_empty() {
            let vertices: Vec<ShadedVertex<FinitePoint3, FiniteVector3>> = shell
                .positions
                .iter()
                .zip(&shell.normals)
                .map(|(&[x, y, z], &[nx, ny, nz])| {
                    let position = FinitePoint3::new(Point3::new(
                        x * scale_to_mm,
                        y * scale_to_mm,
                        z * scale_to_mm,
                    ))
                    .ok_or_else(|| CodecError::malformed("non-finite scaled W3D vertex"))?;
                    let normal = FiniteVector3::new(Vector3::new(nx, ny, nz))
                        .ok_or_else(|| CodecError::malformed("non-finite W3D normal"))?;
                    Ok(ShadedVertex { position, normal })
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            TessellationMesh::ShadedList {
                vertices,
                triangles: shell.triangles.clone(),
            }
        } else {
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
                .collect::<Result<Vec<_>, CodecError>>()?;
            TessellationMesh::List {
                vertices,
                triangles: shell.triangles.clone(),
            }
        };

        let tess_id = TessellationId::mint(format!(
            "dwf:model:tessellation#w3d-{stream_idx}-shell-{shell_idx}"
        ))
        .map_err(|e| CodecError::malformed(format!("invalid W3D tessellation id: {e}")))?;
        let mut tess = Tessellation::from_parts(tess_id.clone(), mesh, Vec::new())
            .map_err(|e| CodecError::malformed(format!("invalid W3D tessellation: {e}")))?
            .with_of(Meshed::Definition {
                definition: def_id,
                name: NonBlankString::new(shell.name.clone()),
                color: None,
                visible: shell.visible,
            });
        if shell.vertex_colors.len() == shell.positions.len() && !shell.vertex_colors.is_empty() {
            let colors = shell
                .vertex_colors
                .iter()
                .map(|c| Color::from_rgba8(c.r, c.g, c.b, c.a))
                .collect();
            tess = tess
                .with_colors(Some(MeshColors {
                    values: colors,
                    ..MeshColors::new(ColorAddressing::Vertex)
                }))
                .map_err(|e| CodecError::malformed(format!("invalid W3D vertex colors: {e}")))?;
        } else if shell.face_colors.len() == shell.triangles.len() && !shell.face_colors.is_empty()
        {
            let colors = shell
                .face_colors
                .iter()
                .map(|c| Color::from_rgba8(c.r, c.g, c.b, c.a))
                .collect();
            tess = tess
                .with_colors(Some(MeshColors {
                    values: colors,
                    ..MeshColors::new(ColorAddressing::Triangle)
                }))
                .map_err(|e| CodecError::malformed(format!("invalid W3D face colors: {e}")))?;
        }

        let lane_bytes = u64_from_index(shell.positions.len())
            .checked_mul(24)
            .and_then(|v| {
                u64_from_index(shell.triangles.len())
                    .checked_mul(12)
                    .and_then(|t| v.checked_add(t))
            })
            .ok_or_else(|| CodecError::malformed("W3D mesh byte estimate overflow"))?;
        ctx.retain_bytes(lane_bytes, "retain W3D shell")?;
        ctx.charge_entities(1, "W3D shell tessellation")?;
        ir.model.tessellations.push(tess);

        if let Some(rgba) = shell.color {
            let app_id = w3d_geom::ensure_w3d_appearance(ctx, ir, &mut state.appearances, rgba)?;
            let bnum = state.counters.binding;
            state.counters.binding = state
                .counters
                .binding
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("W3D binding count overflow"))?;
            let binding_id = AppearanceBindingId::mint(format!(
                "dwf:model:appearance-binding#w3d-{stream_idx}-{bnum}"
            ))
            .map_err(|e| CodecError::malformed(format!("invalid W3D binding id: {e}")))?;
            ctx.charge_entities(1, "W3D appearance binding")?;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                binding_id,
                AppearanceTarget::Tessellation(tess_id),
                app_id,
            ));
        }
    }

    // Wireframe and conic curve primitives (`L`, `P`, `C`, `A`, `E`).
    for (idx, wire) in scene.wires.iter().enumerate() {
        let app_id = match wire.color {
            Some(c) => Some(w3d_geom::ensure_w3d_appearance(
                ctx,
                ir,
                &mut state.appearances,
                c,
            )?),
            None => None,
        };
        if let Some(body_id) = w3d_geom::emit_wire_body(
            ctx,
            ir,
            &mut state.counters,
            stream_idx,
            wire,
            scale_to_mm,
            app_id,
        )? {
            let def_id = state.resolve_target_def(
                ctx,
                ir,
                bindings,
                stream_idx,
                scale_to_mm,
                &TargetSpec {
                    tag: "wire",
                    idx,
                    name: &wire.name,
                    node_id: wire.node_id.as_deref(),
                    matrix: None,
                    visible: wire.visible,
                },
            )?;
            attach_body_to_def(ir, &def_id, body_id);
        }
    }

    // Planar polygon sheets (`G`).
    for (idx, poly) in scene.polygons.iter().enumerate() {
        let app_id = match poly.color {
            Some(c) => Some(w3d_geom::ensure_w3d_appearance(
                ctx,
                ir,
                &mut state.appearances,
                c,
            )?),
            None => None,
        };
        if let Some(body_id) = w3d_geom::emit_polygon_body(
            ctx,
            ir,
            &mut state.counters,
            stream_idx,
            poly,
            scale_to_mm,
            app_id,
        )? {
            let def_id = state.resolve_target_def(
                ctx,
                ir,
                bindings,
                stream_idx,
                scale_to_mm,
                &TargetSpec {
                    tag: "poly",
                    idx,
                    name: &poly.name,
                    node_id: poly.node_id.as_deref(),
                    matrix: None,
                    visible: poly.visible,
                },
            )?;
            attach_body_to_def(ir, &def_id, body_id);
        }
    }

    // Analytic cylinders (`c`).
    for (idx, cyl) in scene.cylinders.iter().enumerate() {
        let app_id = match cyl.color {
            Some(c) => Some(w3d_geom::ensure_w3d_appearance(
                ctx,
                ir,
                &mut state.appearances,
                c,
            )?),
            None => None,
        };
        if let Some(body_id) = w3d_geom::emit_cylinder_body(
            ctx,
            ir,
            &mut state.counters,
            stream_idx,
            cyl,
            scale_to_mm,
            app_id,
        )? {
            let def_id = state.resolve_target_def(
                ctx,
                ir,
                bindings,
                stream_idx,
                scale_to_mm,
                &TargetSpec {
                    tag: "cyl",
                    idx,
                    name: &cyl.name,
                    node_id: cyl.node_id.as_deref(),
                    matrix: None,
                    visible: cyl.visible,
                },
            )?;
            attach_body_to_def(ir, &def_id, body_id);
        }
    }

    // Analytic spheres (`s`).
    for (idx, sphere) in scene.spheres.iter().enumerate() {
        let app_id = match sphere.color {
            Some(c) => Some(w3d_geom::ensure_w3d_appearance(
                ctx,
                ir,
                &mut state.appearances,
                c,
            )?),
            None => None,
        };
        if let Some(body_id) = w3d_geom::emit_sphere_body(
            ctx,
            ir,
            &mut state.counters,
            stream_idx,
            sphere,
            scale_to_mm,
            app_id,
        )? {
            let def_id = state.resolve_target_def(
                ctx,
                ir,
                bindings,
                stream_idx,
                scale_to_mm,
                &TargetSpec {
                    tag: "sph",
                    idx,
                    name: &sphere.name,
                    node_id: sphere.node_id.as_deref(),
                    matrix: None,
                    visible: sphere.visible,
                },
            )?;
            attach_body_to_def(ir, &def_id, body_id);
        }
    }

    // Marker point clouds (`M`).
    for (idx, cloud) in scene.markers.iter().enumerate() {
        let def_id = state.resolve_target_def(
            ctx,
            ir,
            bindings,
            stream_idx,
            scale_to_mm,
            &TargetSpec {
                tag: "marker",
                idx,
                name: &cloud.name,
                node_id: cloud.node_id.as_deref(),
                matrix: None,
                visible: cloud.visible,
            },
        )?;
        w3d_geom::emit_point_cloud(
            ctx,
            ir,
            &mut state.counters,
            stream_idx,
            &def_id,
            cloud,
            scale_to_mm,
        )?;
    }

    // Segment include instances (`Y`).
    for (idx, inc) in scene.includes.iter().enumerate() {
        let key = inc.target_segment.trim().to_ascii_lowercase();
        let target_def = state.segment_defs.get(&key).cloned().or_else(|| {
            bindings
                .match_target(inc.node_id.as_deref(), &inc.target_segment)
                .map(|(d, _)| d)
        });
        if let Some(proto_id) = target_def {
            let occ_id =
                OccurrenceId::mint(format!("dwf:model:occurrence#w3d-{stream_idx}-inc-{idx}"))
                    .map_err(|e| {
                        CodecError::malformed(format!("invalid W3D include occ id: {e}"))
                    })?;
            let transform = inc.matrix.and_then(|m| matrix_to_transform(m, scale_to_mm));
            let mut occ = Occurrence::new(occ_id.clone(), proto_id, transform);
            occ.name = Some(inc.target_segment.clone());
            occ.visible = inc.visible;
            ctx.charge_entities(1, "W3D include segment occurrence")?;
            ir.model.occurrences.push(occ);
            state.new_occ_ids.push(occ_id);
        }
    }

    // Cameras (`K`) -> `SavedView`.
    for cam in &scene.cameras {
        w3d_geom::emit_saved_view(
            ctx,
            ir,
            &mut state.counters,
            stream_idx,
            root_def_id,
            cam,
            scale_to_mm,
        )?;
    }

    if let Some(root_def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == *root_def_id)
    {
        if !state.new_occ_ids.is_empty() && root_def.kind.is_none() {
            root_def.kind = Some(ProductDefinitionKind::Assembly);
        }
        root_def.occurrences.extend(state.new_occ_ids);
    }

    Ok(())
}

fn attach_body_to_def(ir: &mut CadIr, def_id: &ProductDefinitionId, body_id: BodyId) {
    if let Some(def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|d| d.id == *def_id)
    {
        def.bodies.push(body_id);
    }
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

fn matrix_to_transform(m: [f32; 12], scale_to_mm: f64) -> Option<Transform> {
    let f = m.map(f64::from);
    Transform::affine([
        [f[0], f[3], f[6], f[9] * scale_to_mm],
        [f[1], f[4], f[7], f[10] * scale_to_mm],
        [f[2], f[5], f[8], f[11] * scale_to_mm],
    ])
}
