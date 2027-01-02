// SPDX-License-Identifier: Apache-2.0
//! Readers for `PRC_TYPE_TOPO_BrepDataCompress` (`156`) and
//! `PRC_TYPE_TOPO_SingleWireBodyCompress` (`155`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};

use crate::bits::{BitError, BitReader};
use crate::model::geom::{BaseTopology, Surface};

use super::curves::{
    read_circle_body, read_compressed_point, read_compressed_vertex, read_curve_body,
    read_ref_or_curve, CompressedRefState, HCG_LINE,
};
use super::nurbs::read_compressed_nurbs;
use crate::model::geomz::{
    CompressedBrep, CompressedConnex, CompressedCurve, CompressedCurveEnds, CompressedCurveKind,
    CompressedFace, CompressedFaceKind, CompressedLoop, CompressedReadWarning, CompressedShell,
    CompressedWire,
};

/// Callbacks supplied by the enclosing geometry reader for embedded plain records.
pub(crate) trait GeomzHost {
    fn read_content_body(
        &mut self,
        reader: &mut BitReader<'_>,
    ) -> Result<(BaseTopology, u8), BitError>;
    fn read_surface(&mut self, reader: &mut BitReader<'_>) -> Result<Surface, BitError>;
    fn read_base_topo(&mut self, reader: &mut BitReader<'_>) -> Result<BaseTopology, BitError>;
}

const HCG_NEW_LOOP: u8 = 0;
const HCG_END_LOOP: u8 = 1;
const HCG_ISO_PLANE: u8 = 2;
const HCG_ISO_CYLINDER: u8 = 3;
const HCG_ISO_TORUS: u8 = 4;
const HCG_ISO_SPHERE: u8 = 5;
const HCG_ISO_CONE: u8 = 6;
const HCG_ISO_NURBS: u8 = 7;
const HCG_ANA_PLANE: u8 = 8;
const HCG_ANA_CYLINDER: u8 = 9;
const HCG_ANA_TORUS: u8 = 10;
const HCG_ANA_SPHERE: u8 = 11;
const HCG_ANA_CONE: u8 = 12;
const HCG_ANA_NURBS: u8 = 13;
const HCG_ANA_GENERIC_FACE: u8 = 14;

fn point_distance([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    let dx = ax - bx;
    let dy = ay - by;
    let dz = az - bz;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn read_iso_face_content<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    face_index: usize,
    read_base_topo: &mut F,
) -> Result<(Vec<CompressedLoop>, Option<usize>), BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let loop_ori = reader.read_bool()?;
    let c0 = read_ref_or_curve(reader, ctx, state, read_base_topo)?;
    let c1 = read_ref_or_curve(reader, ctx, state, read_base_topo)?;
    let third_deduced = reader.read_bool()?;
    let mut c2 = if third_deduced {
        usize::MAX
    } else {
        let ref_no = reader.read_u32_varbits(state.ref_bits)?;
        state.resolve_curve(reader.bit_pos(), ref_no)?
    };
    let fourth_deduced = reader.read_bool()?;
    let mut c3 = if fourth_deduced {
        usize::MAX
    } else {
        let ref_no = reader.read_u32_varbits(state.ref_bits)?;
        state.resolve_curve(reader.bit_pos(), ref_no)?
    };
    let common_vertex = if third_deduced && fourth_deduced {
        Some(read_compressed_vertex(reader, ctx, state, read_base_topo)?)
    } else {
        None
    };
    if third_deduced {
        let slot = state.reserve_curve_slot(reader.bit_pos())?;
        if let Some(c) = state.curves.get_mut(slot) {
            *c = CompressedCurve {
                kind: CompressedCurveKind::Implicit {
                    face_index,
                    side_index: 2,
                },
                ends: CompressedCurveEnds::Omitted,
            };
        }
        c2 = slot;
    }
    if fourth_deduced {
        let slot = state.reserve_curve_slot(reader.bit_pos())?;
        if let Some(c) = state.curves.get_mut(slot) {
            *c = CompressedCurve {
                kind: CompressedCurveKind::Implicit {
                    face_index,
                    side_index: 3,
                },
                ends: CompressedCurveEnds::Omitted,
            };
        }
        c3 = slot;
    }
    Ok((
        vec![CompressedLoop {
            orientation_with_surface: loop_ori,
            curves: vec![c0, c1, c2, c3],
        }],
        common_vertex,
    ))
}

/// Orientation flag, loops and single vertex of one analytic face.
type AnaFaceContent = (bool, Vec<CompressedLoop>, Option<[f64; 3]>);

fn read_ana_face_content<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    is_torus: bool,
    face_index: usize,
    warnings: &mut Vec<CompressedReadWarning>,
    read_base_topo: &mut F,
) -> Result<AnaFaceContent, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let is_trimmed = reader.read_bool()?;
    let mut loops = Vec::new();
    let mut all_vertex_loops_inline = true;
    let mut all_vertex_loops_coincident = true;
    if is_trimmed {
        loop {
            let loop_ori = reader.read_bool()?;
            let mut curves = Vec::new();
            let mut is_inline_single_line = false;
            let mut is_coincident_single_line = false;
            let another_loop;
            loop {
                let start = reader.bit_pos();
                let not_stored = reader.read_bool()?;
                if !not_stored {
                    let ref_no = reader.read_u32_varbits(state.ref_bits)?;
                    let cid = state.resolve_curve(start, ref_no)?;
                    curves.push(cid);
                    is_inline_single_line = false;
                    is_coincident_single_line = false;
                    continue;
                }
                let tag = reader.read_compressed_entity_type()?;
                if !tag.is_curve {
                    match tag.kind {
                        HCG_NEW_LOOP => {
                            another_loop = true;
                            break;
                        }
                        HCG_END_LOOP => {
                            another_loop = false;
                            break;
                        }
                        other => {
                            return Err(BitError::invalid(
                                start,
                                format!("unexpected non-curve code {other} inside ana trim loop"),
                            ));
                        }
                    }
                }
                ctx.charge_entities(1, "PRC compressed ana trim curve")?;
                let cid = state.reserve_curve_slot(start)?;
                let curve = read_curve_body(reader, ctx, state, tag.kind, read_base_topo)?;
                let is_single_line = curves.is_empty() && tag.kind == HCG_LINE;
                let coincident = if is_single_line {
                    match curve.ends {
                        CompressedCurveEnds::Vertices { start: sv, end: ev } => {
                            match (state.vertices.get(sv), state.vertices.get(ev)) {
                                (Some(&p0), Some(&p1)) => {
                                    point_distance(p0, p1) < state.point_tolerance
                                }
                                _ => false,
                            }
                        }
                        _ => false,
                    }
                } else {
                    false
                };
                if let Some(slot) = state.curves.get_mut(cid) {
                    *slot = curve;
                }
                curves.push(cid);
                if curves.len() == 1 && is_single_line {
                    is_inline_single_line = true;
                    is_coincident_single_line = coincident;
                } else {
                    is_inline_single_line = false;
                    is_coincident_single_line = false;
                }
            }
            if curves.is_empty() {
                is_inline_single_line = false;
                is_coincident_single_line = false;
            }
            all_vertex_loops_inline &= is_inline_single_line;
            all_vertex_loops_coincident &= is_coincident_single_line;
            loops.push(CompressedLoop {
                orientation_with_surface: loop_ori,
                curves,
            });
            if !another_loop {
                break;
            }
        }
    }
    let point_on_torus = if is_trimmed && is_torus {
        if all_vertex_loops_inline != all_vertex_loops_coincident {
            warnings.push(CompressedReadWarning::AnaTorusVertexLoopAmbiguous { face_index });
        }
        if all_vertex_loops_inline {
            let (pt, _) = read_compressed_point(reader, state.point_tolerance, read_base_topo)?;
            Some(pt)
        } else {
            None
        }
    } else {
        None
    };
    Ok((is_trimmed, loops, point_on_torus))
}

fn read_iso_nurbs_face<F>(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    face_index: usize,
    warnings: &mut Vec<CompressedReadWarning>,
    read_base_topo: &mut F,
) -> Result<CompressedFace, BitError>
where
    F: FnMut(&mut BitReader<'_>) -> Result<BaseTopology, BitError>,
{
    let orient_with_shell = reader.read_bool()?;
    let loop_ori = reader.read_bool()?;
    let sense = [
        reader.read_bool()?,
        reader.read_bool()?,
        reader.read_bool()?,
    ];
    let surface = read_compressed_nurbs(reader, ctx, state.body_tolerance, face_index, warnings)?;

    let saved_iso_spline = state.iso.spline;
    state.iso.spline = true;
    let mut sides = [0usize; 4];
    let mut referenced = [false; 4];
    let side_res = (|| -> Result<(), BitError> {
        for side_idx in 0..4usize {
            let start = reader.bit_pos();
            let is_ref = reader.read_bool()?;
            if is_ref {
                let ref_no = reader.read_u32_varbits(state.ref_bits)?;
                if let Some(s) = referenced.get_mut(side_idx) {
                    *s = true;
                }
                if let Some(dst) = sides.get_mut(side_idx) {
                    *dst = state.resolve_curve(start, ref_no)?;
                }
            } else {
                ctx.charge_entities(1, "PRC iso NURBS trim curve")?;
                let cid = state.reserve_curve_slot(start)?;
                let curve = if reader.read_bool()? {
                    CompressedCurve {
                        kind: CompressedCurveKind::IsoBoundary {
                            face_index,
                            side_index: u8::try_from(side_idx).unwrap_or(0),
                        },
                        ends: CompressedCurveEnds::Omitted,
                    }
                } else {
                    let is_circle = reader.read_bool()?;
                    if is_circle {
                        read_circle_body(reader, ctx, state, read_base_topo)?
                    } else {
                        CompressedCurve {
                            kind: CompressedCurveKind::Implicit {
                                face_index,
                                side_index: u8::try_from(side_idx).unwrap_or(0),
                            },
                            ends: CompressedCurveEnds::Omitted,
                        }
                    }
                };
                if let Some(slot) = state.curves.get_mut(cid) {
                    *slot = curve;
                }
                if let Some(dst) = sides.get_mut(side_idx) {
                    *dst = cid;
                }
            }
        }
        Ok(())
    })();
    state.iso.spline = saved_iso_spline;
    side_res?;

    // Loop vertices sit between adjacent non-referenced sides: (3,0),(0,1),(1,2),(2,3).
    let mut loop_vertices = [None; 4];
    for (vi, (a, b)) in [(3, 0), (0, 1), (1, 2), (2, 3)].into_iter().enumerate() {
        let ra = referenced.get(a).copied().unwrap_or(true);
        let rb = referenced.get(b).copied().unwrap_or(true);
        if !ra && !rb {
            if let Some(slot) = loop_vertices.get_mut(vi) {
                *slot = Some(read_compressed_vertex(reader, ctx, state, read_base_topo)?);
            }
        }
    }

    Ok(CompressedFace {
        kind: CompressedFaceKind::IsoNurbs {
            sense,
            surface: Box::new(surface),
            loop_vertices,
        },
        shell_index: 0,
        orientation_surface_with_shell: orient_with_shell,
        is_trimmed: true,
        loops: vec![CompressedLoop {
            orientation_with_surface: loop_ori,
            curves: sides.to_vec(),
        }],
        common_vertex: None,
    })
}

fn read_face(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    shell_index: usize,
    face_index: usize,
    warnings: &mut Vec<CompressedReadWarning>,
    host: &mut dyn GeomzHost,
) -> Result<CompressedFace, BitError> {
    let start = reader.bit_pos();
    let tag = reader.read_compressed_entity_type()?;
    if tag.is_curve || matches!(tag.kind, HCG_NEW_LOOP | HCG_END_LOOP) {
        return Err(BitError::invalid(
            start,
            format!(
                "expected compressed face tag, got is_curve={} kind={}",
                tag.is_curve, tag.kind
            ),
        ));
    }
    state.iso.face = tag.kind <= HCG_ISO_NURBS;
    ctx.charge_entities(1, "PRC compressed face")?;

    let mut face = match tag.kind {
        HCG_ISO_PLANE => {
            let nx = reader.read_double()?;
            let ny = reader.read_double()?;
            let positive_z = reader.read_bool()?;
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (loops, common_vertex) =
                read_iso_face_content(reader, ctx, state, face_index, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::IsoPlane { nx, ny, positive_z },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed: true,
                loops,
                common_vertex,
            }
        }
        HCG_ISO_CYLINDER => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (loops, common_vertex) =
                read_iso_face_content(reader, ctx, state, face_index, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::IsoCylinder,
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed: true,
                loops,
                common_vertex,
            }
        }
        HCG_ISO_TORUS => {
            let first_is_major = reader.read_bool()?;
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (loops, common_vertex) =
                read_iso_face_content(reader, ctx, state, face_index, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::IsoTorus { first_is_major },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed: true,
                loops,
                common_vertex,
            }
        }
        HCG_ISO_SPHERE => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (loops, common_vertex) =
                read_iso_face_content(reader, ctx, state, face_index, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::IsoSphere,
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed: true,
                loops,
                common_vertex,
            }
        }
        HCG_ISO_CONE => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (loops, common_vertex) =
                read_iso_face_content(reader, ctx, state, face_index, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::IsoCone,
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed: true,
                loops,
                common_vertex,
            }
        }
        HCG_ISO_NURBS => {
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let mut f = read_iso_nurbs_face(reader, ctx, state, face_index, warnings, &mut rb)?;
            f.shell_index = shell_index;
            f
        }
        HCG_ANA_PLANE => {
            let nx = reader.read_double()?;
            let ny = reader.read_double()?;
            let positive_z = reader.read_bool()?;
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (is_trimmed, loops, _) =
                read_ana_face_content(reader, ctx, state, false, face_index, warnings, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::AnaPlane { nx, ny, positive_z },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        HCG_ANA_CYLINDER => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (is_trimmed, loops, _) =
                read_ana_face_content(reader, ctx, state, false, face_index, warnings, &mut rb)?;
            let (axis_point, _) = read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            let (axis_direction, _) =
                read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::AnaCylinder {
                    axis_point,
                    axis_direction,
                },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        HCG_ANA_TORUS => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (is_trimmed, loops, point_on_torus) =
                read_ana_face_content(reader, ctx, state, true, face_index, warnings, &mut rb)?;
            let (center, _) = read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            let (x_axis, _) = read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            let y_axis = reader.read_vec3()?;
            CompressedFace {
                kind: CompressedFaceKind::AnaTorus {
                    center,
                    x_axis,
                    y_axis,
                    point_on_torus,
                },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        HCG_ANA_SPHERE => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (is_trimmed, loops, _) =
                read_ana_face_content(reader, ctx, state, false, face_index, warnings, &mut rb)?;
            let (center, _) = read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::AnaSphere { center },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        HCG_ANA_CONE => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (is_trimmed, loops, _) =
                read_ana_face_content(reader, ctx, state, false, face_index, warnings, &mut rb)?;
            let (axis_point, _) = read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            let (apex, _) = read_compressed_point(reader, state.point_tolerance, &mut rb)?;
            CompressedFace {
                kind: CompressedFaceKind::AnaCone { axis_point, apex },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        HCG_ANA_NURBS => {
            let orient = reader.read_bool()?;
            let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
            let (is_trimmed, loops, _) =
                read_ana_face_content(reader, ctx, state, false, face_index, warnings, &mut rb)?;
            let surface =
                read_compressed_nurbs(reader, ctx, state.body_tolerance, face_index, warnings)?;
            CompressedFace {
                kind: CompressedFaceKind::AnaNurbs {
                    surface: Box::new(surface),
                },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        HCG_ANA_GENERIC_FACE => {
            let orient = reader.read_bool()?;
            let (is_trimmed, loops, _) = {
                let mut rb = |r: &mut BitReader<'_>| host.read_base_topo(r);
                read_ana_face_content(reader, ctx, state, false, face_index, warnings, &mut rb)?
            };
            let surface = host.read_surface(reader)?;
            CompressedFace {
                kind: CompressedFaceKind::AnaGeneric {
                    surface: Box::new(surface),
                },
                shell_index,
                orientation_surface_with_shell: orient,
                is_trimmed,
                loops,
                common_vertex: None,
            }
        }
        other => {
            return Err(BitError::invalid(
                start,
                format!("unknown compressed face code {other}"),
            ));
        }
    };
    face.shell_index = shell_index;
    Ok(face)
}

fn read_shell(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    state: &mut CompressedRefState,
    shell_index: usize,
    faces: &mut Vec<CompressedFace>,
    warnings: &mut Vec<CompressedReadWarning>,
    host: &mut dyn GeomzHost,
) -> Result<CompressedShell, BitError> {
    let start = reader.bit_pos();
    let single_face = reader.read_bool()?;
    let count_u32 = if single_face {
        1
    } else {
        reader.read_nbits_then_u32()?
    };
    let count = usize::try_from(count_u32)
        .map_err(|_| BitError::invalid(start, "shell face count overflows usize"))?;
    let min_bits = count
        .checked_mul(6)
        .ok_or_else(|| BitError::invalid(start, "shell face bit count overflow"))?;
    if min_bits > reader.bits_left() {
        return Err(BitError::truncated(
            start,
            format!(
                "shell face count {count} requires >= {min_bits} bits ({} left)",
                reader.bits_left()
            ),
        ));
    }
    let first = faces.len();
    let mut face_indices = Vec::new();
    face_indices
        .try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "shell face index allocation failed"))?;
    let mut iso_count: usize = 0;
    for _ in 0..count {
        let fidx = faces.len();
        let face = read_face(reader, ctx, state, shell_index, fidx, warnings, host)?;
        if face.kind.is_iso() {
            iso_count = iso_count
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(start, "shell iso face count overflow"))?;
        }
        face_indices.push(fidx);
        faces.push(face);
    }

    let mut is_iso_flags = Vec::new();
    is_iso_flags
        .try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "shell iso flag allocation failed"))?;
    for _ in 0..count {
        is_iso_flags.push(reader.read_bool()?);
    }

    let end_idx = first
        .checked_add(count)
        .ok_or_else(|| BitError::invalid(start, "shell face slice end overflow"))?;
    let iso_end = first
        .checked_add(iso_count)
        .ok_or_else(|| BitError::invalid(start, "shell iso face end overflow"))?;
    let iso_first = faces.get(first..end_idx).is_some_and(|slice| {
        slice
            .iter()
            .enumerate()
            .all(|(i, f)| f.kind.is_iso() == (i < iso_count))
    });
    let mut next_iso = first;
    let mut next_ana = iso_end;
    let mut restored = Vec::new();
    restored
        .try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "restored iso index allocation failed"))?;
    for &is_iso in &is_iso_flags {
        if is_iso {
            restored.push(next_iso);
            next_iso = next_iso
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(start, "restored iso index overflow"))?;
        } else {
            restored.push(next_ana);
            next_ana = next_ana
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(start, "restored ana index overflow"))?;
        }
    }
    let flags_ok = iso_first && next_iso == iso_end && next_ana == end_idx;
    if !flags_ok {
        warnings.push(CompressedReadWarning::ShellOrderFlagsMismatch { shell_index });
    }
    Ok(CompressedShell {
        single_face,
        face_indices,
        is_iso_flags,
        shell_order: flags_ok.then_some(restored),
    })
}

/// Reads a `PRC_TYPE_TOPO_BrepDataCompress` (`156`) body starting right after
/// its entity tag has been consumed.
pub(crate) fn read_brep_data_compress(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    host: &mut dyn GeomzHost,
) -> Result<CompressedBrep, BitError> {
    let start = reader.bit_pos();
    let (content_base, bbox_behavior) = host.read_content_body(reader)?;
    let tolerance = reader.read_double()?;
    let ref_bits = reader.read_nbits_then_u32()?;
    if ref_bits > 32 {
        return Err(BitError::invalid(
            start,
            format!("compressed body ref_bits {ref_bits} exceeds 32"),
        ));
    }
    let iso_vertex_refs = reader.read_u32_varbits(ref_bits)?;
    let iso_edge_refs = reader.read_u32_varbits(ref_bits)?;
    let vref_usize = usize::try_from(iso_vertex_refs)
        .map_err(|_| BitError::invalid(start, "iso_vertex_refs overflows usize"))?;
    let eref_usize = usize::try_from(iso_edge_refs)
        .map_err(|_| BitError::invalid(start, "iso_edge_refs overflows usize"))?;
    if vref_usize > reader.bits_left() || eref_usize > reader.bits_left() {
        return Err(BitError::truncated(
            start,
            format!(
                "iso ref counts ({iso_vertex_refs}, {iso_edge_refs}) exceed {} bits left",
                reader.bits_left()
            ),
        ));
    }

    let mut state =
        CompressedRefState::new(tolerance, ref_bits, iso_vertex_refs, iso_edge_refs, false)?;
    let mut faces = Vec::new();
    let mut connexes = Vec::new();
    let mut warnings = Vec::new();

    let single_connex = reader.read_bool()?;
    if single_connex {
        let shell = read_shell(reader, ctx, &mut state, 0, &mut faces, &mut warnings, host)?;
        connexes.push(CompressedConnex {
            shells: vec![shell],
        });
    } else {
        let connex_pos = reader.bit_pos();
        let connex_count_u32 = reader.read_nbits_then_u32()?;
        let connex_count = usize::try_from(connex_count_u32)
            .map_err(|_| BitError::invalid(connex_pos, "connex count overflows usize"))?;
        let connex_min_bits = connex_count
            .checked_mul(5)
            .ok_or_else(|| BitError::invalid(connex_pos, "connex bit count overflow"))?;
        if connex_min_bits > reader.bits_left() {
            return Err(BitError::truncated(
                connex_pos,
                format!("connex count {connex_count} exceeds remaining bits"),
            ));
        }
        ctx.charge_entities(u64_from_index(connex_count), "PRC compressed connex")?;
        let mut shell_index: usize = 0;
        for _ in 0..connex_count {
            let sh_pos = reader.bit_pos();
            let shell_count_u32 = reader.read_nbits_then_u32()?;
            let shell_count = usize::try_from(shell_count_u32)
                .map_err(|_| BitError::invalid(sh_pos, "shell count overflows usize"))?;
            if shell_count > reader.bits_left() {
                return Err(BitError::truncated(
                    sh_pos,
                    format!("shell count {shell_count} exceeds remaining bits"),
                ));
            }
            let mut shells = Vec::new();
            shells
                .try_reserve_exact(shell_count)
                .map_err(|_| BitError::invalid(sh_pos, "shell array allocation failed"))?;
            for _ in 0..shell_count {
                let shell = read_shell(
                    reader,
                    ctx,
                    &mut state,
                    shell_index,
                    &mut faces,
                    &mut warnings,
                    host,
                )?;
                shell_index = shell_index
                    .checked_add(1)
                    .ok_or_else(|| BitError::invalid(sh_pos, "shell index overflow"))?;
                shells.push(shell);
            }
            connexes.push(CompressedConnex { shells });
        }
    }

    let face_count = faces.len();
    if face_count > reader.bits_left() {
        return Err(BitError::truncated(
            reader.bit_pos(),
            format!("face BaseTopology count {face_count} exceeds remaining bits"),
        ));
    }
    ctx.charge_entities(
        u64_from_index(face_count),
        "PRC compressed face base topology",
    )?;
    let mut face_base_topos = Vec::new();
    face_base_topos
        .try_reserve_exact(face_count)
        .map_err(|_| BitError::invalid(reader.bit_pos(), "face base topology alloc failed"))?;
    for _ in 0..face_count {
        face_base_topos.push(host.read_base_topo(reader)?);
    }

    Ok(CompressedBrep {
        content_base,
        bbox_behavior,
        tolerance,
        ref_bits,
        iso_vertex_refs,
        iso_edge_refs,
        vertices: state.vertices,
        vertex_tolerances: state.vertex_tolerances,
        curves: state.curves,
        faces,
        face_base_topos,
        connexes,
        warnings,
    })
}

/// Reads a `PRC_TYPE_TOPO_SingleWireBodyCompress` (`155`) body starting right
/// after its entity tag has been consumed.
pub(crate) fn read_single_wire_body_compress(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    host: &mut dyn GeomzHost,
) -> Result<CompressedWire, BitError> {
    let (content_base, bbox_behavior) = host.read_content_body(reader)?;
    let tolerance = reader.read_double()?;
    let mut state = CompressedRefState::new(tolerance, 0, 0, 0, true)?;
    let mut read_base = |r: &mut BitReader<'_>| host.read_base_topo(r);
    let root_curve = read_ref_or_curve(reader, ctx, &mut state, &mut read_base)?;
    Ok(CompressedWire {
        content_base,
        bbox_behavior,
        tolerance,
        curves: state.curves,
        root_curve,
    })
}
