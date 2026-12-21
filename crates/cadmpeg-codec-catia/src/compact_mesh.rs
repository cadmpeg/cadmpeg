// SPDX-License-Identifier: Apache-2.0
//! Display tessellation from a compact face-mesh node.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::{
    Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};

use crate::layout::{
    compact_face_count_first_header as count_first, compact_face_mesh_prefix as mesh_prefix,
    compact_face_record_header as record_header,
};
use crate::loss::CatiaLossCode;

const NODE: [u8; 4] = [0x04, 0x04, 0xfd, 0xff];
const TOKEN: [u8; 4] = [0xff, 0xff, 0x02, 0x00];
const COUNT_FIRST: [u8; 4] = [0xff, 0xff, 0x00, 0xff];
const MAGIC: [u8; 4] = [0xa5, 0xd4, 0x68, 0x53];
const COLOR_MARK: [u8; 4] = [0x04, 0x04, 0xff, 0xff];
const FACE_TAG: [u8; 4] = [0x02, 0x00, 0x33, 0x32];
// resource-cap: MAX_VERTICES = 2
const MAX_VERTICES: usize = 2_000_000;
// resource-cap: MAX_PRIMITIVES = 2
const MAX_PRIMITIVES: usize = 200_000;
const TOKEN_WINDOW: usize = 64;
const HEADER_WINDOW: usize = 48;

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
    let nodes = find_nodes(file);
    if nodes.is_empty() {
        return Ok(());
    }
    let mut omitted = 0u64;
    let mut unread = 0u64;
    for (index, node) in nodes.iter().enumerate() {
        let hi = nodes.get(index + 1).map_or(file.len(), |next| next.at);
        match emit_node(file, node, hi, index) {
            NodeEmit::Mesh(tessellation) => {
                if mesh_agrees(ctx, ir, &tessellation, node.sag)? {
                    ir.model.tessellations.push(tessellation);
                } else {
                    unread = unread.checked_add(1).unwrap_or(unread);
                }
            }
            NodeEmit::Partial {
                tessellation,
                omitted: skipped,
            } => {
                omitted = omitted.checked_add(skipped).unwrap_or(omitted);
                if mesh_agrees(ctx, ir, &tessellation, node.sag)? {
                    ir.model.tessellations.push(tessellation);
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
    Ok(())
}

struct CompactNode {
    at: usize,
    end: usize,
    n_verts: usize,
    sag: f32,
    points: Vec<[f32; 3]>,
    rank_of: Vec<Option<usize>>,
}

enum NodeEmit {
    Mesh(Tessellation),
    Partial {
        tessellation: Tessellation,
        omitted: u64,
    },
    Unread {
        omitted: u64,
    },
}

fn find_nodes(file: &[u8]) -> Vec<CompactNode> {
    let mut nodes = Vec::new();
    let mut pos = 0usize;
    while let Some(at) = find_from(file, pos, &NODE) {
        pos = match at.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        let Some(node) = walk_node(file, at) else {
            continue;
        };
        if nodes
            .last()
            .is_some_and(|prev: &CompactNode| node.at < prev.end)
        {
            continue;
        }
        nodes.push(node);
    }
    nodes
}

fn walk_node(file: &[u8], at: usize) -> Option<CompactNode> {
    let search = at.checked_add(NODE.len())?;
    let limit = at.checked_add(TOKEN_WINDOW)?.min(file.len());
    let window = file.get(search..limit)?;
    let counted = find_from(window, 0, &TOKEN);
    let count_first = find_from(window, 0, &COUNT_FIRST);
    let (token, counted_form) = match (counted, count_first) {
        (Some(left), Some(right)) if left <= right => (left, true),
        (Some(_), Some(right)) => (right, false),
        (Some(left), None) => (left, true),
        (None, Some(right)) => (right, false),
        (None, None) => return None,
    };
    let token = token.checked_add(search)?;
    let mut cursor = token.checked_add(TOKEN.len())?;
    let n_floats = if counted_form {
        read_count(file, &mut cursor)?
    } else {
        let value = usize::try_from(View::u32_le_at(
            file,
            token.checked_add(count_first::SCALAR_COUNT)?,
        )?)
        .ok()?;
        cursor = token.checked_add(count_first::LEN)?;
        value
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
        0x01 => read_full(file, body, n_verts)?,
        0x00 => read_lcp(file, body, n_verts)?,
        _ => return None,
    };
    Some(CompactNode {
        at,
        end,
        n_verts,
        sag,
        points,
        rank_of,
    })
}

type CoordBlock = (Vec<[f32; 3]>, Vec<Option<usize>>, usize);

fn read_full(file: &[u8], body: usize, n_verts: usize) -> Option<CoordBlock> {
    bounded_len(
        u64::try_from(n_verts).ok()?,
        12,
        file.len().checked_sub(body)?,
    )?;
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

fn read_lcp(file: &[u8], body: usize, n_verts: usize) -> Option<CoordBlock> {
    let table_len = n_verts.checked_add(3)? / 4;
    let write_at = body.checked_add(table_len)?;
    let write_count = usize::try_from(View::u32_le_at(file, write_at)?).ok()?;
    let scalars = write_at.checked_add(4)?;
    bounded_len(
        u64::try_from(write_count).ok()?,
        4,
        file.len().checked_sub(scalars)?,
    )?;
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
    for (event_index, start) in events.iter().copied().enumerate() {
        let mut rend = events.get(event_index + 1).copied().unwrap_or(hi);
        if let Some(term) = terminator(file, start, rend) {
            rend = term;
        }
        match decode_record(file, start, rend, width, node) {
            Some(triangles) if oriented(&triangles) && !triangles.is_empty() => {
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
        NodeEmit::Mesh(tessellation)
    } else {
        NodeEmit::Partial {
            tessellation,
            omitted,
        }
    }
}

fn collect_records(file: &[u8], start: usize, end: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let window = file.get(..end).unwrap_or(file);
    let mut pos = start;
    while let Some(mid) = find_from(window, pos, &COLOR_MARK) {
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
        if *color != 0x20 && *color != 0x30 {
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
    let window = file.get(..end).unwrap_or(file);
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
        if found.iter().any(|hit| hit.checked_add(13) == Some(tag)) {
            continue;
        }
        found.push(bare);
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn terminator(file: &[u8], start: usize, end: usize) -> Option<usize> {
    let window = file.get(..end)?;
    let mut pos = start.checked_add(9)?;
    while let Some(mid) = find_from(window, pos, &COLOR_MARK) {
        pos = mid.checked_add(1)?;
        let hit = mid.checked_sub(1)?;
        let color = *file.get(hit)?;
        if (color == 0x20 || color == 0x30) && file.get(mid.checked_add(7)?) == Some(&0x00) {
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
    let flag = *file.get(start.checked_add(record_header::FLAG)?)?;
    let (kind_at, trailer) = if flag == 0x51 {
        let tag_at = start.checked_add(13)?;
        if file.get(tag_at..tag_at.checked_add(4)?)? != FACE_TAG {
            return None;
        }
        (start.checked_add(57)?, 8usize)
    } else if flag == 0x50 {
        let extra = usize::from(View::u16_le_at(file, start.checked_add(13)?)?);
        if extra > 256 {
            return None;
        }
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
    let loop_count = n_strips.checked_add(n_fans)?;
    let mut counts = Vec::new();
    for _ in 0..loop_count {
        counts.push(usize::try_from(read_width(file, &mut pos, width, rend)?).ok()?);
    }
    for (index, count) in counts.into_iter().enumerate() {
        if !(3..=MAX_PRIMITIVES).contains(&count) {
            return None;
        }
        let mut loop_refs = Vec::new();
        for _ in 0..count {
            loop_refs.push(read_ref(file, &mut pos, width, rend, node)?);
        }
        if index < n_strips {
            for step in 0..loop_refs.len().checked_sub(2)? {
                let mut a = loop_refs[step];
                let mut b = loop_refs[step.checked_add(1)?];
                let c = loop_refs[step.checked_add(2)?];
                if step % 2 == 1 {
                    std::mem::swap(&mut a, &mut b);
                }
                if a != b && b != c && a != c {
                    triangles.push([a, b, c]);
                }
            }
        } else {
            let center = *loop_refs.first()?;
            for step in 1..loop_refs.len().checked_sub(1)? {
                let b = loop_refs[step];
                let c = loop_refs[step.checked_add(1)?];
                if center != b && b != c && center != c {
                    triangles.push([center, b, c]);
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
    tessellation: &Tessellation,
    sag: f32,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let sag = f64::from(sag);
    let vertices: Vec<Point3> = tessellation
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    if vertices.is_empty() {
        return Ok(false);
    }
    if !ir.geometry.vertices.is_empty() && !boxes_agree(&vertices, ir, sag) {
        return Ok(false);
    }
    if ir.geometry.surfaces.is_empty() {
        return Ok(true);
    }
    for vertex in &vertices {
        let allowance = sag + vertex_rounding(*vertex);
        if vertex_on_surfaces(ctx, ir, *vertex, allowance)? != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn boxes_agree(vertices: &[Point3], ir: &CadIr, sag: f64) -> bool {
    let Some(mesh) = point_box(vertices) else {
        return false;
    };
    let stored: Vec<Point3> = ir
        .geometry
        .vertices
        .iter()
        .filter_map(|vertex| {
            ir.geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
                .map(|point| point.position().get())
        })
        .collect();
    let Some(points) = point_box(&stored) else {
        return false;
    };
    mesh.iter().zip(points).all(|(left, right)| {
        (left - right).abs() <= sag + binary32_spacing(*left) + binary32_spacing(right)
    })
}

fn vertex_rounding(point: Point3) -> f64 {
    let x = binary32_spacing(point.x);
    let y = binary32_spacing(point.y);
    let z = binary32_spacing(point.z);
    (x * x + y * y + z * z).sqrt()
}

fn binary32_spacing(value: f64) -> f64 {
    let Some(rounded) = cadmpeg_core::convert::f32_from_f64(value) else {
        return f64::INFINITY;
    };
    let Ok(exponent) = u8::try_from((rounded.abs().to_bits() >> 23) & 0xff) else {
        return f64::INFINITY;
    };
    if exponent == 0 {
        f64::from(f32::from_bits(1))
    } else {
        let unbiased = i32::from(exponent) - 127 - 23;
        2.0_f64.powi(unbiased)
    }
}

fn point_box(points: &[Point3]) -> Option<[f64; 6]> {
    let first = points.first()?;
    let mut boxed = [first.x, first.y, first.z, first.x, first.y, first.z];
    for point in points.iter().skip(1) {
        boxed[0] = boxed[0].min(point.x);
        boxed[1] = boxed[1].min(point.y);
        boxed[2] = boxed[2].min(point.z);
        boxed[3] = boxed[3].max(point.x);
        boxed[4] = boxed[4].max(point.y);
        boxed[5] = boxed[5].max(point.z);
    }
    Some(boxed)
}

fn vertex_on_surfaces(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    point: Point3,
    allowance: f64,
) -> Result<Option<bool>, cadmpeg_core::decode::ResourceLimit> {
    let mut measured = false;
    for surface in &ir.geometry.surfaces {
        if let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() {
            measured = true;
            if cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
                ctx, nurbs, point, None, allowance,
            )?
            .is_some()
            {
                return Ok(Some(true));
            }
            continue;
        }
        let distance = surface_distance(ctx, &surface.geometry, point)?;
        let Some(distance) = distance else {
            continue;
        };
        measured = true;
        if distance <= allowance {
            return Ok(Some(true));
        }
    }
    Ok(measured.then_some(false))
}

/// The distance of `point` from an analytic surface, or `None` for another
/// surface kind or where the projection has no finite point.
fn surface_distance(
    ctx: &DecodeContext<'_>,
    geometry: &SurfaceGeometry,
    point: Point3,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some(solved) = geometry.solved() else {
        return Ok(None);
    };
    let Some(parameters) = cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, point)
    else {
        return Ok(None);
    };
    let parameters = parameters.get();
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::surface_point_solved(
            ctx,
            solved,
            parameters.u,
            parameters.v,
        ))?
        .map(|at| at.get().distance(point))
        .filter(|distance| distance.is_finite()),
    )
}

fn find_from(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    haystack
        .get(start..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .and_then(|relative| start.checked_add(relative))
}

#[cfg(test)]
mod tests {
    use super::{attach, FACE_TAG};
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
}
