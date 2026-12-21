// SPDX-License-Identifier: Apache-2.0
//! Display tessellation from a standard face run's trim packets.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::View;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::{
    Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};

use crate::families::standard::fbb::{
    parse_fbb_edge_tables, parse_standard_edge_tables_with_width, parse_trim_chain,
    parse_vertex_table,
};
use crate::families::standard::topology::{EdgeRow, TrimRecord};
use crate::layout::{
    fbb_face_row, indexed_visualization_point_header as point_header,
    indexed_visualization_point_row as point_row,
    indexed_visualization_scalar_prefix as scalar_prefix,
};
use crate::loss::CatiaLossCode;
use crate::visualization_table::{counted_table, CountedTable, TOKEN};

const MARKER: [u8; 6] = [0xff, 0xff, 0x02, 0x00, 0x01, 0xff];

struct ParsedRun {
    trims: Vec<TrimRecord>,
    edges: Vec<EdgeRow>,
}

struct EmittedFace {
    ordinal: usize,
    triangles: Vec<[u32; 3]>,
    face: Option<FaceId>,
    body: Option<BodyId>,
}

struct FaceOwner {
    face: FaceId,
    body: BodyId,
    plane: Option<FacePlane>,
}

struct FacePlane {
    origin: [f64; 3],
    normal: [f64; 3],
}

struct Coordinates<'a> {
    table: &'a [[f32; 3]],
}

/// Emit one display tessellation per addressed body of each complete face run.
///
/// `file` is the container image that holds the indexed visualization-point
/// table. `main` is the stream that holds the face runs.
pub(crate) fn attach(file: &[u8], main: &[u8], ir: &mut CadIr, report: &mut DecodeBody) {
    let (table, unreadable) = admitted_table(file);
    let Some(table) = table else {
        if unreadable {
            report
                .losses
                .push(CatiaLossCode::GeometryDisplayMeshTableUnreadable.note(
                    "indexed visualization-point header does not admit one coordinate table",
                ));
        }
        return;
    };
    let runs = parse_runs(main);
    if runs.is_empty() {
        return;
    }
    let owners = face_owners(ir);
    let point_run_spine = crate::families::standard::point_run::display_spine(main);
    let mut skipped = 0u64;
    let coordinates = Coordinates { table: &table };
    for (run_index, run) in runs.iter().enumerate() {
        if point_run_spine
            .as_ref()
            .is_some_and(|spine| spine.face_count == run.trims.len())
            && !owners.contains_key("catia:point_run")
        {
            continue;
        }
        let mut faces = addressed_faces(run, &coordinates, &mut skipped);
        if faces.is_empty() {
            continue;
        }
        let face_count = run.trims.len();
        let runs_of_count = runs
            .iter()
            .filter(|other| other.trims.len() == face_count)
            .count();
        if let Some(group) = matching_group(&owners, face_count, runs_of_count) {
            if group.values().any(|owner| owner.plane.is_some()) {
                assign_point_run_owners(&mut faces, group, &coordinates);
            } else {
                assign_owners(&mut faces, group);
            }
        }
        let pieces = partition(faces);
        let multiple = pieces.len() > 1;
        for (piece_index, piece) in pieces.into_iter().enumerate() {
            if piece.is_empty() {
                continue;
            }
            let label = if multiple {
                format!("{run_index}:{piece_index}")
            } else {
                run_index.to_string()
            };
            if let Some(tessellation) =
                tessellation_from_faces(&label, &piece, &run.edges, &coordinates)
            {
                ir.model.tessellations.push(tessellation);
            }
        }
    }
    if skipped > 0 {
        report.losses.push(
            CatiaLossCode::GeometryDisplayMeshFacesUnmapped
                .note(format!(
                    "{skipped} trim faces use handles outside the admitted visualization coordinate table"
                ))
                .with_count(skipped),
        );
    }
}

fn parse_runs(bytes: &[u8]) -> Vec<ParsedRun> {
    let mut runs = Vec::new();
    for range in crate::container::fbb_run_ranges(bytes) {
        let face_count = range.len() / fbb_face_row::LEN;
        if face_count == 0 {
            continue;
        }
        if let Some((edges, header, width)) = edge_walk(bytes, range.end) {
            if parse_vertex_table(bytes, header).is_none() {
                continue;
            }
            let Some(trims) = parse_trim_chain(bytes, range.start, face_count, width) else {
                continue;
            };
            if trims.len() != face_count {
                continue;
            }
            runs.push(ParsedRun { trims, edges });
            continue;
        }
        let Some(spine) = crate::families::standard::point_run::display_spine(bytes) else {
            continue;
        };
        if range.start != spine.face_start || face_count != spine.face_count {
            continue;
        }
        let Some(trims) = parse_trim_chain(bytes, range.start, face_count, 1) else {
            continue;
        };
        if trims.len() != face_count {
            continue;
        }
        runs.push(ParsedRun {
            trims,
            edges: Vec::new(),
        });
    }
    runs
}

fn edge_walk(bytes: &[u8], position: usize) -> Option<(Vec<EdgeRow>, usize, usize)> {
    if let Some(parsed) = parse_standard_edge_tables_with_width(bytes, position) {
        return Some(parsed);
    }
    parse_fbb_edge_tables(bytes, position).map(|(rows, _, header, width)| (rows, header, width))
}

fn addressed_faces(
    run: &ParsedRun,
    coordinates: &Coordinates<'_>,
    skipped: &mut u64,
) -> Vec<EmittedFace> {
    let mut faces = Vec::new();
    for (ordinal, trim) in run.trims.iter().enumerate() {
        let triangles = trim.packet.triangles();
        if triangles.is_empty() {
            continue;
        }
        let addressed = triangles.iter().all(|triangle| {
            triangle
                .iter()
                .all(|handle| coordinates.lookup(*handle).is_some())
        });
        if !addressed {
            let Some(next) = skipped.checked_add(1) else {
                return faces;
            };
            *skipped = next;
            continue;
        }
        faces.push(EmittedFace {
            ordinal,
            triangles: triangles.to_vec(),
            face: None,
            body: None,
        });
    }
    faces
}

impl Coordinates<'_> {
    fn lookup(&self, handle: u32) -> Option<[f64; 3]> {
        let Ok(index) = usize::try_from(handle) else {
            return None;
        };
        self.table.get(index).map(|point| point.map(f64::from))
    }
}

fn face_owners(ir: &CadIr) -> BTreeMap<String, BTreeMap<u32, FaceOwner>> {
    let mut shell_region = BTreeMap::new();
    for shell in &ir.geometry.shells {
        shell_region.insert(shell.id.as_str(), shell.region.as_str());
    }
    let mut region_body = BTreeMap::new();
    for region in &ir.geometry.regions {
        region_body.insert(region.id.as_str(), &region.body);
    }
    let mut groups: BTreeMap<String, BTreeMap<u32, FaceOwner>> = BTreeMap::new();
    let mut broken = BTreeSet::new();
    for face in &ir.geometry.faces {
        let Some((prefix, ordinal)) = standard_face_ordinal(face.id.as_str()) else {
            continue;
        };
        let Some(body) = shell_region
            .get(face.shell.as_str())
            .copied()
            .and_then(|region| region_body.get(region).copied())
        else {
            broken.insert(prefix.to_owned());
            continue;
        };
        let group = groups.entry(prefix.to_owned()).or_default();
        if group
            .insert(
                ordinal,
                FaceOwner {
                    face: face.id.clone(),
                    body: body.clone(),
                    plane: face_plane(ir, face),
                },
            )
            .is_some()
        {
            broken.insert(prefix.to_owned());
        }
    }
    for prefix in broken {
        groups.remove(&prefix);
    }
    groups
}

fn standard_face_ordinal(id: &str) -> Option<(&str, u32)> {
    if let Some(ordinal) = id.strip_prefix("catia:standard:face#") {
        let Ok(ordinal) = ordinal.parse() else {
            return None;
        };
        return Some(("catia:standard", ordinal));
    }
    if let Some(ordinal) = id.strip_prefix("catia:point_run:face#") {
        let Ok(ordinal) = ordinal.parse() else {
            return None;
        };
        return Some(("catia:point_run", ordinal));
    }
    let (prefix, ordinal) = id.rsplit_once("/face#")?;
    let population = prefix.strip_prefix("catia:standard:population-")?;
    if population.is_empty() || !population.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let Ok(ordinal) = ordinal.parse() else {
        return None;
    };
    Some((prefix, ordinal))
}

fn matching_group(
    groups: &BTreeMap<String, BTreeMap<u32, FaceOwner>>,
    face_count: usize,
    runs_of_count: usize,
) -> Option<&BTreeMap<u32, FaceOwner>> {
    if runs_of_count != 1 {
        return None;
    }
    let Ok(count) = u32::try_from(face_count) else {
        return None;
    };
    let mut found = None;
    for group in groups.values() {
        let exact = group.len() == face_count && group.keys().copied().eq(0..count);
        if !exact {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(group);
    }
    found
}

fn assign_owners(faces: &mut [EmittedFace], group: &BTreeMap<u32, FaceOwner>) {
    for face in faces {
        let Ok(ordinal) = u32::try_from(face.ordinal) else {
            continue;
        };
        let Some(owner) = group.get(&ordinal) else {
            continue;
        };
        face.face = Some(owner.face.clone());
        face.body = Some(owner.body.clone());
    }
}

fn assign_point_run_owners(
    faces: &mut [EmittedFace],
    group: &BTreeMap<u32, FaceOwner>,
    coordinates: &Coordinates<'_>,
) {
    let mut used = BTreeSet::new();
    for face in faces {
        let Some(ordinal) = unique_plane_face(face, group, coordinates) else {
            continue;
        };
        if !used.insert(ordinal) {
            continue;
        }
        let Ok(key) = u32::try_from(ordinal) else {
            continue;
        };
        let Some(owner) = group.get(&key) else {
            continue;
        };
        face.ordinal = ordinal;
        face.face = Some(owner.face.clone());
        face.body = Some(owner.body.clone());
    }
}

fn unique_plane_face(
    face: &EmittedFace,
    group: &BTreeMap<u32, FaceOwner>,
    coordinates: &Coordinates<'_>,
) -> Option<usize> {
    let mut found = None;
    for (ordinal, owner) in group {
        let plane = owner.plane.as_ref()?;
        if !triangles_on_plane(&face.triangles, plane, coordinates) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = usize::try_from(*ordinal).ok();
    }
    found
}

fn triangles_on_plane(
    triangles: &[[u32; 3]],
    plane: &FacePlane,
    coordinates: &Coordinates<'_>,
) -> bool {
    if triangles.is_empty() {
        return false;
    }
    triangles.iter().all(|triangle| {
        triangle.iter().all(|handle| {
            coordinates
                .lookup(*handle)
                .is_some_and(|point| on_plane(point, plane))
        })
    })
}

fn on_plane(point: [f64; 3], plane: &FacePlane) -> bool {
    let gap = (point[0] - plane.origin[0]) * plane.normal[0]
        + (point[1] - plane.origin[1]) * plane.normal[1]
        + (point[2] - plane.origin[2]) * plane.normal[2];
    ulps(gap.abs(), point, plane.origin) <= 1.0
}

fn f32_ulp(value: f64) -> f64 {
    let Some(magnitude) = f32_from_f64(value.abs()) else {
        return f64::INFINITY;
    };
    let Ok(exponent) = u8::try_from((magnitude.to_bits() >> 23) & 0xff) else {
        return f64::INFINITY;
    };
    if exponent == 0 {
        return f64::from(f32::from_bits(1));
    }
    let unbiased = i32::from(exponent) - 127 - 23;
    2.0_f64.powi(unbiased)
}

fn ulps(distance: f64, point: [f64; 3], anchor: [f64; 3]) -> f64 {
    let mut scale = 1.0_f64;
    for coordinate in point.into_iter().chain(anchor) {
        scale = scale.max(coordinate.abs());
    }
    distance / f32_ulp(scale)
}

fn face_plane(ir: &CadIr, face: &cadmpeg_ir::topology::Face) -> Option<FacePlane> {
    if !face.id.as_str().starts_with("catia:point_run:face#") {
        return None;
    }
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)?;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        return None;
    };
    let origin = plane.origin().get();
    let normal = plane.frame().axis().as_raw();
    Some(FacePlane {
        origin: [origin.x, origin.y, origin.z],
        normal: [normal.x, normal.y, normal.z],
    })
}

fn partition(faces: Vec<EmittedFace>) -> Vec<Vec<EmittedFace>> {
    let mut by_body: BTreeMap<String, Vec<EmittedFace>> = BTreeMap::new();
    let mut bare = Vec::new();
    for face in faces {
        if let Some(body) = face.body.as_ref() {
            by_body
                .entry(body.as_str().to_owned())
                .or_default()
                .push(face);
        } else {
            bare.push(face);
        }
    }
    if by_body.len() == 1 && bare.is_empty() {
        return by_body.into_values().collect();
    }
    if by_body.is_empty() {
        return vec![bare];
    }
    let mut pieces: Vec<_> = by_body.into_values().collect();
    if !bare.is_empty() {
        pieces.push(bare);
    }
    pieces
}

fn tessellation_from_faces(
    label: &str,
    faces: &[EmittedFace],
    edges: &[EdgeRow],
    coordinates: &Coordinates<'_>,
) -> Option<Tessellation> {
    let mut handles = BTreeSet::new();
    for face in faces {
        for triangle in &face.triangles {
            if distinct_handles(triangle) {
                handles.extend(triangle.iter().copied());
            }
        }
    }
    // An edge row that touches this piece keeps its interior samples, which
    // no triangle need use.
    let mut samples = Vec::new();
    for row in edges {
        let row = row.handles();
        if row.iter().any(|handle| handles.contains(handle)) {
            samples.extend(
                row.iter()
                    .copied()
                    .filter(|handle| coordinates.lookup(*handle).is_some()),
            );
        }
    }
    handles.extend(samples);
    let mut index_of = BTreeMap::new();
    let mut order = Vec::new();
    for handle in handles {
        let Ok(index) = u32::try_from(order.len()) else {
            return None;
        };
        index_of.insert(handle, index);
        order.push(handle);
    }
    if order.is_empty() {
        return None;
    }
    let mut positions = Vec::new();
    for handle in &order {
        let point = coordinates.lookup(*handle)?;
        if !point.iter().copied().all(f64::is_finite) {
            return None;
        }
        positions.push(Point3::new(point[0], point[1], point[2]));
    }
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    for face in faces {
        let start = triangles.len();
        for triple in &face.triangles {
            if !distinct_handles(triple) {
                continue;
            }
            triangles.push([
                *index_of.get(&triple[0])?,
                *index_of.get(&triple[1])?,
                *index_of.get(&triple[2])?,
            ]);
        }
        if triangles.len() == start {
            continue;
        }
        let mut ordinals = Vec::new();
        for index in start..triangles.len() {
            let Ok(ordinal) = u32::try_from(index) else {
                return None;
            };
            ordinals.push(ordinal);
        }
        let mut group = TessellationTriangleGroup::new(Some(face.ordinal.to_string()), ordinals);
        if let Some(face_id) = &face.face {
            group = group.with_face(face_id.clone());
        }
        groups.push(group);
    }
    if triangles.is_empty() {
        return None;
    }
    let body = shared_body(faces);
    let keyed = body.is_some() && groups.iter().all(|group| group.face.is_some());
    if !keyed {
        for group in &mut groups {
            group.face = None;
        }
    }
    let of = if keyed {
        let body = body?;
        let covered = groups
            .iter()
            .filter_map(|group| group.face.clone())
            .collect();
        Meshed::Body {
            body,
            faces: covered,
        }
    } else {
        Meshed::Unresolved
    };
    let feature = feature_edges(edges, &index_of);
    let Ok(mesh) = TessellationMesh::from_list_lanes(positions, triangles, None) else {
        return None;
    };
    let Ok(id) = TessellationId::mint(format!("catia:standard:tessellation#{label}")) else {
        return None;
    };
    let Ok(tessellation) = Tessellation::new(id, mesh, Vec::new()) else {
        return None;
    };
    let Ok(tessellation) = tessellation.with_of(of).with_triangle_groups(groups) else {
        return None;
    };
    let Ok(tessellation) = tessellation.with_feature_edges(feature) else {
        return None;
    };
    Some(tessellation)
}

const fn distinct_handles(triangle: &[u32; 3]) -> bool {
    triangle[0] != triangle[1] && triangle[1] != triangle[2] && triangle[0] != triangle[2]
}

fn shared_body(faces: &[EmittedFace]) -> Option<BodyId> {
    let mut shared = None;
    for face in faces {
        let candidate = face.body.as_ref()?;
        match &shared {
            Some(existing) if existing != candidate => return None,
            None => shared = Some(candidate.clone()),
            Some(_) => {}
        }
    }
    shared
}

fn feature_edges(edges: &[EdgeRow], index_of: &BTreeMap<u32, u32>) -> Vec<[u32; 2]> {
    let mut feature = BTreeSet::new();
    for row in edges {
        for pair in row.handles().windows(2) {
            let (Some(&start), Some(&end)) = (index_of.get(&pair[0]), index_of.get(&pair[1]))
            else {
                continue;
            };
            if start == end {
                continue;
            }
            let edge = if start < end {
                [start, end]
            } else {
                [end, start]
            };
            feature.insert(edge);
        }
    }
    feature.into_iter().collect()
}

#[cfg(test)]
fn indexed_table(bytes: &[u8]) -> Option<Vec<[f32; 3]>> {
    admitted_table(bytes).0
}

/// Admitted coordinate rows, and whether a recognized header admitted none.
fn admitted_table(bytes: &[u8]) -> (Option<Vec<[f32; 3]>>, bool) {
    if let Some(table) = wide_table(bytes) {
        return (Some(table), false);
    }
    let (tables, unreadable) = counted_candidates(bytes);
    let same = tables.len() > 1 && tables.windows(2).all(|pair| pair[0] == pair[1]);
    if tables.len() == 1 || same {
        return (tables.into_iter().next(), false);
    }
    (None, unreadable || tables.len() > 1)
}

struct CountedCandidate {
    rows: Vec<[f32; 3]>,
    start: usize,
    end: usize,
}

fn counted_candidates(bytes: &[u8]) -> (Vec<Vec<[f32; 3]>>, bool) {
    let mut found = Vec::new();
    let mut unreadable = false;
    let mut start = 0usize;
    while start < bytes.len() {
        let Some(relative) = bytes[start..]
            .windows(TOKEN.len())
            .position(|window| window == TOKEN)
        else {
            break;
        };
        let token = start + relative;
        let Some(next) = token.checked_add(1) else {
            break;
        };
        start = next;
        match counted_table(bytes, token) {
            Some(CountedTable::Rows { coordinates, end }) => found.push(CountedCandidate {
                rows: coordinates
                    .iter()
                    .map(|point| point.map(f32::from_bits))
                    .collect(),
                start: token,
                end,
            }),
            Some(CountedTable::Unreadable) => unreadable = true,
            None => {}
        }
    }
    found.sort_by(|left, right| {
        right
            .rows
            .len()
            .cmp(&left.rows.len())
            .then(left.start.cmp(&right.start))
    });
    let mut chosen = Vec::new();
    for candidate in found {
        let overlaps = chosen.iter().any(|kept: &CountedCandidate| {
            candidate.start < kept.end && kept.start < candidate.end
        });
        if !overlaps {
            chosen.push(candidate);
        }
    }
    (
        chosen.into_iter().map(|candidate| candidate.rows).collect(),
        unreadable,
    )
}

fn wide_table(bytes: &[u8]) -> Option<Vec<[f32; 3]>> {
    let marker = unique_marker(bytes)?;
    let (count, mode, table) = table_header(bytes, marker)?;
    match mode {
        0 => mode0_rows(bytes, table, count),
        1 => mode1_rows(bytes, table, count),
        _ => None,
    }
}

fn unique_marker(bytes: &[u8]) -> Option<usize> {
    let first = bytes
        .windows(MARKER.len())
        .position(|window| window == MARKER)?;
    let rest_at = first.checked_add(1)?;
    let later = bytes
        .get(rest_at..)
        .unwrap_or_default()
        .windows(MARKER.len())
        .any(|window| window == MARKER);
    (!later).then_some(first)
}

fn table_header(bytes: &[u8], marker: usize) -> Option<(usize, u8, usize)> {
    let count_at = marker.checked_add(point_header::ENTRY_COUNT)?;
    let Ok(count) = usize::try_from(View::u32_le_at(bytes, count_at)?) else {
        return None;
    };
    let secondary_at = marker.checked_add(point_header::SECONDARY_COUNT)?;
    let Ok(secondary) = usize::try_from(View::u32_le_at(bytes, secondary_at)?) else {
        return None;
    };
    let mode_at = marker.checked_add(point_header::MODE)?;
    let mode = *bytes.get(mode_at)?;
    let sentinel_at = marker.checked_add(point_header::SECONDARY_SENTINEL)?;
    let reserved_at = marker.checked_add(point_header::RESERVED)?;
    let sentinel_ok = bytes.get(sentinel_at)? == &0xff;
    let reserved = bytes.get(reserved_at..mode_at)?;
    if !sentinel_ok || reserved != [0, 0, 0] || secondary > count || count == 0 {
        return None;
    }
    // Mode 1 stores one row per entry. Its secondary count differs from the
    // entry count by at most one (§5.4.2). Mode 0 does not use that bound.
    if mode == 1 && count.checked_sub(secondary).is_some_and(|delta| delta > 1) {
        return None;
    }
    Some((count, mode, marker.checked_add(point_header::LEN)?))
}

fn mode1_rows(bytes: &[u8], table: usize, count: usize) -> Option<Vec<[f32; 3]>> {
    let extent = count.checked_mul(point_row::LEN)?.checked_add(table)?;
    bytes.get(table..extent)?;
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let at = table.checked_add(index.checked_mul(point_row::LEN)?)?;
        let point = [
            View::f32_le_at(bytes, at)?,
            View::f32_le_at(bytes, at.checked_add(point_row::Y)?)?,
            View::f32_le_at(bytes, at.checked_add(point_row::Z)?)?,
        ];
        if point.iter().any(|value| !value.is_finite()) {
            return None;
        }
        rows.push(point);
    }
    Some(rows)
}

fn mode0_rows(bytes: &[u8], controls: usize, count: usize) -> Option<Vec<[f32; 3]>> {
    let packed_len = count.checked_add(3)? / 4;
    let delimiter = controls.checked_add(packed_len)?;
    if bytes.get(delimiter).copied()? != 0xff {
        return None;
    }
    let scalar_count_at = delimiter.checked_add(scalar_prefix::SCALAR_COUNT)?;
    let Ok(scalar_count) = usize::try_from(View::u32_le_at(bytes, scalar_count_at)?) else {
        return None;
    };
    let scalars = scalar_count_at.checked_add(scalar_prefix::LEN - scalar_prefix::SCALAR_COUNT)?;
    let scalar_extent = scalar_count.checked_mul(4)?.checked_add(scalars)?;
    bytes.get(controls..scalar_extent)?;
    let mut previous = [0.0f32; 3];
    let mut scalar = 0usize;
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let packed = bytes.get(controls.checked_add(index / 4)?).copied()?;
        let code = (packed >> (2 * (index % 4))) & 3;
        let mut read = || -> Option<f32> {
            if scalar >= scalar_count {
                return None;
            }
            let at = scalars.checked_add(scalar.checked_mul(4)?)?;
            scalar = scalar.checked_add(1)?;
            let value = View::f32_le_at(bytes, at)?;
            value.is_finite().then_some(value)
        };
        let point = match code {
            0 => [read()?, read()?, read()?],
            1 => previous,
            2 => [previous[0], previous[1], read()?],
            3 => [previous[0], read()?, read()?],
            _ => return None,
        };
        previous = point;
        rows.push(point);
    }
    (scalar == scalar_count).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::{attach, indexed_table};
    use cadmpeg_ir::codec::DecodeBody;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::report::decode::DecodeTransfer;
    use cadmpeg_ir::tessellation::Meshed;

    use crate::loss::CatiaLossCode;

    fn report() -> DecodeBody {
        DecodeBody::new(DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ))
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn mode1(points: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 0xff]);
        let count = u32::try_from(points.len()).expect("count");
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        for point in points {
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    fn triangle(handles: [u16; 3]) -> Vec<u8> {
        let mut bytes = vec![0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00];
        for handle in handles {
            bytes.extend_from_slice(&handle.to_be_bytes());
        }
        bytes
    }

    fn spine(packets: &[Vec<u8>], edge: Option<&[u16]>, vertices: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for packet in packets {
            bytes.extend_from_slice(packet);
        }
        for _ in packets {
            bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
        }
        match edge {
            Some(handles) => {
                let count = u8::try_from(handles.len()).expect("edge handle count");
                bytes.extend_from_slice(&[0x01, 0x01, 0x01, 0x02, count]);
                for handle in handles {
                    bytes.extend_from_slice(&handle.to_be_bytes());
                }
            }
            None => bytes.extend_from_slice(&[0x01, 0x01, 0x00]),
        }
        bytes.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&[0x01, 0x02, 0x00]);
        bytes.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        let count = u8::try_from(vertices.len()).expect("vertex count");
        bytes.extend_from_slice(&[0x01, 0x06, count]);
        for point in vertices {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    #[test]
    fn mode1_table_is_handle_order() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        assert_eq!(
            indexed_table(&mode1(&points)).as_deref(),
            Some(points.as_slice())
        );
    }

    #[test]
    fn mode0_table_reconstructs_prefix_codes() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 0xff]);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        // code 0, then code 1: read XYZ and repeat it.
        bytes.push(0x04);
        bytes.push(0xff);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&f32s(&[1.0, 2.0, 3.0]));
        assert_eq!(
            indexed_table(&bytes).as_deref(),
            Some([[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]].as_slice())
        );
    }

    #[test]
    fn a_one_byte_scalar_count_reconstructs_the_same_rows() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x00, 0x00, 0x00, 0x00]);
        // code 0, then code 1. The scalar count is the one-byte form of `count()`.
        bytes.push(0x04);
        bytes.push(3);
        bytes.extend_from_slice(&f32s(&[1.0, 2.0, 3.0]));
        assert_eq!(
            indexed_table(&bytes).as_deref(),
            Some([[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]].as_slice())
        );
    }

    #[test]
    fn an_attribute_prefix_is_not_the_coordinate_table() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x01, 0x00, 0x01, 0x02]);
        bytes.extend_from_slice(&f32s(&[9.0, 8.0, 7.0, 6.0]));
        bytes.push(0x00);
        bytes.push(0x04);
        bytes.push(3);
        bytes.extend_from_slice(&f32s(&[1.0, 2.0, 3.0]));
        assert_eq!(
            indexed_table(&bytes).as_deref(),
            Some([[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]].as_slice())
        );
    }

    #[test]
    fn identical_counted_tables_admit_one_coordinate_table() {
        let points = [[1.0, 2.0, 3.0]];
        let mut bytes = mode1(&points);
        bytes.extend_from_slice(&mode1(&points));
        assert_eq!(indexed_table(&bytes).as_deref(), Some(points.as_slice()));
    }

    #[test]
    fn a_one_byte_count_table_emits_the_trim_triangles() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 3, 3, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0x00);
        bytes.push(9);
        bytes.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles(), vec![[0, 1, 2]]);
    }

    #[test]
    fn an_unreadable_header_charges_a_loss_and_emits_no_mesh() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01, 2, 2, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0x00);
        bytes.push(3);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert_eq!(report.losses.len(), 1);
        assert_eq!(
            report.losses[0].code,
            CatiaLossCode::GeometryDisplayMeshTableUnreadable.kind()
        );
    }

    #[test]
    fn disagreeing_tables_charge_a_loss_and_emit_no_mesh() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        bytes.extend_from_slice(&mode1(&[[4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [1.0, 1.0, 1.0]]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert_eq!(report.losses.len(), 1);
        assert_eq!(
            report.losses[0].code,
            CatiaLossCode::GeometryDisplayMeshTableUnreadable.kind()
        );
    }

    #[test]
    fn a_second_marker_refuses_the_table() {
        let mut bytes = mode1(&[[1.0, 2.0, 3.0]]);
        bytes.extend_from_slice(&mode1(&[[4.0, 5.0, 6.0]]));
        assert!(indexed_table(&bytes).is_none());
    }

    #[test]
    fn a_run_without_a_coordinate_table_emits_nothing() {
        let bytes = spine(
            &[triangle([0, 1, 2])],
            None,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        );
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.is_empty());
    }

    #[test]
    fn an_indexed_table_emits_the_trim_triangles_and_edge_segments() {
        let points = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut bytes = spine(
            &[triangle([0, 1, 2]), triangle([0, 2, 1])],
            Some(&[0, 1]),
            &points,
        );
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        let mesh = &ir.model.tessellations[0];
        assert_eq!(mesh.id.as_str(), "catia:standard:tessellation#0");
        assert_eq!(mesh.triangles(), vec![[0, 1, 2], [0, 2, 1]]);
        assert_eq!(mesh.feature_edges(), &[[0, 1]]);
        assert!(matches!(mesh.of, Meshed::Unresolved));
        assert_eq!(mesh.triangle_groups().len(), 2);
        assert_eq!(
            mesh.vertices()
                .iter()
                .map(|point| [point.x, point.y, point.z])
                .collect::<Vec<_>>(),
            vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]
        );
    }

    #[test]
    fn an_edge_sample_absent_from_the_triangles_keeps_its_segments() {
        let points = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [5.0, 0.0, 0.0],
        ];
        let mut bytes = spine(&[triangle([0, 1, 2])], Some(&[0, 3, 1]), &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        let mesh = &ir.model.tessellations[0];
        assert_eq!(mesh.vertices().len(), 4);
        assert_eq!(mesh.feature_edges(), &[[0, 3], [1, 3]]);
    }

    #[test]
    fn an_out_of_range_handle_omits_that_face_and_counts_it() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2]), triangle([0, 1, 9])], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangle_count(), 1);
        assert_eq!(report.losses.len(), 1);
        assert_eq!(
            report.losses[0].code,
            CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
        );
        assert!(report.losses[0].message.starts_with('1'));
    }

    #[test]
    fn strip_parity_follows_the_trim_expansion() {
        let mut packet = vec![0x01, 0x42, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
        packet.extend_from_slice(&4u16.to_be_bytes());
        for handle in [0u16, 1, 2, 3] {
            packet.extend_from_slice(&handle.to_be_bytes());
        }
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let mut bytes = spine(&[packet], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(
            ir.model.tessellations[0].triangles(),
            vec![[0, 1, 2], [2, 1, 3]]
        );
    }

    #[test]
    fn a_completed_motif_without_an_indexed_table_emits_nothing() {
        let mut packets = Vec::new();
        for handles in [[0u16, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]] {
            let mut packet = vec![0x01, 0x4a, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
            packet.extend_from_slice(&f32s(&[0.0, 0.0, 1.0]));
            packet.extend_from_slice(&4u16.to_be_bytes());
            for handle in handles {
                packet.extend_from_slice(&handle.to_be_bytes());
            }
            packets.push(packet);
        }
        let vertices: Vec<[f32; 3]> = (0..8u8).map(|index| [f32::from(index), 0.0, 0.0]).collect();
        let bytes = spine(&packets, None, &vertices);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert!(ir.model.tessellations.is_empty());
    }

    #[test]
    fn a_unique_face_group_keys_the_tessellation_to_its_body() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bytes = spine(&[triangle([0, 1, 2])], None, &points);
        bytes.extend_from_slice(&mode1(&points));
        let mut ir = CadIr::empty();
        let body = cadmpeg_ir::ids::BodyId::mint("catia:standard:body#0").expect("id");
        let region = cadmpeg_ir::ids::RegionId::mint("catia:standard:region#0").expect("id");
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:standard:shell#0").expect("id");
        let surface = cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("id");
        ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: body.clone(),
            kind: cadmpeg_ir::topology::BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
            region.clone(),
            body.clone(),
            Vec::new(),
        ));
        ir.geometry
            .shells
            .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
        ir.geometry.faces.push(cadmpeg_ir::topology::Face {
            id: cadmpeg_ir::ids::FaceId::mint("catia:standard:face#0").expect("id"),
            shell,
            surface,
            sense: cadmpeg_ir::topology::Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
        let mut report = report();
        attach(&bytes, &bytes, &mut ir, &mut report);
        let mesh = &ir.model.tessellations[0];
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:standard:body#0")
        );
        assert_eq!(mesh.of.faces().len(), 1);
        assert_eq!(
            mesh.triangle_groups()[0]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:standard:face#0")
        );
    }

    #[test]
    fn the_standard_fixture_gains_no_display_mesh() {
        let part = crate::test_support::test_container::standard_catpart();
        crate::test_support::with_service_context(|ctx| {
            let decoded =
                crate::decode::decode(ctx, cadmpeg_core::decode::View::over_retained(&part))
                    .expect("decode the standard fixture");
            assert!(decoded.ir.model.tessellations.is_empty());
            assert!(decoded.body.losses.iter().all(|loss| {
                loss.code != CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
            }));
        });
    }

    const CUBE: [[f32; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    const CUBE_EDGES: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    const CUBE_FACES: [[u8; 4]; 6] = [
        [0, 1, 2, 3],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [0, 3, 7, 4],
    ];

    const CUBE_FRAMES: [[f32; 3]; 6] = [
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
    ];

    fn cube_frame_handle_trim(normal: [f32; 3], handles: [u8; 4]) -> Vec<u8> {
        let mut record = vec![0x01, 0x4a, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
        record.extend_from_slice(&f32s(&normal));
        record.push(0x04);
        record.extend_from_slice(&handles);
        record
    }

    fn cube_point_run_streams(vis_order: &[usize; 8]) -> (Vec<u8>, Vec<u8>) {
        let mut main = Vec::new();
        for (handles, normal) in CUBE_FACES.into_iter().zip(CUBE_FRAMES) {
            let mapped = handles.map(|handle| {
                vis_order
                    .iter()
                    .position(|&corner| corner == usize::from(handle))
                    .map(|index| u8::try_from(index).expect("handle"))
                    .expect("corner")
            });
            main.extend(cube_frame_handle_trim(normal, mapped));
        }
        for _ in 0..6 {
            main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend_from_slice(&[0x01, 0x01, 0x0c]);
        for (start, end) in CUBE_EDGES {
            main.extend_from_slice(&[0x03, 0x02, 0x01]);
            main.extend_from_slice(&f32s(&CUBE[start]));
            main.extend_from_slice(&f32s(&CUBE[end]));
        }
        main.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        main.extend_from_slice(&[0x01, 0x06, 0x08]);
        for corner in CUBE {
            main.extend_from_slice(&[0x05, 0x08, 0x01]);
            main.extend_from_slice(&f32s(&corner));
        }
        let centers: [[f32; 3]; 6] = [
            [5.0, 5.0, 0.0],
            [5.0, 5.0, 10.0],
            [5.0, 0.0, 5.0],
            [10.0, 5.0, 5.0],
            [5.0, 10.0, 5.0],
            [0.0, 5.0, 5.0],
        ];
        let mut surfaces = Vec::new();
        for (index, center) in centers.into_iter().enumerate() {
            let tag = u32::try_from(index).unwrap_or(0).saturating_add(1);
            let mut record = vec![0; crate::layout::analytic_surface_plane::LEN];
            record[..4].copy_from_slice(&tag.to_le_bytes());
            record[4] = 0x02;
            record[5] = 0x00;
            record[6] = 0x33;
            record[7] = 0x32;
            record[48] = 0x01;
            let mut cursor = 32;
            for coordinate in center {
                record[cursor..cursor + 4].copy_from_slice(&coordinate.to_le_bytes());
                cursor += 4;
            }
            surfaces.extend(record);
        }
        (main, surfaces)
    }

    fn counted_mode1(points: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
        bytes.push(u8::try_from(points.len()).expect("count"));
        bytes.push(u8::try_from(points.len()).expect("count"));
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        for point in points {
            bytes.extend_from_slice(&f32s(point));
        }
        bytes
    }

    fn decode_point_run_mesh(vis_order: &[usize; 8]) -> cadmpeg_ir::codec::Decoded {
        let (mut main, surfaces) = cube_point_run_streams(vis_order);
        let points: Vec<[f32; 3]> = vis_order.iter().map(|&index| CUBE[index]).collect();
        main.extend_from_slice(&counted_mode1(&points));
        let file =
            crate::test_support::test_container::standard_catpart_from_streams(&main, &surfaces);
        crate::test_support::with_service_context(|ctx| {
            crate::decode::decode(ctx, cadmpeg_core::decode::View::over_retained(&file))
                .expect("decode the point-run fixture")
        })
    }

    fn assert_point_run_mesh_keys(decoded: &cadmpeg_ir::codec::Decoded) {
        assert_eq!(decoded.ir.geometry.faces.len(), 6);
        assert_eq!(decoded.ir.model.tessellations.len(), 1);
        let mesh = &decoded.ir.model.tessellations[0];
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:point_run:body#0")
        );
        assert_eq!(mesh.triangle_groups().len(), 6);
        let mut keyed = mesh
            .triangle_groups()
            .iter()
            .map(|group| {
                group
                    .face
                    .as_ref()
                    .map(cadmpeg_ir::ids::FaceId::as_str)
                    .expect("face")
                    .to_owned()
            })
            .collect::<Vec<_>>();
        keyed.sort();
        assert_eq!(
            keyed,
            [
                "catia:point_run:face#0",
                "catia:point_run:face#1",
                "catia:point_run:face#2",
                "catia:point_run:face#3",
                "catia:point_run:face#4",
                "catia:point_run:face#5",
            ]
        );
        assert!(decoded.body.losses.iter().all(|loss| {
            loss.code != CatiaLossCode::GeometryDisplayMeshFacesUnmapped.kind()
                && loss.code != CatiaLossCode::GeometryDisplayMeshTableUnreadable.kind()
        }));
    }

    #[test]
    fn a_point_run_solid_keys_its_display_mesh_to_its_faces() {
        let decoded = decode_point_run_mesh(&[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_point_run_mesh_keys(&decoded);
    }

    #[test]
    fn a_permuted_visualization_table_still_keys_point_run_faces_by_plane() {
        let decoded = decode_point_run_mesh(&[7, 6, 5, 4, 3, 2, 1, 0]);
        assert_point_run_mesh_keys(&decoded);
    }
}
