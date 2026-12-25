// SPDX-License-Identifier: Apache-2.0
//! Display tessellation from a compact face-mesh node.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{bounded_len, DecodeContext, View, WorkBudget};
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::pole_box::PoleBox;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::tessellation::{
    Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::units::FinitePoint3;

use crate::display_mesh::TopologyIndex;
use crate::face_carrier::FaceCarrier;
use crate::layout::{
    compact_face_count_first_header as count_first, compact_face_count_u8_header as count_u8,
    compact_face_mesh_prefix as mesh_prefix, compact_face_record_header as record_header,
};
use crate::loss::CatiaLossCode;
use crate::surface_distance::{box_holds, on_surface, point_box, vertex_rounding};
use crate::surfacic_mesh::{MeshIndex, INCIDENCE_MM, INDEX_CELL_MM};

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
/// Vertices that the markers of a file can claim for each of its bytes. A slot
/// table stores four vertices in a byte.
// resource-cap: MAX_VERTEX_READS_PER_INPUT_BYTE = 4
const MAX_VERTEX_READS_PER_INPUT_BYTE: usize = 8;
const TOKEN_WINDOW: usize = 64;
const HEADER_WINDOW: usize = 48;
/// The length of a `50` record without an extra block.
const NO_EXTRA: u16 = 0xffff;

/// Emit compact face meshes that the indexed visualization table did not cover.
///
/// A part that already holds a display tessellation keeps that mesh. Each
/// admitted compact node then emits one unresolved tessellation.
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
    // A result without a body has a display mesh that no transferred surface
    // holds. A mesh also shows the faces that a result leaves out.
    let unread_result = charged(CatiaLossCode::TopologyE5ResultUnread);
    let surfaces = ModelSurfaces::new(ctx, ir, charged(CatiaLossCode::TopologyE5FaceUnread))?;
    let mut tessellations = Vec::new();
    let mut omitted = 0u64;
    let mut unread = 0u64;
    let mut assumed = 0u64;
    for (index, node) in nodes.iter().enumerate() {
        let hi = nodes.get(index + 1).map_or(file.len(), |next| next.at);
        match emit_node(file, node, hi, index) {
            NodeEmit::Mesh {
                tessellation,
                assumed: form,
            } => {
                if unread_result || mesh_agrees(ctx, ir, &surfaces, &boxes, &tessellation, node)? {
                    if form {
                        assumed = assumed.checked_add(1).unwrap_or(assumed);
                    }
                    tessellations.push(tessellation);
                } else {
                    unread = unread.checked_add(1).unwrap_or(unread);
                }
            }
            NodeEmit::Partial {
                tessellation,
                omitted: skipped,
                assumed: form,
            } => {
                omitted = omitted.checked_add(skipped).unwrap_or(omitted);
                if unread_result || mesh_agrees(ctx, ir, &surfaces, &boxes, &tessellation, node)? {
                    if form {
                        assumed = assumed.checked_add(1).unwrap_or(assumed);
                    }
                    tessellations.push(tessellation);
                } else {
                    unread = unread.checked_add(1).unwrap_or(unread);
                }
            }
            NodeEmit::Unread { omitted: skipped } => {
                omitted = omitted.checked_add(skipped).unwrap_or(omitted);
                unread = unread.checked_add(1).unwrap_or(unread);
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

/// The vertex positions of each compact face mesh of a file. The coordinate
/// block of a mesh reads without its triangle records. A slot before the first
/// written row is the origin.
pub(crate) fn stored_positions(file: &[u8]) -> Vec<Vec<FinitePoint3>> {
    find_nodes(file)
        .nodes
        .iter()
        .filter_map(|node| {
            let origin = node.rank_of.contains(&None).then_some([0.0; 3]);
            node.points
                .iter()
                .chain(origin.as_ref())
                .map(|&[x, y, z]| {
                    FinitePoint3::new(Point3::new(f64::from(x), f64::from(y), f64::from(z)))
                })
                .collect()
        })
        .collect()
}

struct CompactNode {
    at: usize,
    end: usize,
    n_verts: usize,
    sag: f32,
    points: Vec<[f32; 3]>,
    rank_of: Vec<Option<usize>>,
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
    /// The marker at which the claimed vertices pass their limit.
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
        CountForm::Counted => read_count(file, &mut cursor)?,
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
    let (points, rank_of, end) = match kind {
        0x01 => read_full(file, body, n_verts, reads)?,
        0x00 => read_lcp(file, body, n_verts, reads)?,
        _ => return None,
    };
    Some(CompactNode {
        at,
        end,
        n_verts,
        sag,
        points,
        rank_of,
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

type CoordBlock = (Vec<[f32; 3]>, Vec<Option<usize>>, usize);

fn read_full(file: &[u8], body: usize, n_verts: usize, reads: &WorkBudget) -> Option<CoordBlock> {
    bounded_len(
        u64::try_from(n_verts).ok()?,
        12,
        file.len().checked_sub(body)?,
    )?;
    reads.charge_by(n_verts).then_some(())?;
    let mut points = Vec::new();
    let mut rank_of = Vec::new();
    for index in 0..n_verts {
        let at = body.checked_add(index.checked_mul(12)?)?;
        points.push(read_xyz(file, at)?);
        rank_of.push(Some(index));
    }
    let end = body.checked_add(n_verts.checked_mul(12)?)?;
    Some((points, rank_of, end))
}

fn read_lcp(file: &[u8], body: usize, n_verts: usize, reads: &WorkBudget) -> Option<CoordBlock> {
    let table_len = n_verts.checked_add(3)? / 4;
    let write_at = body.checked_add(table_len)?;
    let write_count = usize::try_from(View::u32_le_at(file, write_at)?).ok()?;
    let scalars = write_at.checked_add(4)?;
    bounded_len(
        u64::try_from(write_count).ok()?,
        4,
        file.len().checked_sub(scalars)?,
    )?;
    reads.charge_by(n_verts).then_some(())?;
    let mut slots = Vec::new();
    for index in 0..table_len {
        let byte = *file.get(body.checked_add(index)?)?;
        for shift in [0u8, 2, 4, 6] {
            slots.push((byte >> shift) & 3);
        }
    }
    slots.truncate(n_verts);
    let mut expect = 0usize;
    for code in &slots {
        expect = expect.checked_add(slot_words(*code))?;
    }
    if expect != write_count {
        return None;
    }
    let mut previous = [0.0f32; 3];
    let mut used = 0usize;
    let mut points = Vec::new();
    let mut rank_of = Vec::new();
    let mut last_written = None;
    for code in slots {
        let words = slot_words(code);
        if words == 0 {
            rank_of.push(last_written);
            continue;
        }
        let mut point = previous;
        let start = match code {
            2 => 2usize,
            3 => 1,
            _ => 0,
        };
        for offset in 0..words {
            let at = scalars.checked_add(used.checked_mul(4)?)?;
            let value = View::f32_le_at(file, at)?;
            if !value.is_finite() {
                return None;
            }
            point[start.checked_add(offset)?] = value;
            used = used.checked_add(1)?;
        }
        previous = point;
        last_written = Some(points.len());
        rank_of.push(last_written);
        points.push(point);
    }
    if used != write_count {
        return None;
    }
    let end = scalars.checked_add(write_count.checked_mul(4)?)?;
    Some((points, rank_of, end))
}

const fn slot_words(code: u8) -> usize {
    match code {
        0 => 3,
        1 => 0,
        2 => 1,
        3 => 2,
        _ => 0,
    }
}

fn emit_node(file: &[u8], node: &CompactNode, hi: usize, index: usize) -> NodeEmit {
    let width = if node.n_verts <= 255 { 1 } else { 2 };
    let events = collect_records(file, node.end, hi);
    let mut groups = Vec::new();
    let mut omitted = 0u64;
    let mut form = node.assumed;
    for (event_index, start) in events.iter().copied().enumerate() {
        let mut rend = events.get(event_index + 1).copied().unwrap_or(hi);
        if let Some(term) = terminator(file, start, rend) {
            rend = term;
        }
        match decode_record(file, start, rend, width, node) {
            Some(triangles) if oriented(&triangles) && !triangles.is_empty() => {
                if file
                    .get(start)
                    .is_some_and(|byte| *byte == 0x51 || *byte == 0xb0)
                {
                    form = true;
                }
                groups.push(triangles);
            }
            _ => omitted = omitted.checked_add(1).unwrap_or(omitted),
        }
    }
    if groups.is_empty() {
        return NodeEmit::Unread { omitted };
    }
    let Some(tessellation) = tessellation_from_groups(node, index, &groups) else {
        return NodeEmit::Unread { omitted };
    };
    if omitted == 0 {
        NodeEmit::Mesh {
            tessellation,
            assumed: form,
        }
    } else {
        NodeEmit::Partial {
            tessellation,
            omitted,
            assumed: form,
        }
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
    // The headers of each form are in increasing order.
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
) -> Option<Vec<[u32; 3]>> {
    let (flag_at, color_record) = if file.get(start) == Some(&0x51) {
        (start, false)
    } else {
        (start.checked_add(record_header::FLAG)?, true)
    };
    let flag = *file.get(flag_at)?;
    let (kind_at, trailer) = if flag == 0x51 {
        let tag_at = flag_at.checked_add(5)?;
        if file.get(tag_at..tag_at.checked_add(4)?)? == FACE_TAG {
            (flag_at.checked_add(49)?, 8usize)
        } else if file.get(flag_at.checked_add(47)?..flag_at.checked_add(49)?)? == [0x00, 0x03] {
            (flag_at.checked_add(47)?, 8usize)
        } else {
            return None;
        }
    } else if flag == 0x50 {
        if !color_record {
            return None;
        }
        let extra = match View::u16_le_at(file, start.checked_add(13)?)? {
            NO_EXTRA => 0,
            extra if extra <= 256 => usize::from(extra),
            _ => return None,
        };
        (start.checked_add(55)?.checked_add(extra)?, 2usize)
    } else {
        return None;
    };
    let kind = if flag == 0x51 {
        [0x00, 0x03]
    } else {
        [0x00, 0x00]
    };
    if file.get(kind_at..kind_at.checked_add(2)?)? != kind {
        return None;
    }
    let n_tris = usize::from(*file.get(kind_at.checked_add(2)?)?);
    let n_strips = usize::from(*file.get(kind_at.checked_add(3)?)?);
    let n_fans = usize::from(*file.get(kind_at.checked_add(4)?)?);
    if n_tris > MAX_PRIMITIVES || n_strips > MAX_PRIMITIVES || n_fans > MAX_PRIMITIVES {
        return None;
    }
    let mut pos = kind_at.checked_add(5)?.checked_add(trailer)?;
    let mut triangles = Vec::new();
    for _ in 0..n_tris {
        let a = read_ref(file, &mut pos, width, rend, node)?;
        let b = read_ref(file, &mut pos, width, rend, node)?;
        let c = read_ref(file, &mut pos, width, rend, node)?;
        if a != b && b != c && a != c {
            triangles.push([a, b, c]);
        }
    }
    for (count, fan) in [(n_strips, false), (n_fans, true)] {
        let mut lengths = Vec::new();
        for _ in 0..count {
            lengths.push(usize::try_from(read_width(file, &mut pos, width, rend)?).ok()?);
        }
        for length in lengths {
            if !(3..=MAX_PRIMITIVES).contains(&length) {
                return None;
            }
            let mut refs = Vec::new();
            for _ in 0..length {
                refs.push(read_ref(file, &mut pos, width, rend, node)?);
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
    let closed = pos == rend || pos.checked_add(1)? == rend;
    closed.then_some(triangles)
}

fn read_ref(
    file: &[u8],
    pos: &mut usize,
    width: usize,
    rend: usize,
    node: &CompactNode,
) -> Option<u32> {
    let slot = usize::try_from(read_width(file, pos, width, rend)?).ok()?;
    resolve(node, slot)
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

fn resolve(node: &CompactNode, slot: usize) -> Option<u32> {
    if slot >= node.n_verts {
        return None;
    }
    if let Some(rank) = node.rank_of.get(slot).copied().flatten() {
        return u32::try_from(rank).ok();
    }
    u32::try_from(node.points.len()).ok()
}

fn oriented(triangles: &[[u32; 3]]) -> bool {
    let mut directed = BTreeMap::<(u32, u32), u32>::new();
    for [a, b, c] in triangles {
        for edge in [(*a, *b), (*b, *c), (*c, *a)] {
            let count = directed.entry(edge).or_insert(0);
            *count = match count.checked_add(1) {
                Some(next) => next,
                None => return false,
            };
            if *count > 1 {
                return false;
            }
        }
    }
    true
}

fn tessellation_from_groups(
    node: &CompactNode,
    index: usize,
    groups: &[Vec<[u32; 3]>],
) -> Option<Tessellation> {
    let mut used = BTreeSet::new();
    for group in groups {
        for triangle in group {
            used.extend(triangle.iter().copied());
        }
    }
    let mut points = node.points.clone();
    let origin_rank = u32::try_from(points.len()).ok()?;
    if used.contains(&origin_rank) {
        points.push([0.0, 0.0, 0.0]);
    }
    let mut index_of = BTreeMap::new();
    let mut positions = Vec::new();
    for rank in used {
        let point = *points.get(usize::try_from(rank).ok()?)?;
        if !point.iter().copied().all(f32::is_finite) {
            return None;
        }
        let next = u32::try_from(positions.len()).ok()?;
        index_of.insert(rank, next);
        positions.push(Point3::new(
            f64::from(point[0]),
            f64::from(point[1]),
            f64::from(point[2]),
        ));
    }
    if positions.is_empty() {
        return None;
    }
    let mut triangles = Vec::new();
    let mut triangle_groups = Vec::new();
    for (ordinal, group) in groups.iter().enumerate() {
        let start = triangles.len();
        for [a, b, c] in group {
            triangles.push([*index_of.get(a)?, *index_of.get(b)?, *index_of.get(c)?]);
        }
        if triangles.len() == start {
            continue;
        }
        let mut ordinals = Vec::new();
        for item in start..triangles.len() {
            ordinals.push(u32::try_from(item).ok()?);
        }
        triangle_groups.push(TessellationTriangleGroup::new(
            Some(ordinal.to_string()),
            ordinals,
        ));
    }
    if triangles.is_empty() {
        return None;
    }
    let mesh = TessellationMesh::from_list_lanes(positions, triangles, None).ok()?;
    let id = TessellationId::mint(format!("catia:compact:tessellation#{index}")).ok()?;
    let tessellation = Tessellation::new(id, mesh, Vec::new()).ok()?;
    let tessellation = tessellation
        .with_of(Meshed::Unresolved)
        .with_triangle_groups(triangle_groups)
        .ok()?;
    tessellation
        .with_chordal_deflection(Some(f64::from(node.sag)))
        .ok()
}

fn read_count(file: &[u8], cursor: &mut usize) -> Option<usize> {
    let first = *file.get(*cursor)?;
    *cursor = cursor.checked_add(1)?;
    if first != 0xff {
        return Some(usize::from(first));
    }
    let value = View::u32_le_at(file, *cursor)?;
    *cursor = cursor.checked_add(4)?;
    usize::try_from(value).ok()
}

fn read_xyz(file: &[u8], at: usize) -> Option<[f32; 3]> {
    let x = View::f32_le_at(file, at)?;
    let y = View::f32_le_at(file, at.checked_add(4)?)?;
    let z = View::f32_le_at(file, at.checked_add(8)?)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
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
    let vertices: Vec<Point3> = tessellation
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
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

/// Whether each position of `stored` is a position of the mesh.
fn holds_stored_vertices(stored: &[Point3], node: &CompactNode) -> bool {
    let positions: Vec<Point3> = node
        .points
        .iter()
        .map(|&[x, y, z]| Point3::new(f64::from(x), f64::from(y), f64::from(z)))
        .collect();
    let index = MeshIndex::new(&positions);
    !stored.is_empty()
        && stored.iter().all(|&point| {
            let reach = (INCIDENCE_MM + vertex_rounding(point)).min(INDEX_CELL_MM);
            !index.within(point, reach).is_empty()
        })
}

/// Boxes of the transferred vertices.
pub(crate) struct VertexBoxes {
    /// The box of every vertex of the model.
    pub(crate) model: Option<[f64; 6]>,
    /// The box of each body. A model with one body has the model box only.
    pub(crate) bodies: BTreeMap<BodyId, [f64; 6]>,
}

impl VertexBoxes {
    fn all(&self) -> Vec<[f64; 6]> {
        self.model
            .iter()
            .chain(self.bodies.values())
            .copied()
            .collect()
    }
}

pub(crate) fn vertex_boxes(ir: &CadIr) -> VertexBoxes {
    let geometry = &ir.geometry;
    let points: HashMap<_, _> = geometry
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let positions: HashMap<_, _> = geometry
        .vertices
        .iter()
        .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
        .collect();
    let all: Vec<Point3> = positions.values().copied().collect();
    let model = point_box(&all);
    if geometry.bodies.len() < 2 {
        return VertexBoxes {
            model,
            bodies: BTreeMap::new(),
        };
    }
    let regions: HashMap<_, _> = geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect();
    let shells: HashMap<_, _> = geometry
        .shells
        .iter()
        .filter_map(|shell| Some((&shell.id, *regions.get(&shell.region)?)))
        .collect();
    let faces: HashMap<_, _> = geometry
        .faces
        .iter()
        .filter_map(|face| Some((&face.id, *shells.get(&face.shell)?)))
        .collect();
    let loops: HashMap<_, _> = geometry
        .loops
        .iter()
        .filter_map(|ring| Some((&ring.id, *faces.get(&ring.face)?)))
        .collect();
    let ends: HashMap<_, _> = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((&edge.id, edge.ends.as_ref()?)))
        .collect();
    let mut bodies = BTreeMap::<&BodyId, Vec<Point3>>::new();
    for coedge in &geometry.coedges {
        if let (Some(body), Some(ends)) = (loops.get(&coedge.owner_loop), ends.get(&coedge.edge)) {
            let points = [&ends.start, &ends.end]
                .into_iter()
                .filter_map(|vertex| positions.get(vertex).copied());
            bodies.entry(body).or_default().extend(points);
        }
    }
    let bodies = bodies
        .into_iter()
        .filter_map(|(body, points)| Some((body.clone(), point_box(&points)?)))
        .collect();
    VertexBoxes { model, bodies }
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

/// The surfaces of a model that a mesh vertex can lie on.
struct ModelSurfaces<'a> {
    analytic: Vec<&'a SolvedSurfaceGeometry>,
    nurbs: Vec<BoundedNurbs<'a>>,
    /// The surfaces that a construction states.
    constructed: Vec<FaceCarrier<'a>>,
    /// The vertices of a model in which a face has no surface that a carrier
    /// evaluates, or that leaves out a face of its source.
    partial: Option<Vec<Point3>>,
}

struct BoundedNurbs<'a> {
    surface: &'a NurbsSurface,
    /// The box of the poles when it holds the whole surface.
    bounds: Option<PoleBox>,
}

/// The surface and the parameters that held the last vertex of a mesh.
#[derive(Clone, Copy)]
enum LastHeld {
    Analytic(usize),
    Nurbs(usize, Point2),
    Constructed(usize, Option<Point2>),
}

impl<'a> ModelSurfaces<'a> {
    fn new(
        ctx: &DecodeContext<'_>,
        ir: &'a CadIr,
        face_left_out: bool,
    ) -> Result<Self, cadmpeg_core::decode::ResourceLimit> {
        let topology = TopologyIndex::new(ir);
        let mut surfaces = Self {
            analytic: Vec::new(),
            nurbs: Vec::new(),
            constructed: Vec::new(),
            partial: None,
        };
        let mut unresolved = BTreeSet::new();
        let face_surfaces = ir
            .geometry
            .faces
            .iter()
            .map(|face| &face.surface)
            .collect::<BTreeSet<_>>();
        for surface in &ir.geometry.surfaces {
            if !face_surfaces.is_empty() && !face_surfaces.contains(&surface.id) {
                continue;
            }
            match surface.geometry.solved() {
                Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                    surfaces.nurbs.push(BoundedNurbs {
                        surface: nurbs,
                        bounds: PoleBox::of_surface(nurbs),
                    });
                }
                Some(SolvedSurfaceGeometry::Unknown { .. }) => {
                    unresolved.insert(&surface.id);
                }
                Some(solved) => surfaces.analytic.push(solved),
                None => {
                    let carrier = FaceCarrier::new(ctx, &topology, &surface.geometry)?;
                    if carrier.is_known() {
                        surfaces.constructed.push(carrier);
                    } else {
                        unresolved.insert(&surface.id);
                    }
                }
            }
        }
        let geometry = &ir.geometry;
        let unevaluated = |face: &Face| unresolved.contains(&face.surface);
        if face_left_out || geometry.faces.iter().any(unevaluated) {
            let vertices = geometry.vertices.iter();
            surfaces.partial = vertices
                .map(|vertex| topology.position(&vertex.id))
                .collect();
        }
        Ok(surfaces)
    }

    /// Whether one surface passes within `allowance` of `point`. `last` is
    /// tried first, because the vertices of one face follow each other.
    fn hold(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        allowance: f64,
        last: &mut Option<LastHeld>,
    ) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
        let (first_analytic, first_nurbs, first_constructed) = match *last {
            Some(LastHeld::Analytic(index)) => (Some(index), None, None),
            Some(LastHeld::Nurbs(index, seed)) => (None, Some((index, seed)), None),
            Some(LastHeld::Constructed(index, seed)) => (None, None, Some((index, seed))),
            None => (None, None, None),
        };
        if let Some((index, mut seed)) = first_constructed {
            if self.constructed[index].holds_near(ctx, point, allowance, &mut seed)? {
                *last = Some(LastHeld::Constructed(index, seed));
                return Ok(true);
            }
        }
        if let Some((index, seed)) = first_nurbs {
            let surface = &self.nurbs[index];
            if let Some(at) = surface.parameters(ctx, point, Some(seed), allowance)? {
                *last = Some(LastHeld::Nurbs(index, at));
                return Ok(true);
            }
        }
        for index in first_analytic.into_iter().chain(0..self.analytic.len()) {
            if on_surface(ctx, self.analytic[index], point, allowance, &mut None)? {
                *last = Some(LastHeld::Analytic(index));
                return Ok(true);
            }
        }
        for (index, surface) in self.nurbs.iter().enumerate() {
            if first_nurbs.is_some_and(|(first, _)| first == index) {
                continue;
            }
            if let Some(at) = surface.parameters(ctx, point, None, allowance)? {
                *last = Some(LastHeld::Nurbs(index, at));
                return Ok(true);
            }
        }
        for (index, carrier) in self.constructed.iter().enumerate() {
            let mut seed = None;
            if first_constructed.is_none_or(|(first, _)| first != index)
                && carrier.holds_near(ctx, point, allowance, &mut seed)?
            {
                *last = Some(LastHeld::Constructed(index, seed));
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl BoundedNurbs<'_> {
    /// Parameters whose image is within `allowance` of `point`.
    fn parameters(
        &self,
        ctx: &DecodeContext<'_>,
        point: Point3,
        seed: Option<Point2>,
        allowance: f64,
    ) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
        if self
            .bounds
            .is_some_and(|bounds| bounds.excludes(point, allowance))
        {
            return Ok(None);
        }
        let found = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
            ctx,
            self.surface,
            point,
            seed,
            allowance,
        )?;
        Ok(found.map(cadmpeg_ir::units::FinitePoint2::get))
    }
}

fn find_from(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    let relative = memchr::memmem::find(haystack.get(start..)?, needle)?;
    start.checked_add(relative)
}

#[cfg(test)]
mod tests {
    use super::{attach, find_nodes, FACE_TAG, MAX_VERTEX_READS_PER_INPUT_BYTE};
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

    fn prefix_with_sag(n_floats: u8, kind: u8, sag: f32) -> Vec<u8> {
        let mut bytes = vec![0x04, 0x04, 0xfd, 0xff, 0xff, 0xff, 0x02, 0x00, n_floats];
        bytes.extend_from_slice(&sag.to_le_bytes());
        bytes.extend_from_slice(&std::f32::consts::FRAC_PI_4.to_le_bytes());
        bytes.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, kind]);
        bytes
    }

    fn plane_z(z: f64) -> cadmpeg_ir::geometry::Surface {
        cadmpeg_ir::geometry::Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface id"),
            geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, z),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                ),
            ),
            source_object: None,
        }
    }

    fn prefix_count_first(n_floats: u32, kind: u8) -> Vec<u8> {
        let mut bytes = vec![0x04, 0x04, 0xfd, 0xff, 0xff, 0xff, 0x00, 0xff];
        bytes.extend_from_slice(&n_floats.to_le_bytes());
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&std::f32::consts::FRAC_PI_4.to_le_bytes());
        bytes.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, kind]);
        bytes
    }

    fn prefix_count_u8(n_floats: u8, kind: u8) -> Vec<u8> {
        let mut bytes = vec![0x04, 0x04, 0xfd, 0xff, 0xff, 0xff, 0x00, n_floats];
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&std::f32::consts::FRAC_PI_4.to_le_bytes());
        bytes.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, kind]);
        bytes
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

    fn face_51_bare_tagged(indices: [u8; 3]) -> Vec<u8> {
        let mut bytes = vec![0x51];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&FACE_TAG);
        bytes.extend_from_slice(&[0; 40]);
        bytes.extend_from_slice(&[0x00, 0x03, 0x01, 0x00, 0x00]);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&indices);
        bytes.push(0x00);
        bytes
    }

    fn face_51_untagged(indices: [u8; 3]) -> Vec<u8> {
        let mut bytes = vec![0x51];
        bytes.extend_from_slice(&[0; 46]);
        bytes.extend_from_slice(&[0x00, 0x03, 0x01, 0x00, 0x00]);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&indices);
        bytes.push(0x00);
        bytes
    }

    fn face_51_b0(indices: [u8; 3]) -> Vec<u8> {
        let mut bytes = vec![0xb0, 0x04, 0x04, 0xff, 0xd9, 0x00, 0xff, 0xff, 0x51];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&FACE_TAG);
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
                    .map(cadmpeg_ir::units::FinitePoint3::get)
                    .collect::<Vec<_>>()
            })
            .collect();
        let expected = [[5.0, 0.0], [10.0, 0.0], [0.0, 10.0], [0.0, 0.0]]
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
        let mut bytes = prefix(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51([0, 1, 2]));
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
    fn a_count_first_header_emits_the_same_triangle() {
        let mut bytes = prefix_count_first(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51([0, 1, 2]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn a_count_u8_header_emits_the_same_triangle() {
        let mut bytes = prefix_count_u8(9, 0x01);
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
    fn a_bare_tagged_face_record_emits_its_triangle() {
        let mut bytes = prefix(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51_bare_tagged([0, 1, 2]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactFormAssumed.kind()
        }));
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn an_untagged_face_record_emits_its_triangle() {
        let mut bytes = prefix(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51_untagged([0, 1, 2]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactFormAssumed.kind()
        }));
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn a_b0_face_record_emits_its_triangle() {
        let mut bytes = prefix(9, 0x01);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        bytes.extend_from_slice(&face_51_b0([0, 1, 2]));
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
    fn a_mesh_off_a_decoded_plane_is_omitted() {
        let bytes = full_triangle();
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface id"),
            geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 100.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                ),
            ),
            source_object: None,
        });
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshCompactUnreadable.kind()
        }));
    }

    #[test]
    fn a_mesh_that_shows_a_left_out_face_holds_the_stored_vertices() {
        use cadmpeg_ir::math::Point3;
        // The transferred face lies on `z = 0`. The third corner of the mesh
        // lies on a face that the result leaves out.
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
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, y, z)).expect("finite"),
                    None,
                ));
                ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
                    id: cadmpeg_ir::ids::VertexId::mint(format!("catia:test:vertex#{index}"))
                        .expect("vertex id"),
                    point,
                    tolerance: None,
                });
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
                ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
                    id: cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0")
                        .expect("surface id"),
                    geometry,
                    source_object: None,
                });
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
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface id"),
            geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { record: None },
            ),
            source_object: None,
        });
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
                    cadmpeg_ir::units::FinitePoint3::new(position).expect("finite"),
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
    fn a_mesh_covers_the_box_of_the_model_or_of_one_body() {
        use cadmpeg_ir::math::Point3;

        let model = [0.0, 0.0, 0.0, 30.0, 10.0, 10.0];
        let body = [20.0, 0.0, 0.0, 30.0, 10.0, 10.0];
        let mesh = [Point3::new(20.0, 0.0, 0.0), Point3::new(30.0, 10.0, 10.0)];
        assert!(super::boxes_agree(&mesh, &[model, body], 0.1));
        assert!(!super::boxes_agree(&mesh, &[model], 0.1));
        assert!(!super::boxes_agree(&mesh, &[], 0.1));
    }

    /// Each marker claims 1000 vertices of one block that stores none.
    #[test]
    fn markers_that_claim_one_block_again_end_the_search() {
        let marker = prefix_count_first(3000, 0x01);
        let claims = |markers: usize| {
            let mut bytes = marker.repeat(markers);
            bytes.resize(bytes.len() + 12_000, 0xff);
            let read = bytes.len() * MAX_VERTEX_READS_PER_INPUT_BYTE / 1000;
            (bytes, read)
        };
        let (few, read) = claims(100);
        assert!(read > 100);
        assert_eq!(find_nodes(&few).stopped, None);

        let (many, read) = claims(400);
        assert!(read < 400);
        let found = find_nodes(&many);
        assert!(found.nodes.is_empty());
        assert_eq!(found.stopped, Some(read * marker.len()));
        let mut report = report();
        attach_bytes(&many, &mut CadIr::empty(), &mut report);
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == CatiaLossCode::GeometryDisplayMeshCompactUnreadable.kind()));
    }
}
