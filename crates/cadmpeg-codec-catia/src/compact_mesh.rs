// SPDX-License-Identifier: Apache-2.0
//! Display tessellation from a compact face-mesh node.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::pole_box::EPS_HULL_ROUNDING;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::Face;

use crate::display_mesh::TopologyIndex;
use crate::face_carrier::FaceCarrier;
use crate::grouped_mesh::{grouped_mesh, oriented, GroupedMesh, MeshPacket};
use crate::layout::{
    compact_face_count_first_header as count_first, compact_face_count_u8_header as count_u8,
    compact_face_mesh_prefix as mesh_prefix, compact_face_record_header as record_header,
};
use crate::loss::CatiaLossCode;
use crate::mesh_index::{mesh_points, MeshIndex};
use crate::surface_distance::{box_holds, point_box, vertex_rounding};
use crate::surfacic_mesh::vertex_boxes;
use crate::visualization_table::{
    compressed_rows, coordinate, raw_rows, row_control, REPEATED_ROW,
};
use crate::wire::bytes::parse_count;

const NODE: [u8; 4] = [0x04, 0x04, 0xfd, 0xff];
const TOKEN: [u8; 4] = [0xff, 0xff, 0x02, 0x00];
const COUNT_FIRST: [u8; 4] = [0xff, 0xff, 0x00, 0xff];
const COUNT_U8: [u8; 3] = [0xff, 0xff, 0x00];
const MAGIC: [u8; 4] = [0xa5, 0xd4, 0x68, 0x53];
const COLOR_MARK: [u8; 4] = [0x04, 0x04, 0xff, 0xff];
const COLOR_MARK_PREFIX: [u8; 3] = [0x04, 0x04, 0xff];
const FACE_TAG: [u8; 4] = [0x02, 0x00, 0x33, 0x32];
// resource-cap: MAX_VERTICES = 2
const MAX_VERTICES: usize = 2_000_000;
// resource-cap: MAX_PRIMITIVES = 2
const MAX_PRIMITIVES: usize = 200_000;
// resource-cap: MAX_VERTEX_READS_PER_INPUT_BYTE = 4
const MAX_VERTEX_READS_PER_INPUT_BYTE: usize = 8;
const TOKEN_WINDOW: usize = 64;
const HEADER_WINDOW: usize = 48;
const NO_EXTRA: u16 = 0xffff;

pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    file: &[u8],
    ir: &mut CadIr,
    report: &mut DecodeBody,
) -> Result<(), cadmpeg_core::CodecError> {
    if !ir.model.tessellations.is_empty() {
        return Ok(());
    }
    let CompactNodes { nodes, stopped } = find_nodes(file);
    if let Some(at) = stopped {
        report.losses.push(CatiaLossCode::GeometryDisplayMeshCompactUnreadable.note(format!(
            "compact face-mesh nodes from byte {at} are unread, because the vertices that the markers claim are more than the file stores"
        )));
    }
    if nodes.is_empty() {
        return Ok(());
    }
    let boxes = vertex_boxes(ir).all();
    let charged = |code: CatiaLossCode| report.losses.iter().any(|loss| loss.code == code.kind());
    let unread_result = charged(CatiaLossCode::TopologyE5ResultUnread);
    let surfaces = ModelSurfaces::new(ctx, ir, charged(CatiaLossCode::TopologyE5FaceUnread))?;
    let mut tessellations = Vec::new();
    let mut omitted = 0u64;
    let mut unread = 0u64;
    let mut assumed = 0u64;
    for (index, node) in nodes.iter().enumerate() {
        let hi = index
            .checked_add(1)
            .and_then(|next| nodes.get(next))
            .map_or(file.len(), |next| next.at);
        match emit_node(file, node, hi, index)? {
            NodeEmit::Mesh {
                tessellation,
                assumed: form,
            } => {
                if unread_result || mesh_agrees(ctx, ir, &surfaces, &boxes, &tessellation, node)? {
                    if form {
                        assumed = assumed.checked_add(1).ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed(
                                "CATIA assumed compact mesh count overflow",
                            )
                        })?;
                    }
                    tessellations.push(tessellation);
                } else {
                    unread = unread.checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed(
                            "CATIA unread compact mesh count overflow",
                        )
                    })?;
                }
            }
            NodeEmit::Partial {
                tessellation,
                omitted: skipped,
                assumed: form,
            } => {
                omitted = omitted.checked_add(skipped).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA omitted compact face count overflow")
                })?;
                if unread_result || mesh_agrees(ctx, ir, &surfaces, &boxes, &tessellation, node)? {
                    if form {
                        assumed = assumed.checked_add(1).ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed(
                                "CATIA assumed compact mesh count overflow",
                            )
                        })?;
                    }
                    tessellations.push(tessellation);
                } else {
                    unread = unread.checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed(
                            "CATIA unread compact mesh count overflow",
                        )
                    })?;
                }
            }
            NodeEmit::Unread { omitted: skipped } => {
                omitted = omitted.checked_add(skipped).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA omitted compact face count overflow")
                })?;
                unread = unread.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA unread compact mesh count overflow")
                })?;
            }
        }
    }
    ir.model.tessellations = tessellations;
    if omitted > 0 {
        report.losses.push(
            CatiaLossCode::GeometryDisplayMeshCompactFaceUnread
                .note(format!(
                    "{omitted} compact face records do not close as an upfront triangle, strip, or fan run"
                ))
                .with_count(omitted),
        );
    }
    if unread > 0 {
        report.losses.push(
            CatiaLossCode::GeometryDisplayMeshCompactUnreadable
                .note(format!(
                    "{unread} compact face-mesh nodes admit no closed oriented triangle on the stored geometry"
                ))
                .with_count(unread),
        );
    }
    if assumed > 0 {
        report.losses.push(
            CatiaLossCode::GeometryDisplayMeshCompactFormAssumed
                .note(format!(
                    "{assumed} compact face-mesh nodes use a one-byte count, color b0, or a 51 record without a color header"
                ))
                .with_count(assumed),
        );
    }
    Ok(())
}

pub(crate) fn stored_positions(file: &[u8]) -> Vec<Vec<FinitePoint3>> {
    find_nodes(file)
        .nodes
        .iter()
        .filter_map(|node| {
            let slots = node.points.iter().zip(&node.row_of).enumerate();
            slots
                .filter(|(slot, (_, row))| slot == *row)
                .map(|(_, (&[x, y, z], _))| {
                    FinitePoint3::new(Point3::new(f64::from(x), f64::from(y), f64::from(z)))
                })
                .collect()
        })
        .collect()
}

struct CompactNode {
    at: usize,
    end: usize,
    sag: f32,
    /// The coordinates of each vertex slot.
    points: Vec<[f32; 3]>,
    /// For each slot, the first slot of the run of repeated rows that it is in.
    row_of: Vec<usize>,
    assumed: bool,
}

enum NodeEmit {
    Mesh {
        tessellation: Tessellation,
        assumed: bool,
    },
    Partial {
        tessellation: Tessellation,
        omitted: u64,
        assumed: bool,
    },
    Unread {
        omitted: u64,
    },
}

struct CompactNodes {
    nodes: Vec<CompactNode>,
    stopped: Option<usize>,
}

fn find_nodes(file: &[u8]) -> CompactNodes {
    let mut nodes = Vec::<CompactNode>::new();
    let reads = WorkBudget::new(
        file.len()
            .checked_mul(MAX_VERTEX_READS_PER_INPUT_BYTE)
            .unwrap_or(file.len()),
    );
    let mut pos = 0usize;
    while let Some(at) = find_from(file, pos, &NODE) {
        pos = match at.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        if nodes.last().is_some_and(|prev| at < prev.end) {
            continue;
        }
        nodes.extend(walk_node(file, at, &reads));
        if reads.exhausted() {
            return CompactNodes {
                nodes,
                stopped: Some(at),
            };
        }
    }
    CompactNodes {
        nodes,
        stopped: None,
    }
}

fn walk_node(file: &[u8], at: usize, reads: &WorkBudget) -> Option<CompactNode> {
    let search = at.checked_add(NODE.len())?;
    let limit = at.checked_add(TOKEN_WINDOW)?.min(file.len());
    let window = file.get(search..limit)?;
    let counted = find_from(window, 0, &TOKEN);
    let count_first = find_from(window, 0, &COUNT_FIRST);
    let count_u8 = find_count_u8(window);
    let (token, form) = earliest_count_form(counted, count_first, count_u8)?;
    let token = token.checked_add(search)?;
    let mut cursor = token.checked_add(TOKEN.len())?;
    let n_floats = match form {
        CountForm::Counted => parse_count(file, &mut cursor)?,
        CountForm::CountFirst => {
            let value = usize::try_from(View::u32_le_at(
                file,
                token.checked_add(count_first::SCALAR_COUNT)?,
            )?)
            .ok()?;
            cursor = token.checked_add(count_first::LEN)?;
            value
        }
        CountForm::CountU8 => {
            let value = usize::from(*file.get(token.checked_add(count_u8::SCALAR_COUNT)?)?);
            cursor = token.checked_add(count_u8::LEN)?;
            value
        }
    };
    if n_floats == 0 || n_floats % 3 != 0 {
        return None;
    }
    let n_verts = n_floats / 3;
    if n_verts > MAX_VERTICES {
        return None;
    }
    let header_limit = cursor.checked_add(HEADER_WINDOW)?.min(file.len());
    let magic = find_from(file.get(cursor..header_limit)?, 0, &MAGIC)?.checked_add(cursor)?;
    let prefix = magic.checked_sub(8)?;
    let sag = View::f32_le_at(file, prefix.checked_add(mesh_prefix::SAG)?)?;
    let angle = View::f32_le_at(file, prefix.checked_add(mesh_prefix::ANGLE)?)?;
    if !sag.is_finite() || sag < 0.0 || !angle.is_finite() {
        return None;
    }
    let magic_at = prefix.checked_add(mesh_prefix::MAGIC)?;
    if file.get(magic_at..magic_at.checked_add(MAGIC.len())?)? != MAGIC {
        return None;
    }
    let kind = *file.get(prefix.checked_add(mesh_prefix::KIND)?)?;
    let body = prefix.checked_add(mesh_prefix::LEN)?;
    let mut end = body;
    let points = match kind {
        0x01 => raw_rows(file, &mut end, n_verts, reads)?,
        0x00 => {
            let scalars = |file: &[u8], at: &mut usize| {
                let stored = View::u32_le_at(file, *at)?;
                *at = at.checked_add(4)?;
                usize::try_from(stored).ok()
            };
            compressed_rows(file, &mut end, n_verts, scalars, reads)?
        }
        _ => return None,
    };
    let mut row_of = Vec::with_capacity(points.len());
    for slot in 0..points.len() {
        let repeats = kind == 0x00 && row_control(file, body, slot)? == REPEATED_ROW;
        let before = row_of.last().copied().filter(|_| repeats);
        row_of.push(before.unwrap_or(slot));
    }
    Some(CompactNode {
        at,
        end,
        sag,
        points,
        row_of,
        assumed: matches!(form, CountForm::CountU8),
    })
}

#[derive(Clone, Copy)]
enum CountForm {
    Counted,
    CountFirst,
    CountU8,
}

fn find_count_u8(window: &[u8]) -> Option<usize> {
    let mut pos = 0usize;
    while let Some(at) = find_from(window, pos, &COUNT_U8) {
        let count_at = at.checked_add(COUNT_U8.len())?;
        if window.get(count_at).is_some_and(|count| *count != 0xff) {
            return Some(at);
        }
        pos = at.checked_add(1)?;
    }
    None
}

fn earliest_count_form(
    counted: Option<usize>,
    count_first: Option<usize>,
    count_u8: Option<usize>,
) -> Option<(usize, CountForm)> {
    let mut best: Option<(usize, CountForm)> = None;
    for (at, form) in [
        (counted, CountForm::Counted),
        (count_first, CountForm::CountFirst),
        (count_u8, CountForm::CountU8),
    ] {
        let Some(at) = at else {
            continue;
        };
        if best.is_none_or(|(best_at, _)| at < best_at) {
            best = Some((at, form));
        }
    }
    best
}

#[derive(Debug, PartialEq, Eq)]
enum RecordDecode {
    Invalid,
    Short,
    Complete(Vec<[u32; 3]>),
}

fn emit_node(
    file: &[u8],
    node: &CompactNode,
    hi: usize,
    index: usize,
) -> Result<NodeEmit, cadmpeg_core::CodecError> {
    let width = if node.points.len() <= 255 { 1 } else { 2 };
    let events = collect_records(file, node.end, hi);
    let mut groups = Vec::new();
    let mut omitted = 0_u64;
    let mut form = node.assumed;
    let mut event_index = 0_usize;
    let mut record_ordinal = 0_usize;
    while let Some(&start) = events.get(event_index) {
        let start_next = event_index.checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("CATIA compact face event index overflow")
        })?;
        let mut decoded = None;
        for next in start_next..=events.len() {
            let mut rend = events.get(next).copied().unwrap_or(hi);
            if let Some(term) = terminator(file, start, rend) {
                rend = term;
            }
            match decode_record(file, start, rend, width, node) {
                RecordDecode::Invalid => break,
                RecordDecode::Short => {}
                RecordDecode::Complete(triangles) => {
                    if oriented(&triangles) {
                        decoded = Some((next, triangles));
                        break;
                    }
                }
            }
        }
        match decoded {
            Some((next, triangles)) => {
                if !triangles.is_empty() {
                    if file
                        .get(start)
                        .is_some_and(|byte| *byte == 0x51 || *byte == 0xb0)
                    {
                        form = true;
                    }
                    groups.push((record_ordinal, triangles));
                }
                record_ordinal = record_ordinal.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA compact face ordinal overflow")
                })?;
                event_index = next;
            }
            None => {
                omitted = omitted.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("CATIA omitted compact face count overflow")
                })?;
                event_index = start_next;
            }
        }
    }
    if groups.is_empty() {
        return Ok(NodeEmit::Unread { omitted });
    }
    let packets: Vec<_> = groups
        .iter()
        .map(|(ordinal, triangles)| MeshPacket {
            ordinal: *ordinal,
            face: None,
            triangles,
        })
        .collect();
    let id = format!("catia:compact:tessellation#{index}");
    let point = |row| coordinate(&node.points, row);
    let mesh = grouped_mesh(id, &packets, |_| Vec::new(), point, Some(node.sag));
    let Some(GroupedMesh { tessellation, .. }) = mesh else {
        return Ok(NodeEmit::Unread { omitted });
    };
    if omitted == 0 {
        Ok(NodeEmit::Mesh {
            tessellation,
            assumed: form,
        })
    } else {
        Ok(NodeEmit::Partial {
            tessellation,
            omitted,
            assumed: form,
        })
    }
}

fn collect_records(file: &[u8], start: usize, end: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let window = file.get(..end).unwrap_or(file);
    let mut pos = start;
    while let Some(mid) = find_from(window, pos, &COLOR_MARK_PREFIX) {
        pos = match mid.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        let Some(hit) = mid.checked_sub(1) else {
            continue;
        };
        if hit < start {
            continue;
        }
        let Some(color) = file.get(hit) else {
            continue;
        };
        if !color_header(file, hit, *color) {
            continue;
        }
        let Some(flag_at) = hit.checked_add(record_header::FLAG) else {
            continue;
        };
        let Some(flag) = file.get(flag_at) else {
            continue;
        };
        if *flag == 0x50 || *flag == 0x51 {
            found.push(hit);
        }
    }
    let colored = found.len();
    let mut pos = start;
    while let Some(tag) = find_from(window, pos, &FACE_TAG) {
        pos = match tag.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        let Some(bare) = tag.checked_sub(5) else {
            continue;
        };
        if bare < start || file.get(bare) != Some(&0x51) {
            continue;
        }
        let known = |headers: &[usize]| {
            tag.checked_sub(13)
                .is_some_and(|hit| headers.binary_search(&hit).is_ok())
        };
        if known(&found[..colored]) || known(&found[colored..]) {
            continue;
        }
        found.push(bare);
    }
    let mut pos = start;
    while pos < end {
        if file.get(pos) == Some(&0x51) && bare_untagged(file, pos, start) {
            found.push(pos);
        }
        pos = match pos.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn terminator(file: &[u8], start: usize, end: usize) -> Option<usize> {
    let window = file.get(..end)?;
    let mut pos = start.checked_add(9)?;
    while let Some(mid) = find_from(window, pos, &COLOR_MARK_PREFIX) {
        pos = mid.checked_add(1)?;
        let hit = mid.checked_sub(1)?;
        let color = *file.get(hit)?;
        if color_header(file, hit, color)
            && file.get(hit.checked_add(record_header::FLAG)?) == Some(&0x00)
        {
            return Some(hit);
        }
    }
    None
}

fn decode_record(
    file: &[u8],
    start: usize,
    rend: usize,
    width: usize,
    node: &CompactNode,
) -> RecordDecode {
    let Some((flag_at, color_record)) = (if file.get(start) == Some(&0x51) {
        Some((start, false))
    } else {
        start.checked_add(record_header::FLAG).map(|at| (at, true))
    }) else {
        return RecordDecode::Invalid;
    };
    let Some(&flag) = file.get(flag_at) else {
        return RecordDecode::Invalid;
    };
    let header = (|| -> Option<(usize, usize)> {
        if flag == 0x51 {
            let tag_at = flag_at.checked_add(5)?;
            if file.get(tag_at..tag_at.checked_add(4)?)? == FACE_TAG {
                Some((flag_at.checked_add(49)?, 8usize))
            } else if file.get(flag_at.checked_add(47)?..flag_at.checked_add(49)?)? == [0x00, 0x03]
            {
                Some((flag_at.checked_add(47)?, 8usize))
            } else {
                None
            }
        } else if flag == 0x50 && color_record {
            let extra = match View::u16_le_at(file, start.checked_add(13)?)? {
                NO_EXTRA => 0,
                extra if extra <= 256 => usize::from(extra),
                _ => return None,
            };
            Some((start.checked_add(55)?.checked_add(extra)?, 2usize))
        } else {
            None
        }
    })();
    let Some((kind_at, trailer)) = header else {
        return RecordDecode::Invalid;
    };
    let kind = if flag == 0x51 {
        [0x00, 0x03]
    } else {
        [0x00, 0x00]
    };
    let Some(mut pos) = kind_at
        .checked_add(2)
        .filter(|&end| file.get(kind_at..end) == Some(&kind[..]))
        .and_then(|_| kind_at.checked_add(5)?.checked_add(trailer))
    else {
        return RecordDecode::Invalid;
    };
    let Some(counts) = (|| -> Option<[usize; 3]> {
        Some([
            usize::from(*file.get(kind_at.checked_add(2)?)?),
            usize::from(*file.get(kind_at.checked_add(3)?)?),
            usize::from(*file.get(kind_at.checked_add(4)?)?),
        ])
    })() else {
        return RecordDecode::Invalid;
    };
    let [n_tris, n_strips, n_fans] = counts;
    if n_tris > MAX_PRIMITIVES || n_strips > MAX_PRIMITIVES || n_fans > MAX_PRIMITIVES {
        return RecordDecode::Invalid;
    }
    let mut triangles = Vec::new();
    for _ in 0..n_tris {
        let [a, b, c] = match (
            read_ref(file, &mut pos, width, rend, node),
            read_ref(file, &mut pos, width, rend, node),
            read_ref(file, &mut pos, width, rend, node),
        ) {
            (Ok(a), Ok(b), Ok(c)) => [a, b, c],
            (Err(status), _, _) | (_, Err(status), _) | (_, _, Err(status)) => return status,
        };
        if a != b && b != c && a != c {
            triangles.push([a, b, c]);
        }
    }
    for (count, fan) in [(n_strips, false), (n_fans, true)] {
        let mut lengths = Vec::new();
        for _ in 0..count {
            let Some(value) = read_width(file, &mut pos, width, rend) else {
                return if pos.checked_add(width).is_some_and(|end| end <= file.len()) {
                    RecordDecode::Short
                } else {
                    RecordDecode::Invalid
                };
            };
            let Ok(length) = usize::try_from(value) else {
                return RecordDecode::Invalid;
            };
            lengths.push(length);
        }
        for length in lengths {
            if !(3..=MAX_PRIMITIVES).contains(&length) {
                return RecordDecode::Invalid;
            }
            let mut refs = Vec::new();
            for _ in 0..length {
                match read_ref(file, &mut pos, width, rend, node) {
                    Ok(index) => refs.push(index),
                    Err(status) => return status,
                }
            }
            for (step, corners) in refs.windows(3).enumerate() {
                let [a, b, c] = match (fan, step % 2) {
                    (true, _) => [refs[0], corners[1], corners[2]],
                    (false, 0) => [corners[0], corners[1], corners[2]],
                    (false, _) => [corners[1], corners[0], corners[2]],
                };
                if a != b && b != c && a != c {
                    triangles.push([a, b, c]);
                }
            }
        }
    }
    let closed = pos == rend || pos.checked_add(1) == Some(rend);
    if closed {
        RecordDecode::Complete(triangles)
    } else {
        RecordDecode::Invalid
    }
}

fn read_ref(
    file: &[u8],
    pos: &mut usize,
    width: usize,
    rend: usize,
    node: &CompactNode,
) -> Result<u32, RecordDecode> {
    let Some(raw) = read_width(file, pos, width, rend) else {
        return Err(
            if pos.checked_add(width).is_some_and(|end| end <= file.len()) {
                RecordDecode::Short
            } else {
                RecordDecode::Invalid
            },
        );
    };
    let slot = usize::try_from(raw).map_err(|_| RecordDecode::Invalid)?;
    let row = *node.row_of.get(slot).ok_or(RecordDecode::Invalid)?;
    u32::try_from(row).map_err(|_| RecordDecode::Invalid)
}

fn read_width(file: &[u8], pos: &mut usize, width: usize, rend: usize) -> Option<u32> {
    if pos.checked_add(width)? > rend {
        return None;
    }
    let value = if width == 1 {
        u32::from(*file.get(*pos)?)
    } else {
        u32::from(View::u16_be_at(file, *pos)?)
    };
    *pos = pos.checked_add(width)?;
    Some(value)
}

fn mesh_agrees(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    surfaces: &ModelSurfaces<'_>,
    boxes: &[[f64; 6]],
    tessellation: &Tessellation,
    node: &CompactNode,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let sag = f64::from(node.sag);
    let vertices = mesh_points(tessellation);
    if vertices.is_empty() {
        return Ok(false);
    }
    if !ir.geometry.vertices.is_empty() && !boxes_agree(&vertices, boxes, sag) {
        return Ok(false);
    }
    if ir.geometry.surfaces.is_empty() {
        return Ok(true);
    }
    let mut last = None;
    for vertex in &vertices {
        let allowance = sag + vertex_rounding(*vertex);
        if !surfaces.hold(ctx, *vertex, allowance, &mut last)? {
            return Ok(surfaces
                .partial
                .as_ref()
                .is_some_and(|stored| holds_stored_vertices(stored, node)));
        }
    }
    Ok(true)
}

fn holds_stored_vertices(stored: &[Point3], node: &CompactNode) -> bool {
    let positions: Vec<Point3> = node
        .points
        .iter()
        .map(|&[x, y, z]| Point3::new(f64::from(x), f64::from(y), f64::from(z)))
        .collect();
    let index = MeshIndex::new(&positions);
    !stored.is_empty()
        && stored
            .iter()
            .all(|&point| !index.corner_sites(point).is_empty())
}

fn boxes_agree(vertices: &[Point3], stored: &[[f64; 6]], sag: f64) -> bool {
    point_box(vertices)
        .is_some_and(|mesh| stored.iter().any(|stored| box_holds(mesh, *stored, sag)))
}

fn color_header(file: &[u8], hit: usize, color: u8) -> bool {
    let Some(mark) = hit
        .checked_add(1)
        .and_then(|at| file.get(at..at.checked_add(COLOR_MARK.len())?))
    else {
        return false;
    };
    match color {
        0x20 | 0x30 => mark == COLOR_MARK,
        0xb0 => mark.starts_with(&[0x04, 0x04, 0xff]),
        _ => false,
    }
}

fn bare_untagged(file: &[u8], at: usize, start: usize) -> bool {
    if at < start || file.get(at) != Some(&0x51) {
        return false;
    }
    if let Some(header) = at.checked_sub(record_header::FLAG) {
        if header >= start {
            if let Some(color) = file.get(header).copied() {
                if color_header(file, header, color) {
                    return false;
                }
            }
        }
    }
    let Some(tag_at) = at.checked_add(5) else {
        return false;
    };
    let Some(tag_end) = tag_at.checked_add(4) else {
        return false;
    };
    if file.get(tag_at..tag_end) == Some(&FACE_TAG) {
        return false;
    }
    let Some(kind_at) = at.checked_add(47) else {
        return false;
    };
    let Some(kind_end) = kind_at.checked_add(2) else {
        return false;
    };
    file.get(kind_at..kind_end) == Some(&[0x00, 0x03][..])
}

struct BoundedCarrier {
    place: usize,
    bounds: [[f64; 2]; 3],
    prefix_high: f64,
}

struct ModelSurfaces<'a> {
    carriers: Vec<FaceCarrier<'a>>,
    unbounded: Vec<usize>,
    bounded: Vec<BoundedCarrier>,
    axis: usize,
    partial: Option<Vec<Point3>>,
}

type LastHeld = Option<(usize, Option<Point2>)>;

impl<'a> ModelSurfaces<'a> {
    fn new(
        ctx: &DecodeContext<'_>,
        ir: &'a CadIr,
        face_left_out: bool,
    ) -> Result<Self, cadmpeg_core::decode::ResourceLimit> {
        let topology = TopologyIndex::new(ir);
        let geometry = &ir.geometry;
        let mut carriers = Vec::new();
        let mut unresolved = BTreeSet::new();
        let face_surfaces = geometry
            .faces
            .iter()
            .map(|face| &face.surface)
            .collect::<BTreeSet<_>>();
        for surface in &geometry.surfaces {
            if !face_surfaces.is_empty() && !face_surfaces.contains(&surface.id) {
                continue;
            }
            let carrier = FaceCarrier::new(ctx, &topology, &surface.geometry)?;
            if !carrier.is_known() {
                unresolved.insert(&surface.id);
                continue;
            }
            let cost = match surface.geometry.solved() {
                Some(SolvedSurfaceGeometry::Nurbs(_)) => 1,
                Some(_) => 0,
                None => 2,
            };
            carriers.push((cost, carrier));
        }
        carriers.sort_by_key(|(cost, _)| *cost);
        let carriers: Vec<_> = carriers.into_iter().map(|(_, carrier)| carrier).collect();
        let mut unbounded = Vec::new();
        let mut bounded = Vec::new();
        for (place, carrier) in carriers.iter().enumerate() {
            if let Some((mut bounds, extra)) = carrier.bounds() {
                for [low, high] in &mut bounds {
                    let scale = low.abs().max(high.abs()).max(1.0);
                    let pad = extra + EPS_HULL_ROUNDING * scale;
                    *low -= pad;
                    *high += pad;
                }
                bounded.push(BoundedCarrier {
                    place,
                    bounds,
                    prefix_high: f64::NEG_INFINITY,
                });
            } else {
                unbounded.push(place);
            }
        }
        let axis = (0..3)
            .max_by(|&a, &b| {
                let spread = |ax: usize| {
                    let (lo, hi) = bounded.iter().fold(
                        (f64::INFINITY, f64::NEG_INFINITY),
                        |(lo, hi), item| {
                            let mid = 0.5 * (item.bounds[ax][0] + item.bounds[ax][1]);
                            (lo.min(mid), hi.max(mid))
                        },
                    );
                    hi - lo
                };
                spread(a).total_cmp(&spread(b))
            })
            .unwrap_or(0);
        bounded.sort_by(|a, b| a.bounds[axis][0].total_cmp(&b.bounds[axis][0]));
        let mut running = f64::NEG_INFINITY;
        for item in &mut bounded {
            running = running.max(item.bounds[axis][1]);
            item.prefix_high = running;
        }
        let unevaluated = |face: &Face| unresolved.contains(&face.surface);
        let partial = if face_left_out || geometry.faces.iter().any(unevaluated) {
            let vertices = geometry.vertices.iter();
            vertices
                .map(|vertex| topology.position(&vertex.id))
                .collect()
        } else {
            None
        };
        Ok(Self {
            carriers,
            unbounded,
            bounded,
            axis,
            partial,
        })
    }

    fn hold(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: f64,
        last: &mut LastHeld,
    ) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
        if let Some((place, parameters)) = last {
            if self.carriers[*place].holds_near(ctx, point, allowance, parameters)? {
                return Ok(true);
            }
        }
        let tried = last.map(|(place, _)| place);
        for &place in &self.unbounded {
            let mut parameters = None;
            if tried != Some(place)
                && self.carriers[place].holds_near(ctx, point, allowance, &mut parameters)?
            {
                *last = Some((place, parameters));
                return Ok(true);
            }
        }
        let coords = [point.x, point.y, point.z];
        let query_slack = |ax: usize| allowance + EPS_HULL_ROUNDING * coords[ax].abs().max(1.0);
        let axis_slack = query_slack(self.axis);
        let low_q = coords[self.axis] - axis_slack;
        let high_q = coords[self.axis] + axis_slack;
        let end = self
            .bounded
            .partition_point(|item| item.bounds[self.axis][0] <= high_q);
        for item in self.bounded[..end].iter().rev() {
            if item.prefix_high < low_q {
                break;
            }
            if tried == Some(item.place) {
                continue;
            }
            if !(0..3).all(|ax| {
                let slack = query_slack(ax);
                item.bounds[ax][0] <= coords[ax] + slack && item.bounds[ax][1] >= coords[ax] - slack
            }) {
                continue;
            }
            let mut parameters = None;
            if self.carriers[item.place].holds_near(ctx, point, allowance, &mut parameters)? {
                *last = Some((item.place, parameters));
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn find_from(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    let relative = memchr::memmem::find(haystack.get(start..)?, needle)?;
    start.checked_add(relative)
}

#[cfg(test)]
mod tests {
    use super::{attach, find_nodes, FACE_TAG, MAX_VERTEX_READS_PER_INPUT_BYTE};
    use crate::test_support::test_geometry::plane;
    use cadmpeg_ir::codec::DecodeBody;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::report::decode::DecodeTransfer;

    use crate::loss::CatiaLossCode;

    fn report() -> DecodeBody {
        DecodeBody::new(DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ))
    }

    fn attach_bytes(bytes: &[u8], ir: &mut CadIr, report: &mut DecodeBody) {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(bytes, &arena, &policy)
            .expect("synthetic compact mesh");
        attach(&ctx, bytes, ir, report).expect("compact attach");
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn prefix(n_floats: u8, kind: u8) -> Vec<u8> {
        prefix_with_sag(n_floats, kind, 0.2)
    }

    fn prefix_with_head(head: &[u8], sag: f32, kind: u8) -> Vec<u8> {
        let mut bytes = head.to_vec();
        bytes.extend_from_slice(&sag.to_le_bytes());
        bytes.extend_from_slice(&std::f32::consts::FRAC_PI_4.to_le_bytes());
        bytes.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, kind]);
        bytes
    }

    fn prefix_with_sag(n_floats: u8, kind: u8, sag: f32) -> Vec<u8> {
        prefix_with_head(
            &[0x04, 0x04, 0xfd, 0xff, 0xff, 0xff, 0x02, 0x00, n_floats],
            sag,
            kind,
        )
    }

    fn plane_z(z: f64) -> cadmpeg_ir::geometry::Surface {
        cadmpeg_ir::geometry::Surface::new(
            cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface id"),
            plane(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, z),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
            ),
        )
    }

    fn prefix_count_first(n_floats: u32, kind: u8) -> Vec<u8> {
        let mut head = vec![0x04, 0x04, 0xfd, 0xff, 0xff, 0xff, 0x00, 0xff];
        head.extend_from_slice(&n_floats.to_le_bytes());
        prefix_with_head(&head, 0.2, kind)
    }

    fn face_51(indices: [u8; 3]) -> Vec<u8> {
        let mut bytes = vec![0x30, 0x04, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x51];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0x02, 0x00, 0x33, 0x32]);
        bytes.extend_from_slice(&[0; 40]);
        bytes.extend_from_slice(&[0x00, 0x03, 0x01, 0x00, 0x00]);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&indices);
        bytes.push(0x00);
        bytes
    }

    fn full_triangle() -> Vec<u8> {
        let mut bytes = prefix(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51([0, 1, 2]));
        bytes
    }

    #[test]
    fn a_full_compact_node_emits_its_triangle() {
        let bytes = full_triangle();
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
        assert_eq!(
            ir.model.tessellations[0]
                .chordal_deflection()
                .map(cadmpeg_ir::scalar::NonNegativeReal::get),
            Some(f64::from(0.2f32))
        );
    }

    fn empty_closed_face() -> Vec<u8> {
        let mut bytes = vec![0x30, 0x04, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x51];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0x02, 0x00, 0x33, 0x32]);
        bytes.extend_from_slice(&[0; 40]);
        bytes.extend_from_slice(&[0x00, 0x03, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(0x00);
        bytes
    }

    fn no_unread_face(report: &DecodeBody) -> bool {
        report
            .losses
            .iter()
            .all(|loss| loss.code != CatiaLossCode::GeometryDisplayMeshCompactFaceUnread.kind())
    }

    #[test]
    fn an_empty_closed_face_record_is_not_unread() {
        let mut bytes = full_triangle();
        bytes.extend(empty_closed_face());
        let mut ir = CadIr::empty();
        let mut closed = report();
        attach_bytes(&bytes, &mut ir, &mut closed);
        assert!(no_unread_face(&closed), "{:?}", closed.losses);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);

        let mut repeated = full_triangle();
        repeated.extend(face_51([0, 0, 0]));
        let mut ir = CadIr::empty();
        let mut repeated_report = report();
        attach_bytes(&repeated, &mut ir, &mut repeated_report);
        assert!(
            no_unread_face(&repeated_report),
            "{:?}",
            repeated_report.losses
        );
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn a_width_two_index_lane_is_not_a_second_face_record() {
        let mut bytes = prefix_count_first(256 * 3, 0x01);
        bytes.extend(vec![0u8; 256 * 3 * 4]);
        let mut face = vec![0x30, 0x04, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x51];
        face.extend_from_slice(&1u32.to_le_bytes());
        face.extend_from_slice(&[0x02, 0x00, 0x33, 0x32]);
        face.extend_from_slice(&[0; 40]);
        face.extend_from_slice(&[0x00, 0x03, 0x01, 0x01, 0x00]);
        face.extend_from_slice(&[0; 8]);
        let push = |face: &mut Vec<u8>, value: u16| face.extend_from_slice(&value.to_be_bytes());
        push(&mut face, 0);
        push(&mut face, 1);
        push(&mut face, 2);
        push(&mut face, 60);
        for index in 0..60u16 {
            let value = match index {
                0 => 0x0051,
                24 => 0x0003,
                _ => 1,
            };
            push(&mut face, value);
        }
        let low = face
            .iter()
            .enumerate()
            .find(|(index, byte)| *index > 70 && **byte == 0x51)
            .map(|(index, _)| index)
            .expect("the strip holds index 0x0051");
        assert_eq!(&face[low + 47..low + 49], &[0x00, 0x03]);
        bytes.extend(face);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(no_unread_face(&report), "{:?}", report.losses);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn decode_record_reports_invalid_for_out_of_range_slot_and_unclosed_trailing_bytes() {
        let node = super::CompactNode {
            at: 0,
            points: vec![[0.0; 3]; 3],
            row_of: vec![0, 1, 2],
            end: 0,
            sag: 0.0,
            assumed: false,
        };
        let bad_slot = face_51([0, 1, 9]);
        assert_eq!(
            super::decode_record(&bad_slot, 0, bad_slot.len(), 1, &node),
            super::RecordDecode::Invalid
        );
        let mut trailing = face_51([0, 1, 2]);
        trailing.extend_from_slice(&[0xaa, 0xbb]);
        assert_eq!(
            super::decode_record(&trailing, 0, trailing.len(), 1, &node),
            super::RecordDecode::Invalid
        );
    }

    #[test]
    fn decode_record_reports_short_only_when_record_runs_past_rend() {
        let node = super::CompactNode {
            at: 0,
            points: vec![[0.0; 3]; 3],
            row_of: vec![0, 1, 2],
            end: 0,
            sag: 0.0,
            assumed: false,
        };
        let record = face_51([0, 1, 2]);
        assert_eq!(
            super::decode_record(&record, 0, record.len() - 2, 1, &node),
            super::RecordDecode::Short
        );
        assert_eq!(
            super::decode_record(&record, 0, record.len(), 1, &node),
            super::RecordDecode::Complete(vec![[0, 1, 2]])
        );
    }

    #[test]
    fn emit_node_uses_face_record_ordinal_after_skipped_false_start() {
        let mut bytes = prefix_count_first(256 * 3, 0x01);
        bytes.extend(vec![0u8; 256 * 3 * 4]);
        let mut first = vec![0x30, 0x04, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x51];
        first.extend_from_slice(&1u32.to_le_bytes());
        first.extend_from_slice(&[0x02, 0x00, 0x33, 0x32]);
        first.extend_from_slice(&[0; 40]);
        first.extend_from_slice(&[0x00, 0x03, 0x01, 0x01, 0x00]);
        first.extend_from_slice(&[0; 8]);
        let push = |out: &mut Vec<u8>, value: u16| out.extend_from_slice(&value.to_be_bytes());
        push(&mut first, 0);
        push(&mut first, 1);
        push(&mut first, 2);
        push(&mut first, 60);
        for index in 0..60u16 {
            let value = match index {
                0 => 0x0051,
                24 => 0x0003,
                _ => 1,
            };
            push(&mut first, value);
        }
        bytes.extend(first);
        let mut second = vec![0x30, 0x04, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x51];
        second.extend_from_slice(&2u32.to_le_bytes());
        second.extend_from_slice(&[0x02, 0x00, 0x33, 0x32]);
        second.extend_from_slice(&[0; 40]);
        second.extend_from_slice(&[0x00, 0x03, 0x01, 0x00, 0x00]);
        second.extend_from_slice(&[0; 8]);
        push(&mut second, 3);
        push(&mut second, 4);
        push(&mut second, 5);
        bytes.extend(second);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(no_unread_face(&report), "{:?}", report.losses);
        assert_eq!(ir.model.tessellations.len(), 1);
        let names = ir.model.tessellations[0]
            .triangle_groups()
            .iter()
            .map(|group| group.source_id.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(names, vec![Some("0"), Some("1")]);
    }

    #[test]
    fn model_surfaces_bounds_index_prunes_disjoint_nurbs_and_offset_surfaces() {
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
        use cadmpeg_ir::geometry::{
            ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FiniteReal;

        let mut ir = CadIr::empty();
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let patch = |x0: f64| {
            let row = |x: f64| vec![Point3::new(x, -5.0, 0.0), Point3::new(x, 5.0, 0.0)];
            NurbsSurface::new(
                axis(),
                axis(),
                NurbsPoleGrid::Polynomial {
                    rows: vec![row(x0), row(x0 + 10.0)],
                },
                false,
            )
            .expect("nurbs patch")
        };
        for (index, x0) in [(0, 0.0), (1, 100.0), (2, 200.0)] {
            ir.geometry.surfaces.push(Surface::new(
                SurfaceId::mint(format!("catia:test:nurbs#{index}")).expect("surface id"),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(patch(x0))),
            ));
        }
        let support = SurfaceId::mint("catia:test:nurbs#support").expect("support id");
        ir.geometry.surfaces.push(Surface::new(
            support.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(patch(300.0))),
        ));
        let offset_id = SurfaceId::mint("catia:test:offset#0").expect("offset id");
        ir.geometry.surfaces.push(Surface::new(
            offset_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        ir.geometry
            .add_procedural_surface(
                &offset_id,
                ProceduralSurface::new(
                    ProceduralSurfaceId::mint("catia:test:offset#proc").expect("proc id"),
                    ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                        support,
                        FiniteReal::new(2.0).expect("offset"),
                    )),
                    None,
                ),
            )
            .expect("attach offset");
        crate::test_support::with_service_context(|ctx| {
            let surfaces = super::ModelSurfaces::new(ctx, &ir, false).expect("model surfaces");
            assert!(surfaces.unbounded.is_empty());
            assert_eq!(surfaces.bounded.len(), 5);
            let mut last = None;
            assert!(surfaces
                .hold(ctx, Point3::new(205.0, 0.0, 0.0), 1e-4, &mut last)
                .expect("hold nurbs"));
            assert!(surfaces
                .hold(ctx, Point3::new(305.0, 0.0, 2.0), 1e-4, &mut last)
                .expect("hold offset"));
            assert!(!surfaces
                .hold(ctx, Point3::new(50.0, 0.0, 0.0), 1e-4, &mut last)
                .expect("gap 50"));
            assert!(!surfaces
                .hold(ctx, Point3::new(150.0, 0.0, 0.0), 1e-4, &mut last)
                .expect("gap 150"));
            assert!(!surfaces
                .hold(ctx, Point3::new(500.0, 0.0, 0.0), 1e-4, &mut last)
                .expect("gap 500"));
        });
    }

    #[test]
    fn a_face_record_stores_fan_lengths_after_its_strip_indices() {
        const CORNERS: [f32; 11] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        let mut bytes = prefix(33, 0x01);
        for x in CORNERS {
            bytes.extend_from_slice(&f32s(&[x, x * x, 0.0]));
        }
        bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xff, 0xff, 0x00, 0x80, 0x50]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0xff, 0xff]);
        bytes.extend_from_slice(&[0; 40]);
        bytes.extend_from_slice(&[0x00, 0x00, 1, 1, 1, 0x01, 0x00]);
        bytes.extend_from_slice(&[0, 1, 2]);
        bytes.extend_from_slice(&[4, 3, 4, 5, 6]);
        bytes.extend_from_slice(&[4, 7, 8, 9, 10]);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(
            ir.model.tessellations[0].triangles(),
            vec![[0, 1, 2], [3, 4, 5], [5, 4, 6], [7, 8, 9], [7, 9, 10]]
        );
    }

    #[test]
    fn an_lcp_keep_slot_reuses_the_previous_write() {
        let mut bytes = prefix(12, 0x00);
        bytes.push(0x10);
        bytes.extend_from_slice(&9u32.to_le_bytes());
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51([0, 1, 3]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
        assert_eq!(ir.model.tessellations[0].vertices().len(), 3);
    }

    #[test]
    fn stored_positions_need_no_triangle_and_hold_the_origin_of_a_leading_keep_slot() {
        let mut bytes = prefix(12, 0x00);
        bytes.push(0x01);
        bytes.extend_from_slice(&9u32.to_le_bytes());
        bytes.extend_from_slice(&f32s(&[5.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        let positions: Vec<_> = super::stored_positions(&bytes)
            .into_iter()
            .map(|mesh| {
                mesh.into_iter()
                    .map(cadmpeg_ir::scalar::FinitePoint3::get)
                    .collect::<Vec<_>>()
            })
            .collect();
        let expected = [[0.0, 0.0], [5.0, 0.0], [10.0, 0.0], [0.0, 10.0]]
            .map(|[x, y]| cadmpeg_ir::math::Point3::new(x, y, 0.0));
        assert_eq!(positions, vec![expected.to_vec()]);
    }

    #[test]
    fn an_existing_display_mesh_blocks_a_second_compact_mesh() {
        let bytes = full_triangle();
        let mut ir = CadIr::empty();
        let mut first = report();
        attach_bytes(&bytes, &mut ir, &mut first);
        assert_eq!(ir.model.tessellations.len(), 1);
        let mut second = report();
        attach_bytes(&bytes, &mut ir, &mut second);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(second.losses.is_empty());
    }

    #[test]
    fn an_unclosed_record_charges_a_loss_and_emits_no_mesh() {
        let mut bytes = full_triangle();
        bytes.truncate(bytes.len() - 2);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactUnreadable.kind()
        }));
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactFaceUnread.kind()
        }));
    }

    #[test]
    fn a_count_u8_header_emits_the_same_triangle() {
        let mut bytes = prefix_with_head(&[0x04, 0x04, 0xfd, 0xff, 0xff, 0xff, 0x00, 9], 0.2, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51([0, 1, 2]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactFormAssumed.kind()
        }));
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn a_bare_face_record_is_omitted_and_charged() {
        let mut bytes = full_triangle();
        bytes.extend_from_slice(&[0x51, 0x00, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&FACE_TAG);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactFaceUnread.kind()
        }));
    }

    #[test]
    fn a_mesh_that_shows_a_left_out_face_holds_the_stored_vertices() {
        use cadmpeg_ir::math::Point3;
        let mut bytes = prefix(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 5.0]));
        bytes.extend_from_slice(&face_51([0, 1, 2]));
        let on_mesh = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let off_mesh = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]];
        for (left_out, stored, meshes) in
            [(true, on_mesh, 1), (true, off_mesh, 0), (false, on_mesh, 0)]
        {
            let mut ir = CadIr::empty();
            ir.geometry.surfaces.push(plane_z(0.0));
            for (index, [x, y, z]) in stored.into_iter().enumerate() {
                let point = cadmpeg_ir::ids::PointId::mint(format!("catia:test:point#{index}"))
                    .expect("point id");
                ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
                    point.clone(),
                    cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, z)).expect("finite"),
                    None,
                ));
                ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex::new(
                    cadmpeg_ir::ids::VertexId::mint(format!("catia:test:vertex#{index}"))
                        .expect("vertex id"),
                    point,
                ));
            }
            let mut report = report();
            if left_out {
                report
                    .losses
                    .push(CatiaLossCode::TopologyE5FaceUnread.note("one face"));
            }
            attach_bytes(&bytes, &mut ir, &mut report);
            assert_eq!(ir.model.tessellations.len(), meshes);
        }
    }

    #[test]
    fn a_leading_keep_slot_is_a_vertex_of_the_mesh_at_the_origin() {
        use cadmpeg_ir::math::Point3;
        let mut bytes = prefix(9, 0x00);
        bytes.push(0x01);
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(&f32s(&[10.0, 0.0, 0.0, 0.0, 10.0, 5.0]));
        bytes.extend_from_slice(&face_51([0, 1, 2]));
        let [node] = &super::find_nodes(&bytes).nodes[..] else {
            panic!("one node");
        };
        let at = |x: f64| Point3::new(x, 0.0, 0.0);
        assert!(super::holds_stored_vertices(&[at(0.0), at(10.0)], node));
        assert!(!super::holds_stored_vertices(&[at(0.0), at(5.0)], node));
    }

    #[test]
    fn a_mesh_just_outside_the_binary32_rounding_slack_is_omitted() {
        let ulp = f32::EPSILON * 8.0;
        let mut inside = prefix_with_sag(9, 0x01, 0.0);
        inside.extend_from_slice(&f32s(&[
            0.0,
            0.0,
            0.0,
            10.0,
            0.0,
            0.0,
            0.0,
            10.0,
            0.5 * ulp,
        ]));
        inside.extend_from_slice(&face_51([0, 1, 2]));
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(plane_z(0.0));
        let mut inside_report = report();
        attach_bytes(&inside, &mut ir, &mut inside_report);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(inside_report.losses.is_empty());

        let mut outside = prefix_with_sag(9, 0x01, 0.0);
        outside.extend_from_slice(&f32s(&[
            0.0,
            0.0,
            0.0,
            10.0,
            0.0,
            0.0,
            0.0,
            10.0,
            2.0 * ulp,
        ]));
        outside.extend_from_slice(&face_51([0, 1, 2]));
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(plane_z(0.0));
        let mut outside_report = report();
        attach_bytes(&outside, &mut ir, &mut outside_report);
        assert!(ir.model.tessellations.is_empty());
        assert!(outside_report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactUnreadable.kind()
        }));
    }

    #[test]
    fn a_mesh_on_a_swept_surface_is_emitted_and_a_mesh_off_it_is_omitted() {
        use crate::test_support::test_swept::{swept_segment, Sweep};
        use cadmpeg_ir::math::{Point3, Vector3};

        for sweep in [
            Sweep::Along(Vector3::new(0.0, 1.0, 0.0)),
            Sweep::About(Point3::new(0.0, 0.0, 0.0)),
        ] {
            for (height, emitted) in [(0.0, 1), (100.0, 0)] {
                let mut ir = CadIr::empty();
                let profile = [
                    Point3::new(0.0, 0.0, height),
                    Point3::new(10.0, 0.0, height),
                ];
                let geometry = swept_segment(&mut ir, profile, sweep);
                ir.geometry
                    .surfaces
                    .push(cadmpeg_ir::geometry::Surface::new(
                        cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0")
                            .expect("surface id"),
                        geometry,
                    ));
                let mut report = report();
                attach_bytes(&full_triangle(), &mut ir, &mut report);
                assert_eq!(ir.model.tessellations.len(), emitted);
                assert_eq!(report.losses.is_empty(), emitted == 1);
            }
        }
    }

    #[test]
    fn a_mesh_with_only_unmeasurable_surfaces_is_omitted() {
        let bytes = full_triangle();
        let mut ir = CadIr::empty();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface id"),
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { record: None },
                ),
            ));
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactUnreadable.kind()
        }));
    }

    #[test]
    fn stored_vertices_admit_a_mesh_of_a_face_without_a_surface() {
        use crate::test_support::test_sheet::add_sheet;

        for (corner, emitted) in [([10.0, 0.0, 0.0], 1), ([9.0, 0.5, 0.0], 0)] {
            let mut ir = CadIr::empty();
            add_sheet(&mut ir, "face", 0.0);
            let positions = [[0.0, 0.0, 0.0], corner, [0.0, 10.0, 0.0]];
            for (point, [x, y, z]) in ir
                .geometry
                .points
                .iter_mut()
                .zip(positions.into_iter().cycle())
            {
                let position = cadmpeg_ir::math::Point3::new(x, y, z);
                *point = cadmpeg_ir::topology::Point::new(
                    point.id.clone(),
                    cadmpeg_ir::scalar::FinitePoint3::new(position).expect("finite"),
                    None,
                );
            }
            for surface in &mut ir.geometry.surfaces {
                surface.geometry = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { record: None },
                );
            }
            attach_bytes(&full_triangle(), &mut ir, &mut report());
            assert_eq!(ir.model.tessellations.len(), emitted);
        }
    }

    #[test]
    fn markers_that_claim_one_block_again_end_the_search() {
        let mut marker = prefix_count_first(9000, 0x01);
        // These zeros keep the reals that cross a marker finite, so that each
        // marker claims all of the bytes up to the filler.
        marker.splice(4..4, [0; 4]);
        marker.extend([0; 3]);
        let claims = |markers: usize| {
            let mut bytes = marker.repeat(markers);
            bytes.resize(bytes.len() + 36_000, 0xff);
            bytes
        };
        assert_eq!(find_nodes(&claims(300)).stopped, None);

        let many = claims(1000);
        let found = find_nodes(&many);
        assert!(found.nodes.is_empty());
        let limit = many.len() * MAX_VERTEX_READS_PER_INPUT_BYTE;
        let mut read = 0;
        let last = (0..1000)
            .find(|at| {
                read += (1000 - at) * marker.len() / 12;
                read > limit
            })
            .expect("the claims exceed the limit");
        let stopped = found.stopped.expect("the search stops") / marker.len();
        assert!(stopped.abs_diff(last) <= 1, "{stopped} {last}");
        let mut report = report();
        attach_bytes(&many, &mut CadIr::empty(), &mut report);
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == CatiaLossCode::GeometryDisplayMeshCompactUnreadable.kind()));
    }
}
