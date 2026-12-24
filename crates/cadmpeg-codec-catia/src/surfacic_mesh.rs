// SPDX-License-Identifier: Apache-2.0
//! Display tessellation from a visualization table and trim chain.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{
    Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};
use cadmpeg_ir::topology::Face;

use crate::display_mesh::TopologyIndex;
use crate::face_carrier::FaceCarrier;
use crate::families::standard::point_run::parse_count;
use crate::loss::CatiaLossCode;
use crate::surface_distance::{box_holds, point_box, solved_distance, vertex_rounding};
use crate::visualization_table::{TrimChain, VisualizationTable, VisualizationTables};

// resource-cap: MAX_VERTICES = 2
const MAX_VERTICES: usize = 2_000_000;
pub(crate) const INCIDENCE_MM: f64 = 1.0e-3;
const ZERO_AREA_SQUARED: f64 = 1.0e-24;
const VERTEX_RECORD: [u8; 3] = [0x05, 0x08, 0x01];
const VERTEX_TABLE: [u8; 2] = [0x01, 0x06];
const VERTEX_RECORD_BYTES: usize = 15;
pub(crate) const INDEX_CELL_MM: f64 = 1.0;
const E5_FACE: &str = "catia:e5:face#";

/// Emit one unresolved tessellation per visualization table that declares a
/// closed trim chain.
///
/// `source` supplied `tables` and holds the stored B-rep vertices.
///
/// A part that already holds a display tessellation keeps that mesh. The
/// stored B-rep vertices test the complete reading. The topology check and the
/// transferred faces each withhold only the mesh that fails. Returns whether
/// the tables of `source` were emitted or reported.
pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    tables: &VisualizationTables,
    source: &[u8],
    ir: &mut CadIr,
    report: &mut DecodeBody,
) -> Result<bool, cadmpeg_core::CodecError> {
    if !ir.model.tessellations.is_empty() {
        return Ok(false);
    }
    let mut unread = 0u64;
    let mut read = Vec::new();
    for (index, table) in tables.tables().iter().enumerate() {
        let Some(chain) = table.chains.first() else {
            unread += u64::from(table.declares_chain);
            continue;
        };
        if chain.packets.iter().all(Vec::is_empty) {
            continue;
        }
        match tessellation_from_chain(table, index, chain) {
            Some(tessellation) => read.push(tessellation),
            None => unread += 1,
        }
    }
    let held = if stored_vertices_on_mesh(source, &read) {
        meshes_hold_faces(ctx, ir, &read)?
    } else {
        vec![false; read.len()]
    };
    for (tessellation, held) in read.into_iter().zip(held) {
        if held && mesh_holds(&tessellation) {
            ir.model.tessellations.push(tessellation);
        } else {
            unread += 1;
        }
    }
    if unread > 0 {
        report.losses.push(
            CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable
                .note(format!(
                    "{unread} surfacic visualization tables admit no held display mesh"
                ))
                .with_count(unread),
        );
    }
    Ok(unread > 0 || !ir.model.tessellations.is_empty())
}

/// The display meshes that bind to the transferred faces of an E5 part.
pub(crate) struct E5Display {
    meshes: Vec<Tessellation>,
    /// Why chains that match transferred faces state no mesh.
    losses: Vec<LossNote>,
    /// Faces whose trim packet stores no triangle.
    undisplayed: usize,
    /// Whether each transferred body has its mesh.
    pub(crate) complete: bool,
}

impl E5Display {
    /// Add the meshes to `ir` and report how they are read. Returns whether the
    /// tables of the part are read or reported.
    pub(crate) fn emit(self, ir: &mut CadIr, report: &mut DecodeBody) -> bool {
        let settled = self.complete || !self.losses.is_empty() || !self.meshes.is_empty();
        report.losses.extend(self.losses);
        if !self.meshes.is_empty() {
            let count = u64_from_index(self.meshes.len());
            ir.model.tessellations.extend(self.meshes);
            let undisplayed = if self.undisplayed == 0 {
                String::new()
            } else {
                format!("; {} faces have no triangle in it", self.undisplayed)
            };
            report.losses.push(
                CatiaLossCode::GeometryDisplayMeshSurfacicFormAssumed
                    .note(format!(
                        "{count} body display meshes follow a closed surfacic visualization-point table{undisplayed}"
                    ))
                    .with_count(count),
            );
        }
        settled
    }
}

/// Read the display mesh of an E5 part whose trim chain has one packet per
/// transferred face, or whose tables each hold one packet for one face. A part
/// that already holds a display tessellation keeps that mesh.
pub(crate) fn read_e5(
    ctx: &DecodeContext<'_>,
    tables: &VisualizationTables,
    ir: &CadIr,
) -> Result<Option<E5Display>, cadmpeg_core::CodecError> {
    if !ir.model.tessellations.is_empty() {
        return Ok(None);
    }
    let Some(faces) = e5_faces(ir) else {
        return Ok(None);
    };
    let boxes = crate::compact_mesh::vertex_boxes(ir);
    let topology = TopologyIndex::new(ir);
    let read = read_e5_mesh(
        ctx,
        &read_e5_chains(tables.tables(), faces.len()),
        &topology,
        &faces,
        boxes.model,
    )?;
    let unread = match read {
        E5Mesh::Read(tessellation, shown) => match body_meshes(ir, &shown, *tessellation) {
            Some(meshes) => {
                return Ok(Some(E5Display {
                    complete: meshes.len() == ir.geometry.bodies.len(),
                    meshes,
                    losses: Vec::new(),
                    undisplayed: faces.len() - shown.len(),
                }))
            }
            None => Some(
                CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable
                    .note("1 surfacic face-mesh chain has a face without a body")
                    .with_count(1),
            ),
        },
        E5Mesh::Absent => None,
        E5Mesh::Unread(note) => Some(note),
    };
    let BodyMeshes {
        meshes,
        undisplayed,
        unread_chains,
    } = one_body_meshes(ctx, tables.tables(), (ir, &topology), &faces, &boxes)?;
    let complete = !meshes.is_empty() && meshes.len() == ir.geometry.bodies.len();
    let mut losses = Vec::from_iter(unread);
    if unread_chains > 0 && !meshes.is_empty() {
        losses.push(
            CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable
                .note(format!(
                    "{unread_chains} surfacic face-mesh chains match the face count of a body and give no body mesh"
                ))
                .with_count(unread_chains),
        );
    }
    Ok(Some(E5Display {
        meshes,
        losses,
        undisplayed,
        complete,
    }))
}

#[derive(Default)]
struct BodyMeshes {
    meshes: Vec<Tessellation>,
    /// Faces of the displayed bodies whose trim packet stores no triangle.
    undisplayed: usize,
    /// Chains that match the face count of a body and give no mesh.
    unread_chains: u64,
}

/// The display mesh of each body whose face count and box one mesh of the file
/// matches, for a result with several bodies.
fn one_body_meshes(
    ctx: &DecodeContext<'_>,
    tables: &[VisualizationTable],
    (ir, topology): (&CadIr, &TopologyIndex<'_>),
    faces: &[&Face],
    boxes: &crate::compact_mesh::VertexBoxes,
) -> Result<BodyMeshes, cadmpeg_core::decode::ResourceLimit> {
    let mut found = BodyMeshes::default();
    let Some(bodies) = faces_by_body(ir, faces).filter(|bodies| bodies.len() > 1) else {
        return Ok(found);
    };
    let mut chains = BTreeMap::new();
    let mut read_counts = BTreeSet::new();
    for (body, members) in &bodies {
        let stored = boxes.bodies.get(*body).copied();
        let owned: Vec<&Face> = members.iter().map(|&index| faces[index]).collect();
        let chains = chains
            .entry(owned.len())
            .or_insert_with(|| read_e5_chains(tables, owned.len()));
        let read = read_e5_mesh(ctx, chains, topology, &owned, stored)?;
        let id = TessellationId::mint(format!(
            "catia:surfacic:tessellation#{}",
            found.meshes.len()
        ));
        if let (E5Mesh::Read(tessellation, shown), Ok(id)) = (read, id) {
            let members: Vec<usize> = (0..shown.len()).collect();
            if let Some(mesh) = submesh(&tessellation, id, &members) {
                found.meshes.push(mesh.with_of(displays(body, &shown)));
                found.undisplayed += owned.len() - shown.len();
                read_counts.insert(owned.len());
            }
        }
    }
    found.unread_chains = chains
        .iter()
        .filter(|(face_count, _)| !read_counts.contains(face_count))
        .map(|(_, chains)| match chains {
            E5Chains::Absent => 0,
            E5Chains::Ambiguous(_, count) => *count,
            E5Chains::One(..) => 1,
        })
        .sum();
    Ok(found)
}

/// The surfacic mesh of one face count.
enum E5Chains {
    /// No chain, or several chains, have one packet per face.
    Absent,
    /// Several meshes match, and the text states the choice.
    Ambiguous(String, u64),
    /// Each triangle group is of the face with the index `face`.
    One(Box<Tessellation>, Vec<E5Group>),
}

struct E5Group {
    face: usize,
    sag: f32,
}

fn read_e5_chains(tables: &[VisualizationTable], face_count: usize) -> E5Chains {
    let mut chains = Vec::new();
    for table in tables {
        chains.extend(emit_e5_table(table, face_count));
    }
    if chains.iter().any(|(_, groups)| groups.len() == face_count) {
        chains.retain(|(_, groups)| groups.len() == face_count);
    }
    match chains.len() {
        0 => emit_e5_face_chains(tables, face_count),
        1 => chains
            .pop()
            .map_or(E5Chains::Absent, |(tessellation, groups)| {
                E5Chains::One(Box::new(tessellation), groups)
            }),
        _ => E5Chains::Absent,
    }
}

enum E5Mesh<'a> {
    Absent,
    Unread(LossNote),
    /// Triangle group `n` displays face `n` of the list.
    Read(Box<Tessellation>, Vec<&'a Face>),
}

fn read_e5_mesh<'a>(
    ctx: &DecodeContext<'_>,
    chains: &E5Chains,
    topology: &TopologyIndex<'_>,
    faces: &[&'a Face],
    stored: Option<[f64; 6]>,
) -> Result<E5Mesh<'a>, cadmpeg_core::decode::ResourceLimit> {
    let unread = |text: &str, count| {
        E5Mesh::Unread(
            CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable
                .note(text.to_owned())
                .with_count(count),
        )
    };
    let (tessellation, groups) = match chains {
        E5Chains::Absent => return Ok(E5Mesh::Absent),
        E5Chains::Ambiguous(text, count) => return Ok(unread(text, *count)),
        E5Chains::One(tessellation, groups) => (tessellation, groups),
    };
    let shown: Vec<&Face> = groups
        .iter()
        .filter_map(|group| faces.get(group.face).copied())
        .collect();
    let sags: Vec<f32> = groups.iter().map(|group| group.sag).collect();
    let Some(tessellation) = bind_e5_faces(&shown, tessellation) else {
        return Ok(unread(
            "1 surfacic face-mesh chain does not close on the decoded surfaces",
            1,
        ));
    };
    if !e5_mesh_agrees(ctx, topology, &shown, &tessellation, &sags, stored)? {
        return Ok(unread(
            "1 surfacic face-mesh chain leaves the decoded surfaces",
            1,
        ));
    }
    Ok(E5Mesh::Read(Box::new(tessellation), shown))
}

fn emit_e5_face_chains(tables: &[VisualizationTable], face_count: usize) -> E5Chains {
    if face_count < 2 || tables.len() != face_count {
        return E5Chains::Absent;
    }
    let mut parts = Vec::new();
    let mut groups = Vec::new();
    let mut sag = 0.0f32;
    for (face, table) in tables.iter().enumerate() {
        let mut found = emit_e5_table(table, 1);
        match found.len() {
            0 => return E5Chains::Absent,
            1 => {
                let Some((tessellation, part)) = found.pop() else {
                    return E5Chains::Absent;
                };
                for group in part {
                    sag = sag.max(group.sag);
                    groups.push(E5Group { face, ..group });
                }
                parts.push(tessellation);
            }
            _ => {
                let Some(chains) = u64::try_from(found.len()).ok() else {
                    return E5Chains::Absent;
                };
                return E5Chains::Ambiguous(
                    format!("{chains} closed one-packet chains share one surfacic face-mesh table"),
                    chains,
                );
            }
        }
    }
    match merge_e5_tessellations(&parts, sag) {
        Some(tessellation) => E5Chains::One(Box::new(tessellation), groups),
        None => E5Chains::Absent,
    }
}

fn merge_e5_tessellations(parts: &[Tessellation], sag: f32) -> Option<Tessellation> {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    let mut triangle_groups = Vec::new();
    for (ordinal, part) in parts.iter().enumerate() {
        let base = u32::try_from(positions.len()).ok()?;
        for vertex in part.vertices() {
            positions.push(vertex.get());
        }
        let start = triangles.len();
        for [a, b, c] in part.triangles() {
            triangles.push([
                a.checked_add(base)?,
                b.checked_add(base)?,
                c.checked_add(base)?,
            ]);
        }
        if triangles.len() == start {
            return None;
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
    let id = TessellationId::mint("catia:surfacic:tessellation#0".to_owned()).ok()?;
    let tessellation = Tessellation::new(id, mesh, Vec::new()).ok()?;
    let tessellation = tessellation
        .with_of(Meshed::Unresolved)
        .with_triangle_groups(triangle_groups)
        .ok()?;
    tessellation
        .with_chordal_deflection(Some(f64::from(sag)))
        .ok()
}

/// The record of a face of the E5 object stream.
pub(crate) fn e5_face_record_id(face: &Face) -> Option<u32> {
    face.id.as_str().strip_prefix(E5_FACE)?.parse().ok()
}

/// The transferred E5 faces in record order, when every face is an E5 face.
pub(crate) fn e5_faces(ir: &CadIr) -> Option<Vec<&Face>> {
    if ir.geometry.faces.is_empty() {
        return None;
    }
    if !ir
        .geometry
        .faces
        .iter()
        .all(|face| face.id.as_str().starts_with(E5_FACE))
    {
        return None;
    }
    let mut faces: Vec<&Face> = ir.geometry.faces.iter().collect();
    if faces.iter().any(|face| e5_face_record_id(face).is_none()) {
        return None;
    }
    faces.sort_by_key(|face| e5_face_record_id(face));
    Some(faces)
}

/// The meshes of the chains of `table` with one oriented trim packet for each
/// of `face_count` faces. An empty packet displays no triangle of its face and
/// has no group.
fn emit_e5_table(
    table: &VisualizationTable,
    face_count: usize,
) -> Vec<(Tessellation, Vec<E5Group>)> {
    table
        .chains
        .iter()
        .filter(|chain| {
            chain.packets.len() == face_count
                && chain.packets.iter().all(|triangles| oriented(triangles))
        })
        .filter_map(|chain| {
            let sag = chain.sag?;
            let shown = chain.packets.iter().enumerate();
            let groups = shown
                .filter(|(_, triangles)| !triangles.is_empty())
                .map(|(face, _)| E5Group { face, sag })
                .collect();
            Some((tessellation_from_chain(table, 0, chain)?, groups))
        })
        .collect()
}

fn bind_e5_faces(faces: &[&Face], tessellation: &Tessellation) -> Option<Tessellation> {
    let groups = tessellation.triangle_groups();
    if groups.len() != faces.len() {
        return None;
    }
    let mut triangle_groups = Vec::new();
    for (group, face) in groups.iter().zip(faces.iter()) {
        triangle_groups.push(
            TessellationTriangleGroup::new(None, group.triangles.clone())
                .with_face(face.id.clone()),
        );
    }
    tessellation
        .clone()
        .with_triangle_groups(triangle_groups)
        .ok()
}

/// The mesh of each body that owns one of `faces`. Group `n` of `tessellation`
/// covers face `n`.
fn body_meshes(
    ir: &CadIr,
    faces: &[&Face],
    tessellation: Tessellation,
) -> Option<Vec<Tessellation>> {
    let bodies = faces_by_body(ir, faces)?;
    if let [(body, _)] = bodies.as_slice() {
        return Some(vec![tessellation.with_of(displays(body, faces))]);
    }
    let mut meshes = Vec::new();
    for (ordinal, (body, members)) in bodies.iter().enumerate() {
        let id = TessellationId::mint(format!("catia:surfacic:tessellation#{ordinal}")).ok()?;
        let owned: Vec<&Face> = members.iter().map(|&index| faces[index]).collect();
        meshes.push(submesh(&tessellation, id, members)?.with_of(displays(body, &owned)));
    }
    Some(meshes)
}

fn displays(body: &BodyId, faces: &[&Face]) -> Meshed {
    Meshed::Body {
        body: body.clone(),
        faces: faces.iter().map(|face| face.id.clone()).collect(),
    }
}

/// The bodies that own `faces`, each with the indices of its faces.
fn faces_by_body<'a>(ir: &'a CadIr, faces: &[&Face]) -> Option<Vec<(&'a BodyId, Vec<usize>)>> {
    let topology = TopologyIndex::new(ir);
    let mut bodies: Vec<(&BodyId, Vec<usize>)> = Vec::new();
    for (index, face) in faces.iter().enumerate() {
        let owner = topology.body(face)?;
        match bodies.iter_mut().find(|(body, _)| *body == owner) {
            Some((_, members)) => members.push(index),
            None => bodies.push((owner, vec![index])),
        }
    }
    Some(bodies)
}

/// The triangle groups `members` of `tessellation` and the vertices they use.
fn submesh(
    tessellation: &Tessellation,
    id: TessellationId,
    members: &[usize],
) -> Option<Tessellation> {
    let vertices = tessellation.vertices();
    let triangles = tessellation.triangles();
    let mut slots = BTreeMap::new();
    let mut positions = Vec::new();
    let mut kept = Vec::new();
    let mut groups = Vec::new();
    for &member in members {
        let group = tessellation.triangle_groups().get(member)?;
        let mut ordinals = Vec::new();
        for &ordinal in &group.triangles {
            let mut triangle = *triangles.get(usize::try_from(ordinal).ok()?)?;
            for corner in &mut triangle {
                let stored = *corner;
                *corner = if let Some(&slot) = slots.get(&stored) {
                    slot
                } else {
                    let slot = u32::try_from(positions.len()).ok()?;
                    positions.push(vertices.get(usize::try_from(stored).ok()?)?.get());
                    slots.insert(stored, slot);
                    slot
                };
            }
            ordinals.push(u32::try_from(kept.len()).ok()?);
            kept.push(triangle);
        }
        groups.push(TessellationTriangleGroup {
            triangles: ordinals,
            ..group.clone()
        });
    }
    let mesh = TessellationMesh::from_list_lanes(positions, kept, None).ok()?;
    Tessellation::new(id, mesh, Vec::new())
        .ok()?
        .with_admitted_chordal_deflection(tessellation.chordal_deflection())
        .with_triangle_groups(groups)
        .ok()
}

fn e5_mesh_agrees(
    ctx: &DecodeContext<'_>,
    topology: &TopologyIndex<'_>,
    faces: &[&Face],
    tessellation: &Tessellation,
    sags: &[f32],
    stored: Option<[f64; 6]>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if sags.len() != faces.len() {
        return Ok(false);
    }
    let Some(box_sag) = sags.iter().copied().reduce(f32::max) else {
        return Ok(false);
    };
    let box_sag = f64::from(box_sag);
    let vertices: Vec<Point3> = tessellation
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    let Some(mesh_box) = point_box(&vertices) else {
        return Ok(false);
    };
    if stored.is_some_and(|stored| !box_holds(mesh_box, stored, box_sag)) {
        return Ok(false);
    }
    let groups = tessellation.triangle_groups();
    if groups.len() != faces.len() {
        return Ok(false);
    }
    let triangles = tessellation.triangles();
    for ((group, face), sag) in groups.iter().zip(faces.iter()).zip(sags.iter()) {
        let sag = f64::from(*sag);
        let Some(surface) = topology.surface(face) else {
            return Ok(false);
        };
        let carrier = FaceCarrier::new(ctx, topology, surface)?;
        let mut parameters = None;
        let mut tested = BTreeSet::new();
        for ordinal in &group.triangles {
            let Some(triangle) = usize::try_from(*ordinal)
                .ok()
                .and_then(|ordinal| triangles.get(ordinal))
            else {
                return Ok(false);
            };
            for index in triangle {
                if !tested.insert(*index) {
                    continue;
                }
                let Some(vertex) = usize::try_from(*index)
                    .ok()
                    .and_then(|index| vertices.get(index))
                else {
                    return Ok(false);
                };
                let allowance = sag + vertex_rounding(*vertex);
                if !carrier.holds(ctx, *vertex, allowance, &mut parameters)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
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

fn tessellation_from_chain(
    table: &VisualizationTable,
    index: usize,
    chain: &TrimChain,
) -> Option<Tessellation> {
    let groups = &chain.packets;
    let mut used = BTreeSet::new();
    for group in groups {
        for triangle in group {
            used.extend(triangle.iter().copied());
        }
    }
    let mut index_of = BTreeMap::new();
    let mut positions = Vec::new();
    for rank in used {
        let point = *table.rows.get(usize::try_from(rank).ok()?)?;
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
    let id = TessellationId::mint(format!("catia:surfacic:tessellation#{index}")).ok()?;
    let tessellation = Tessellation::new(id, mesh, Vec::new()).ok()?;
    let tessellation = tessellation
        .with_of(Meshed::Unresolved)
        .with_triangle_groups(triangle_groups)
        .ok()?;
    tessellation
        .with_chordal_deflection(chain.sag.map(f64::from))
        .ok()
}

fn mesh_holds(tessellation: &Tessellation) -> bool {
    let vertices: Vec<Point3> = tessellation
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    let triangles = tessellation.triangles();
    if vertices.is_empty() || triangles.is_empty() {
        return false;
    }
    let mut directed = BTreeMap::<(u32, u32), u32>::new();
    let mut undirected = BTreeMap::<(u32, u32), u32>::new();
    for [a, b, c] in triangles {
        if a == b || b == c || a == c {
            return false;
        }
        let (Ok(ai), Ok(bi), Ok(ci)) = (usize::try_from(a), usize::try_from(b), usize::try_from(c))
        else {
            return false;
        };
        let (Some(pa), Some(pb), Some(pc)) = (vertices.get(ai), vertices.get(bi), vertices.get(ci))
        else {
            return false;
        };
        let ux = pb.x - pa.x;
        let uy = pb.y - pa.y;
        let uz = pb.z - pa.z;
        let vx = pc.x - pa.x;
        let vy = pc.y - pa.y;
        let vz = pc.z - pa.z;
        let nx = uy.mul_add(vz, -(uz * vy));
        let ny = uz.mul_add(vx, -(ux * vz));
        let nz = ux.mul_add(vy, -(uy * vx));
        if nx.mul_add(nx, ny.mul_add(ny, nz * nz)) <= ZERO_AREA_SQUARED {
            return false;
        }
        for (left, right) in [(a, b), (b, c), (c, a)] {
            let directed_count = directed.entry((left, right)).or_insert(0);
            *directed_count = match directed_count.checked_add(1) {
                Some(next) => next,
                None => return false,
            };
            if *directed_count > 1 {
                return false;
            }
            let key = if left < right {
                (left, right)
            } else {
                (right, left)
            };
            let undirected_count = undirected.entry(key).or_insert(0);
            *undirected_count = match undirected_count.checked_add(1) {
                Some(next) => next,
                None => return false,
            };
            if *undirected_count > 2 {
                return false;
            }
        }
    }
    true
}

/// Whether each mesh displays the transferred faces it covers.
///
/// A face names the triangle groups that contain every one of its loop
/// vertices. One of those groups lies on the face's analytic surface. When
/// none does, the meshes of those groups fail. A face with fewer than three
/// distinct loop vertices, or with a carrier other than an analytic surface,
/// is not evidence.
fn meshes_hold_faces(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    meshes: &[Tessellation],
) -> Result<Vec<bool>, cadmpeg_core::decode::ResourceLimit> {
    let mut holds = vec![true; meshes.len()];
    if ir.geometry.faces.is_empty() {
        return Ok(holds);
    }
    let mut points: Vec<Point3> = Vec::new();
    let mut groups: Vec<(usize, BTreeSet<usize>)> = Vec::new();
    let mut groups_at: Vec<Vec<usize>> = Vec::new();
    for (mesh, tessellation) in meshes.iter().enumerate() {
        let base = points.len();
        points.extend(
            tessellation
                .vertices()
                .into_iter()
                .map(cadmpeg_ir::units::FinitePoint3::get),
        );
        groups_at.resize(points.len(), Vec::new());
        let triangles = tessellation.triangles();
        for group in tessellation.triangle_groups() {
            let used: BTreeSet<usize> = group
                .triangles
                .iter()
                .filter_map(|ordinal| triangles.get(usize::try_from(*ordinal).ok()?))
                .flatten()
                .filter_map(|index| base.checked_add(usize::try_from(*index).ok()?))
                .collect();
            for &at in &used {
                groups_at[at].push(groups.len());
            }
            groups.push((mesh, used));
        }
    }
    let index = MeshIndex::new(&points);
    let topology = TopologyIndex::new(ir);
    for face in &ir.geometry.faces {
        let Some(surface) = topology
            .surface(face)
            .and_then(SurfaceGeometry::solved)
            .filter(|solved| is_analytic(solved))
        else {
            continue;
        };
        let Some(corners) = topology.loop_vertices(face) else {
            continue;
        };
        if !has_three_distinct(&corners) {
            continue;
        }
        let mut candidates: Option<BTreeSet<usize>> = None;
        for corner in corners {
            let here: BTreeSet<usize> = index
                .within(corner, INCIDENCE_MM)
                .into_iter()
                .flat_map(|at| groups_at[at].iter().copied())
                .collect();
            candidates = Some(match candidates {
                Some(kept) => kept.intersection(&here).copied().collect(),
                None => here,
            });
        }
        let candidates = candidates.unwrap_or_default();
        let mut displayed = candidates.is_empty();
        for &group in &candidates {
            if points_on_surface(ctx, surface, groups[group].1.iter().map(|&at| points[at]))? {
                displayed = true;
                break;
            }
        }
        if !displayed {
            for group in candidates {
                holds[groups[group].0] = false;
            }
        }
    }
    Ok(holds)
}

const fn is_analytic(solved: &SolvedSurfaceGeometry) -> bool {
    matches!(
        solved,
        SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_)
    )
}

/// Whether three points are far enough apart to name three mesh vertices. Two
/// points at most twice the incidence apart can name one mesh vertex.
fn has_three_distinct(points: &[Point3]) -> bool {
    let mut distinct: Vec<Point3> = Vec::new();
    for point in points {
        if distinct
            .iter()
            .all(|kept| kept.distance(*point) > 2.0 * INCIDENCE_MM)
        {
            distinct.push(*point);
        }
        if distinct.len() == 3 {
            return true;
        }
    }
    false
}

fn points_on_surface(
    ctx: &DecodeContext<'_>,
    surface: &SolvedSurfaceGeometry,
    points: impl Iterator<Item = Point3>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    for point in points {
        let allowance = INCIDENCE_MM + vertex_rounding(point);
        if analytic_distance(ctx, surface, point)?.is_none_or(|distance| distance > allowance) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Distance of `point` from a surface that has a closed-form inverse.
pub(crate) fn analytic_distance(
    ctx: &DecodeContext<'_>,
    solved: &SolvedSurfaceGeometry,
    point: Point3,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    match solved {
        SolvedSurfaceGeometry::Plane(plane) => Ok(plane_distance(plane, point)),
        SolvedSurfaceGeometry::Cylinder(cylinder) => Ok(cylinder_distance(cylinder, point)),
        SolvedSurfaceGeometry::Sphere(sphere) => Ok(sphere_distance(sphere, point)),
        SolvedSurfaceGeometry::Torus(torus) => Ok(torus_distance(torus, point)),
        SolvedSurfaceGeometry::Cone(cone) if cone.ratio().get() == 1.0 => {
            if let Some(distance) = circular_cone_distance(cone, point) {
                Ok(Some(distance))
            } else {
                solved_distance(ctx, solved, point)
            }
        }
        SolvedSurfaceGeometry::Cone(_) | SolvedSurfaceGeometry::Transformed(_) => {
            solved_distance(ctx, solved, point)
        }
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => Ok(None),
    }
}

fn plane_distance(
    plane: &cadmpeg_ir::geometry::analytic::PlaneSurface,
    point: Point3,
) -> Option<f64> {
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    let distance = point.vector_from(origin).dot(normal).abs();
    distance.is_finite().then_some(distance)
}

fn axis_height_radial(
    origin: Point3,
    axis: cadmpeg_ir::math::Vector3,
    point: Point3,
) -> (f64, f64) {
    let offset = point.vector_from(origin);
    let height = offset.dot(axis);
    let radial = cadmpeg_ir::math::Vector3::new(
        offset.x - height * axis.x,
        offset.y - height * axis.y,
        offset.z - height * axis.z,
    )
    .norm();
    (height, radial)
}

fn cylinder_distance(
    cylinder: &cadmpeg_ir::geometry::analytic::CylinderSurface,
    point: Point3,
) -> Option<f64> {
    let (_, radial) = axis_height_radial(
        cylinder.origin().get(),
        *cylinder.frame().axis().as_raw(),
        point,
    );
    let distance = (radial - cylinder.radius().get()).abs();
    distance.is_finite().then_some(distance)
}

fn sphere_distance(
    sphere: &cadmpeg_ir::geometry::analytic::SphereSurface,
    point: Point3,
) -> Option<f64> {
    let distance = (point.distance(sphere.center().get()) - sphere.radius().get().abs()).abs();
    distance.is_finite().then_some(distance)
}

fn torus_distance(
    torus: &cadmpeg_ir::geometry::analytic::TorusSurface,
    point: Point3,
) -> Option<f64> {
    let (height, radial) =
        axis_height_radial(torus.center().get(), *torus.frame().axis().as_raw(), point);
    let (major, minor) = (torus.major_radius().get(), torus.minor_radius().get().abs());
    // A tube wider than the ring has an inner sheet across the axis.
    let distance = [radial - major, radial + major]
        .map(|arm| (arm.hypot(height) - minor).abs())
        .into_iter()
        .fold(f64::INFINITY, f64::min);
    distance.is_finite().then_some(distance)
}

fn circular_cone_distance(
    cone: &cadmpeg_ir::geometry::analytic::ConeSurface,
    point: Point3,
) -> Option<f64> {
    let half = cone.half_angle().get();
    let tangent = half.tan();
    if !tangent.is_finite() {
        return None;
    }
    let (height, radial) =
        axis_height_radial(cone.origin().get(), *cone.frame().axis().as_raw(), point);
    let section = (cone.radius().get() + height * tangent).abs();
    let distance = (radial - section).abs() * half.cos().abs();
    distance.is_finite().then_some(distance)
}

fn stored_vertices_on_mesh(main: &[u8], tessellations: &[Tessellation]) -> bool {
    let stored = counted_brep_vertices(main);
    if stored.is_empty() {
        return true;
    }
    if tessellations.is_empty() {
        return false;
    }
    let mut mesh = Vec::new();
    for tessellation in tessellations {
        mesh.extend(
            tessellation
                .vertices()
                .into_iter()
                .map(cadmpeg_ir::units::FinitePoint3::get),
        );
    }
    if mesh.is_empty() {
        return false;
    }
    let index = MeshIndex::new(&mesh);
    stored
        .iter()
        .all(|vertex| !index.within(*vertex, INCIDENCE_MM).is_empty())
}

fn counted_brep_vertices(main: &[u8]) -> Vec<Point3> {
    let mut points = Vec::new();
    let mut pos = 0usize;
    while let Some(next) = pos.checked_add(2) {
        if next > main.len() {
            break;
        }
        let step = || pos.checked_add(1);
        if main.get(pos..next) != Some(&VERTEX_TABLE) {
            let Some(step) = step() else {
                break;
            };
            pos = step;
            continue;
        }
        let mut cursor = next;
        let Some(count) = parse_count(main, &mut cursor) else {
            let Some(step) = step() else {
                break;
            };
            pos = step;
            continue;
        };
        if count == 0 || count > MAX_VERTICES {
            let Some(step) = step() else {
                break;
            };
            pos = step;
            continue;
        }
        let Some(bytes) = count.checked_mul(VERTEX_RECORD_BYTES) else {
            break;
        };
        let Some(end) = cursor.checked_add(bytes) else {
            break;
        };
        let Some(records) = main.get(cursor..end) else {
            let Some(step) = step() else {
                break;
            };
            pos = step;
            continue;
        };
        let mut table = Vec::new();
        let mut closed = true;
        for record in records.chunks_exact(VERTEX_RECORD_BYTES) {
            if record.get(..3) != Some(&VERTEX_RECORD) {
                closed = false;
                break;
            }
            let (Some(x), Some(y), Some(z)) = (
                View::f32_le_at(record, 3),
                View::f32_le_at(record, 7),
                View::f32_le_at(record, 11),
            ) else {
                closed = false;
                break;
            };
            if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                closed = false;
                break;
            }
            table.push(Point3::new(f64::from(x), f64::from(y), f64::from(z)));
        }
        if closed && table.len() == count {
            points.extend(table);
            pos = end;
        } else {
            let Some(step) = step() else {
                break;
            };
            pos = step;
        }
    }
    points
}

pub(crate) struct MeshIndex<'a> {
    points: Cow<'a, [Point3]>,
    /// The points by their cell, in the order of the cells.
    cells: Vec<((i64, i64, i64), usize)>,
}

impl<'a> MeshIndex<'a> {
    pub(crate) fn new(points: impl Into<Cow<'a, [Point3]>>) -> Self {
        let points = points.into();
        let mut cells = points
            .iter()
            .enumerate()
            .map(|(index, &point)| (cell_of(point), index))
            .collect::<Vec<_>>();
        cells.sort_unstable();
        Self { points, cells }
    }

    pub(crate) fn point(&self, at: usize) -> Point3 {
        self.points[at]
    }

    /// Points at most `radius` from `query`. `radius` is at most one cell.
    pub(crate) fn within(&self, query: Point3, radius: f64) -> Vec<usize> {
        self.around(query, radius)
            .filter(|&at| self.points[at].distance(query) <= radius)
            .collect()
    }

    /// The points of the cells that hold the points at most `radius` from
    /// `query`.
    pub(crate) fn around(&self, query: Point3, radius: f64) -> impl Iterator<Item = usize> + '_ {
        let (low, high) = (
            cell_of(Point3::new(
                query.x - radius,
                query.y - radius,
                query.z - radius,
            )),
            cell_of(Point3::new(
                query.x + radius,
                query.y + radius,
                query.z + radius,
            )),
        );
        (low.0..=high.0)
            .flat_map(move |x| (low.1..=high.1).map(move |y| (x, y)))
            .flat_map(move |(x, y)| (low.2..=high.2).map(move |z| (x, y, z)))
            .flat_map(|cell| {
                let first = self.cells.partition_point(|(key, _)| *key < cell);
                let sites = self.cells[first..].iter();
                sites
                    .take_while(move |(key, _)| *key == cell)
                    .map(|&(_, at)| at)
            })
    }
}

fn cell_of(point: Point3) -> (i64, i64, i64) {
    (
        cell_coord(point.x),
        cell_coord(point.y),
        cell_coord(point.z),
    )
}

fn cell_coord(value: f64) -> i64 {
    cadmpeg_core::convert::truncate_f64_to_i64((value / INDEX_CELL_MM).floor()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{
        analytic_distance, attach, points_on_surface, read_e5, Point3, SolvedSurfaceGeometry,
        INCIDENCE_MM,
    };
    use crate::families::standard::trim_packet::handle_width;
    use crate::visualization_table::VisualizationTables;
    use cadmpeg_ir::codec::DecodeBody;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::report::decode::DecodeTransfer;

    use crate::loss::CatiaLossCode;

    #[test]
    fn a_cone_measures_points_at_and_behind_its_apex() {
        let cone = SolvedSurfaceGeometry::Cone(
            cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                1.0,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
            .expect("cone"),
        );
        for (point, expected) in [
            (Point3::new(0.0, 0.0, -1.0), 0.0),
            (Point3::new(0.0, 0.0, 0.0), std::f64::consts::FRAC_1_SQRT_2),
            (Point3::new(2.0, 0.0, 1.0), 0.0),
            (Point3::new(1.0, 0.0, -2.0), 0.0),
        ] {
            let distance = crate::test_support::with_service_context(|ctx| {
                analytic_distance(ctx, &cone, point)
            })
            .expect("measure")
            .expect("distance");
            assert!((distance - expected).abs() <= 1e-12, "{point:?}");
        }
    }

    #[test]
    fn a_torus_wider_than_its_ring_measures_both_sheets() {
        let torus = SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                2.0,
                5.0,
            )
            .expect("torus"),
        );
        for (point, expected) in [
            (Point3::new(7.0, 0.0, 0.0), 0.0),
            (Point3::new(3.0, 0.0, 0.0), 0.0),
            (Point3::new(1.0, 0.0, 4.0), 0.0),
            (Point3::new(3.5, 0.0, 0.0), 0.5),
        ] {
            let distance = crate::test_support::with_service_context(|ctx| {
                analytic_distance(ctx, &torus, point)
            })
            .expect("measure")
            .expect("distance");
            assert!((distance - expected).abs() <= 1e-12, "{point:?}");
        }
    }

    fn report() -> DecodeBody {
        DecodeBody::new(DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ))
    }

    fn attach_bytes(bytes: &[u8], ir: &mut CadIr, report: &mut DecodeBody) {
        attach_route(bytes, ir, report, false);
    }

    fn attach_e5_bytes(bytes: &[u8], ir: &mut CadIr, report: &mut DecodeBody) -> bool {
        attach_route(bytes, ir, report, true)
    }

    fn attach_route(bytes: &[u8], ir: &mut CadIr, report: &mut DecodeBody, e5: bool) -> bool {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(bytes, &arena, &policy)
            .expect("synthetic surfacic mesh");
        let tables = VisualizationTables::read(bytes);
        if e5 {
            read_e5(&ctx, &tables, ir)
                .expect("E5 display")
                .is_some_and(|display| display.emit(ir, report))
        } else {
            attach(&ctx, &tables, bytes, ir, report).expect("surfacic attach")
        }
    }

    fn brep_table(points: &[[f32; 3]]) -> Vec<u8> {
        let count = u8::try_from(points.len()).expect("synthetic vertex count");
        let mut bytes = vec![0x01, 0x06, count];
        for point in points {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            for value in point {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }

    fn plane_z() -> cadmpeg_ir::geometry::Surface {
        cadmpeg_ir::geometry::Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface id"),
            geometry: cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                ),
            ),
            source_object: None,
        }
    }

    fn counted_table(points: &[[f32; 3]]) -> Vec<u8> {
        let count = u8::try_from(points.len()).expect("synthetic table count");
        let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, count, 0];
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        for point in points {
            for value in point {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }

    fn one_triangle() -> Vec<u8> {
        let mut bytes = counted_table(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        bytes
    }

    #[test]
    fn a_table_and_trim_chain_emit_one_triangle() {
        let bytes = one_triangle();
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
    fn an_existing_display_mesh_blocks_a_second_surfacic_mesh() {
        let bytes = one_triangle();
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
    fn a_handle_outside_the_table_charges_a_loss_and_emits_no_mesh() {
        let mut bytes = one_triangle();
        let last = bytes.len() - 1;
        bytes[last] = 0x09;
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind()
        }));
    }

    #[test]
    fn a_closed_table_without_a_trim_chain_charges_no_loss() {
        let bytes = counted_table(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.is_empty());
    }

    #[test]
    fn stored_vertices_on_the_mesh_keep_the_tessellation() {
        let mut bytes = one_triangle();
        bytes.extend_from_slice(&brep_table(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
        ]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
    }

    #[test]
    fn a_stored_vertex_off_the_mesh_charges_a_loss_and_emits_no_mesh() {
        let mut bytes = one_triangle();
        bytes.extend_from_slice(&brep_table(&[[0.0, 0.0, 0.0], [4.0, 4.0, 4.0]]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind()
        }));
    }

    /// A face on the plane `z = 0` whose one ring passes through `corners`.
    fn add_plane_face(ir: &mut CadIr, corners: &[[f64; 3]]) {
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:test:shell#0").expect("shell id");
        let face = cadmpeg_ir::ids::FaceId::mint("catia:test:face#0").expect("face id");
        let ring = cadmpeg_ir::ids::LoopId::mint("catia:test:loop#0").expect("loop id");
        let surface = plane_z();
        let vertex = |index: usize| {
            cadmpeg_ir::ids::VertexId::mint(format!("catia:test:vertex#{index}"))
                .expect("vertex id")
        };
        let mut coedges = Vec::new();
        for (index, corner) in corners.iter().enumerate() {
            let point = cadmpeg_ir::ids::PointId::mint(format!("catia:test:point#{index}"))
                .expect("point id");
            let edge =
                cadmpeg_ir::ids::EdgeId::mint(format!("catia:test:edge#{index}")).expect("edge id");
            let coedge = cadmpeg_ir::ids::CoedgeId::mint(format!("catia:test:coedge#{index}"))
                .expect("coedge id");
            ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
                point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                    corner[0], corner[1], corner[2],
                ))
                .expect("finite"),
                None,
            ));
            ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
                id: vertex(index),
                point,
                tolerance: None,
            });
            ir.geometry.edges.push(cadmpeg_ir::topology::Edge {
                id: edge.clone(),
                carrier: cadmpeg_ir::topology::EdgeCarrier::Free,
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    vertex(index),
                    vertex((index + 1) % corners.len()),
                )),
                tolerance: None,
            });
            ir.geometry.coedges.push(cadmpeg_ir::topology::Coedge {
                id: coedge.clone(),
                owner_loop: ring.clone(),
                edge,
                radial_next: coedge.clone(),
                sense: cadmpeg_ir::topology::Sense::Forward,
                pcurves: Vec::new(),
                use_curve: None,
            });
            coedges.push(coedge);
        }
        ir.geometry.loops.push(cadmpeg_ir::topology::Loop {
            id: ring.clone(),
            face: face.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).expect("ring"),
            ),
        });
        ir.geometry.faces.push(cadmpeg_ir::topology::Face {
            id: face,
            shell,
            surface: surface.id.clone(),
            sense: cadmpeg_ir::topology::Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::Unspecified { loops: vec![ring] },
            name: None,
            color: None,
            tolerance: None,
        });
        ir.geometry.surfaces.push(surface);
    }

    /// The triangles of a square with corners `0..4` and one inner point `4`.
    fn square_with_inner_point(inner_z: f32) -> Vec<u8> {
        let mut bytes = counted_table(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [5.0, 5.0, inner_z],
        ]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[0x01, 0x41, 0x04, 0xff, 0x0c, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&[0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4]);
        bytes
    }

    const SQUARE: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];

    #[test]
    fn the_side_of_a_thin_sheet_has_two_distinct_corners() {
        let side = |thickness: f64| {
            [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(5.0, 0.0, 0.0),
                Point3::new(5.0, 0.0, thickness),
                Point3::new(0.0, 0.0, thickness),
            ]
        };
        assert!(!super::has_three_distinct(&side(1.5 * INCIDENCE_MM)));
        assert!(super::has_three_distinct(&side(3.0 * INCIDENCE_MM)));
    }

    #[test]
    fn a_group_that_holds_a_face_boundary_and_leaves_its_surface_emits_no_mesh() {
        let mut ir = CadIr::empty();
        add_plane_face(&mut ir, &SQUARE);
        let mut losses = report();
        attach_bytes(&square_with_inner_point(3.0), &mut ir, &mut losses);
        assert!(ir.model.tessellations.is_empty());
        assert!(losses.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind()
        }));

        let mut losses = report();
        attach_bytes(&square_with_inner_point(0.0), &mut ir, &mut losses);
        assert!(losses.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
    }

    #[test]
    fn a_group_with_most_vertices_on_the_carrier_of_another_face_keeps_its_mesh() {
        let mut ir = CadIr::empty();
        add_plane_face(
            &mut ir,
            &[[20.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 10.0, 0.0]],
        );
        let mut losses = report();
        attach_bytes(&square_with_inner_point(3.0), &mut ir, &mut losses);
        assert!(losses.losses.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
    }

    #[test]
    fn a_failed_topology_withholds_only_its_own_mesh() {
        let mut bytes = one_triangle();
        bytes.extend_from_slice(&counted_table(&[
            [0.0, 0.0, 9.0],
            [10.0, 0.0, 9.0],
            [0.0, 10.0, 9.0],
            [10.0, 10.0, 9.0],
        ]));
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x02]);
        for handles in [[0u8, 1, 2], [0, 1, 3]] {
            bytes.extend_from_slice(&[0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00]);
            bytes.extend_from_slice(&handles);
        }
        bytes.extend_from_slice(&brep_table(&[[0.0, 0.0, 0.0], [10.0, 10.0, 9.0]]));
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert_eq!(ir.model.tessellations[0].triangles().len(), 1);
        assert_eq!(report.losses.len(), 1);
        assert_eq!(report.losses[0].count, Some(1));
    }

    #[test]
    fn an_empty_packet_keeps_its_place_in_the_chain() {
        let normal: Vec<u8> = [0.0f32, 0.0, 1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        for (kind, frame) in [(0x40u8, &[][..]), (0x48, normal.as_slice())] {
            let mut bytes = counted_table(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
            bytes.extend_from_slice(&0.2f32.to_le_bytes());
            bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x02]);
            bytes.extend_from_slice(&[0x01, kind, 0xff, 0x00, 0x00, 0x00, 0x00]);
            bytes.extend_from_slice(frame);
            bytes.extend_from_slice(&[
                0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
            ]);
            let mut ir = CadIr::empty();
            let mut report = report();
            attach_bytes(&bytes, &mut ir, &mut report);
            assert!(report.losses.is_empty());
            let groups = ir.model.tessellations[0].triangle_groups();
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].source_id.as_deref(), Some("1"));
        }
    }

    #[test]
    fn a_chain_of_empty_packets_displays_nothing_and_charges_no_loss() {
        let mut bytes = counted_table(&[[0.0, 0.0, 0.0]]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[0x01, 0x40, 0xff, 0x00, 0x00, 0x00, 0x00]);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.is_empty());
    }

    #[test]
    fn the_entry_count_selects_the_handle_width() {
        assert_eq!(
            [1, 255, 256, 65_535, 65_536].map(handle_width),
            [1, 1, 2, 2, 3]
        );
    }

    #[test]
    fn a_table_past_the_u16_range_reads_three_byte_handles() {
        // A mode-0 table whose first three rows are distinct and whose other
        // rows repeat the third. The third handle is 0x000102: in reversed byte
        // order it is past the end of the table.
        let entries = 65_537u32;
        let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, 0xff];
        bytes.extend_from_slice(&entries.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00]);
        bytes.push(0b0100_0000);
        bytes.resize(bytes.len() + 16_384, 0b0101_0101);
        bytes.push(9);
        for value in [0.0f32, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 1, 2]);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.is_empty());
        let vertices: Vec<_> = ir.model.tessellations[0]
            .vertices()
            .into_iter()
            .map(cadmpeg_ir::units::FinitePoint3::get)
            .collect();
        assert_eq!(
            vertices,
            [
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Point3::new(10.0, 0.0, 0.0),
                cadmpeg_ir::math::Point3::new(0.0, 10.0, 0.0),
            ]
        );
        assert_eq!(ir.model.tessellations[0].triangles(), [[0, 1, 2]]);
    }

    #[test]
    fn a_shared_directed_edge_charges_a_loss_and_emits_no_mesh() {
        let mut bytes = counted_table(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
        ]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x02]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x03,
        ]);
        let mut ir = CadIr::empty();
        let mut report = report();
        attach_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind()
        }));
    }

    fn e5_part(z: f64) -> CadIr {
        let mut ir = CadIr::empty();
        let body = cadmpeg_ir::ids::BodyId::mint("catia:e5:body#1").expect("body");
        let region = cadmpeg_ir::ids::RegionId::mint("catia:e5:region#0-0").expect("region");
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:e5:shell#0-0").expect("shell");
        let surface = cadmpeg_ir::ids::SurfaceId::mint("catia:test:surface#0").expect("surface");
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
            body,
            vec![shell.clone()],
        ));
        ir.geometry
            .shells
            .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: surface.clone(),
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
        });
        ir.geometry.faces.push(cadmpeg_ir::topology::Face {
            id: cadmpeg_ir::ids::FaceId::mint("catia:e5:face#2").expect("face"),
            shell,
            surface,
            sense: cadmpeg_ir::topology::Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(
                Vec::<cadmpeg_ir::ids::LoopId>::new(),
            ),
            name: None,
            color: None,
            tolerance: None,
        });
        let point = cadmpeg_ir::ids::PointId::mint("catia:e5:p#0").expect("point");
        ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
            point.clone(),
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, z))
                .expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
            id: cadmpeg_ir::ids::VertexId::mint("catia:e5:v#0").expect("vertex"),
            point,
            tolerance: None,
        });
        ir
    }

    #[test]
    fn a_closed_chain_binds_the_e5_face_and_charges_the_form() {
        let bytes = one_triangle();
        let mut ir = e5_part(0.0);
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicFormAssumed.kind()
        }));
        let tessellation = &ir.model.tessellations[0];
        assert_eq!(tessellation.triangles(), vec![[0, 1, 2]]);
        assert_eq!(
            tessellation.triangle_groups()[0]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:e5:face#2")
        );
        assert!(matches!(
            tessellation.of,
            cadmpeg_ir::tessellation::Meshed::Body { .. }
        ));
    }

    /// An E5 part with a second body that owns the faces `records`.
    fn e5_part_with_second_body(records: &[u32]) -> CadIr {
        let mut ir = e5_part(0.0);
        let body = cadmpeg_ir::ids::BodyId::mint("catia:e5:body#7").expect("body");
        let region = cadmpeg_ir::ids::RegionId::mint("catia:e5:region#1-0").expect("region");
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:e5:shell#1-0").expect("shell");
        let mut second = ir.geometry.bodies[0].clone();
        second.id = body.clone();
        ir.geometry.bodies.push(second);
        ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
            region.clone(),
            body,
            vec![shell.clone()],
        ));
        ir.geometry
            .shells
            .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
        for record in records {
            let mut face = ir.geometry.faces[0].clone();
            face.id =
                cadmpeg_ir::ids::FaceId::mint(format!("catia:e5:face#{record}")).expect("face");
            face.shell = shell.clone();
            ir.geometry.faces.push(face);
        }
        ir
    }

    #[test]
    fn a_body_without_a_mesh_leaves_the_e5_display_incomplete() {
        let bytes = one_triangle();
        let mut ir = e5_part_with_second_body(&[8, 9]);
        let display = crate::test_support::with_service_context(|ctx| {
            read_e5(ctx, &VisualizationTables::read(&bytes), &ir)
        })
        .expect("E5 display")
        .expect("one body has a mesh");
        assert!(!display.complete);
        assert!(display.emit(&mut ir, &mut report()));
        let [mesh] = ir.model.tessellations.as_slice() else {
            panic!("one body has a mesh");
        };
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("catia:e5:body#1")
        );
    }

    #[test]
    fn faces_of_two_e5_bodies_have_one_mesh_each() {
        let mut ir = e5_part_with_second_body(&[8]);
        let mut bytes = counted_table(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [20.0, 20.0, 0.0],
        ]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x02]);
        for handles in [[0u8, 1, 2], [1, 3, 2]] {
            bytes.extend_from_slice(&[0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00]);
            bytes.extend_from_slice(&handles);
        }
        attach_e5_bytes(&bytes, &mut ir, &mut report());

        let shown: Vec<_> = ir
            .model
            .tessellations
            .iter()
            .map(|mesh| {
                assert_eq!(mesh.vertices().len(), 3);
                assert_eq!(mesh.triangle_groups().len(), 1);
                assert_eq!(
                    mesh.triangle_groups()[0].face.as_ref(),
                    mesh.of.faces().first()
                );
                (
                    mesh.of.body().expect("body").as_str(),
                    mesh.of.faces()[0].as_str(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("catia:e5:body#1", "catia:e5:face#2"),
                ("catia:e5:body#7", "catia:e5:face#8"),
            ]
        );
    }

    #[test]
    fn an_e5_vertex_off_the_decoded_plane_is_omitted() {
        let bytes = one_triangle();
        let mut ir = e5_part(100.0);
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind()
        }));
    }

    #[test]
    fn an_e5_file_with_no_chain_charges_no_loss() {
        let mut ir = e5_part(0.0);
        let mut report = report();
        attach_e5_bytes(&[0u8; 32], &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.is_empty());
    }

    #[test]
    fn a_later_closed_table_does_not_hide_the_e5_trim_chain() {
        let mut bytes = one_triangle();
        bytes.extend_from_slice(&counted_table(&[
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
        ]));
        let mut ir = e5_part(0.0);
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicFormAssumed.kind()
        }));
    }

    fn e5_plane(id: &str, z: f64) -> cadmpeg_ir::geometry::Surface {
        cadmpeg_ir::geometry::Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint(id).expect("surface"),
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

    fn e5_face(
        id: &str,
        shell: cadmpeg_ir::ids::ShellId,
        surface: cadmpeg_ir::ids::SurfaceId,
    ) -> cadmpeg_ir::topology::Face {
        cadmpeg_ir::topology::Face {
            id: cadmpeg_ir::ids::FaceId::mint(id).expect("face"),
            shell,
            surface,
            sense: cadmpeg_ir::topology::Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(
                Vec::<cadmpeg_ir::ids::LoopId>::new(),
            ),
            name: None,
            color: None,
            tolerance: None,
        }
    }

    fn e5_two_faces() -> CadIr {
        let mut ir = CadIr::empty();
        let body = cadmpeg_ir::ids::BodyId::mint("catia:e5:body#1").expect("body");
        let region = cadmpeg_ir::ids::RegionId::mint("catia:e5:region#0-0").expect("region");
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:e5:shell#0-0").expect("shell");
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
            body,
            vec![shell.clone()],
        ));
        ir.geometry
            .shells
            .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
        let lower = e5_plane("catia:test:surface#9", 0.0);
        let upper = e5_plane("catia:test:surface#10", 1.0);
        let lower_id = lower.id.clone();
        let upper_id = upper.id.clone();
        ir.geometry.surfaces.push(lower);
        ir.geometry.surfaces.push(upper);
        ir.geometry
            .faces
            .push(e5_face("catia:e5:face#9", shell.clone(), lower_id));
        ir.geometry
            .faces
            .push(e5_face("catia:e5:face#10", shell, upper_id));
        for (index, z) in [(0, 0.0), (1, 1.0)] {
            let point =
                cadmpeg_ir::ids::PointId::mint(format!("catia:e5:p#{index}")).expect("point");
            ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
                point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, z))
                    .expect("finite"),
                None,
            ));
            ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex {
                id: cadmpeg_ir::ids::VertexId::mint(format!("catia:e5:v#{index}")).expect("vertex"),
                point,
                tolerance: None,
            });
        }
        ir.finalize();
        ir
    }

    fn two_face_chain() -> Vec<u8> {
        let mut bytes = counted_table(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 1.0],
            [10.0, 0.0, 1.0],
            [0.0, 10.0, 1.0],
        ]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x02]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x03, 0x04, 0x05,
        ]);
        bytes
    }

    fn one_face_chain(points: &[[f32; 3]], sag: f32) -> Vec<u8> {
        let mut bytes = counted_table(points);
        bytes.extend_from_slice(&sag.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        bytes
    }

    fn two_one_face_chains() -> Vec<u8> {
        let mut bytes = one_face_chain(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]], 0.2);
        bytes.extend_from_slice(&one_face_chain(
            &[[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [0.0, 10.0, 1.0]],
            0.4,
        ));
        bytes
    }

    #[test]
    fn e5_packets_bind_to_faces_in_numeric_record_id_order() {
        let bytes = two_face_chain();
        let mut ir = e5_two_faces();
        assert_eq!(ir.geometry.faces[0].id.as_str(), "catia:e5:face#10");
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicFormAssumed.kind()
        }));
        let tessellation = &ir.model.tessellations[0];
        assert_eq!(
            tessellation.triangle_groups()[0]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:e5:face#9")
        );
        assert_eq!(
            tessellation.triangle_groups()[1]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:e5:face#10")
        );
    }

    #[test]
    fn a_face_with_an_empty_e5_packet_is_not_displayed() {
        let mut bytes = counted_table(&[[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [0.0, 10.0, 1.0]]);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x02]);
        bytes.extend_from_slice(&[0x01, 0x40, 0xff, 0x00, 0x00, 0x00, 0x00]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        let mut ir = e5_two_faces();
        // The mesh box holds the stored vertices of the displayed face only.
        for point in &mut ir.geometry.points {
            let mut position = point.position().get();
            position.z = 1.0;
            *point = cadmpeg_ir::topology::Point::new(
                point.id.clone(),
                cadmpeg_ir::units::FinitePoint3::new(position).expect("finite"),
                None,
            );
        }
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        let [mesh] = ir.model.tessellations.as_slice() else {
            panic!("one mesh");
        };
        let [group] = mesh.triangle_groups() else {
            panic!("one triangle group");
        };
        let upper = cadmpeg_ir::ids::FaceId::mint("catia:e5:face#10").expect("face");
        assert_eq!(group.face.as_ref(), Some(&upper));
        assert_eq!(mesh.of.faces(), [upper]);
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.message.contains("1 faces have no triangle")));
    }

    #[test]
    fn an_e5_mesh_over_two_bodies_splits_by_body() {
        let bytes = two_face_chain();
        let mut ir = e5_two_bodies();
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        let owners: Vec<_> = ir.model.tessellations.iter().map(mesh_owner).collect();
        assert_eq!(
            owners,
            [("catia:e5:body#1", 1, 1), ("catia:e5:body#7", 1, 1)]
        );
        for mesh in &ir.model.tessellations {
            let used: std::collections::BTreeSet<u32> =
                mesh.triangles().into_iter().flatten().collect();
            assert_eq!(used.len(), mesh.vertices().len());
        }
    }

    #[test]
    fn an_e5_mesh_of_one_body_binds_to_that_body() {
        let mut ir = e5_two_bodies();
        let mut report = report();
        attach_e5_bytes(&one_triangle(), &mut ir, &mut report);
        let owners: Vec<_> = ir.model.tessellations.iter().map(mesh_owner).collect();
        assert_eq!(owners, [("catia:e5:body#1", 1, 1)]);
    }

    #[test]
    fn a_chain_that_no_body_reads_is_reported_beside_the_mesh_of_another_body() {
        let mut ir = e5_two_bodies();
        let second = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == "catia:e5:face#10")
            .expect("face 10");
        let third = e5_face(
            "catia:e5:face#11",
            second.shell.clone(),
            second.surface.clone(),
        );
        ir.geometry.faces.push(third);
        let mut bytes = one_triangle();
        bytes.extend(two_face_chain());
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        let owners: Vec<_> = ir.model.tessellations.iter().map(mesh_owner).collect();
        assert_eq!(owners, [("catia:e5:body#1", 1, 1)]);
        let unread: Vec<_> = report
            .losses
            .iter()
            .filter(|loss| loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind())
            .map(|loss| loss.count)
            .collect();
        assert_eq!(unread, [Some(1)]);
    }

    fn mesh_owner(mesh: &cadmpeg_ir::tessellation::Tessellation) -> (&str, usize, usize) {
        match &mesh.of {
            cadmpeg_ir::tessellation::Meshed::Body { body, faces } => {
                (body.as_str(), faces.len(), mesh.triangle_groups().len())
            }
            _ => ("", 0, 0),
        }
    }

    fn e5_two_bodies() -> CadIr {
        let mut ir = e5_two_faces();
        let body = cadmpeg_ir::ids::BodyId::mint("catia:e5:body#7").expect("body");
        let region = cadmpeg_ir::ids::RegionId::mint("catia:e5:region#7-0").expect("region");
        let shell = cadmpeg_ir::ids::ShellId::mint("catia:e5:shell#7-0").expect("shell");
        let mut second = ir.geometry.bodies[0].clone();
        second.id = body.clone();
        ir.geometry.bodies.push(second);
        ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
            region.clone(),
            body.clone(),
            vec![shell.clone()],
        ));
        ir.geometry
            .shells
            .push(cadmpeg_ir::topology::Shell::new(shell.clone(), region));
        let face = ir
            .geometry
            .faces
            .iter_mut()
            .find(|face| face.id.as_str() == "catia:e5:face#10")
            .expect("face 10");
        face.shell = shell;
        ir
    }

    #[test]
    fn e5_one_packet_chains_bind_to_faces_in_numeric_record_id_order() {
        let bytes = two_one_face_chains();
        let mut ir = e5_two_faces();
        assert_eq!(ir.geometry.faces[0].id.as_str(), "catia:e5:face#10");
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicFormAssumed.kind()
        }));
        let tessellation = &ir.model.tessellations[0];
        assert_eq!(
            tessellation.triangle_groups()[0]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:e5:face#9")
        );
        assert_eq!(
            tessellation.triangle_groups()[1]
                .face
                .as_ref()
                .map(cadmpeg_ir::ids::FaceId::as_str),
            Some("catia:e5:face#10")
        );
        assert_eq!(
            tessellation
                .chordal_deflection()
                .map(cadmpeg_ir::scalar::NonNegativeReal::get),
            Some(f64::from(0.4f32))
        );
    }

    #[test]
    fn an_e5_one_packet_vertex_off_the_decoded_plane_is_omitted() {
        let mut bytes = one_face_chain(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]], 0.2);
        bytes.extend_from_slice(&one_face_chain(
            &[[0.0, 0.0, 100.0], [10.0, 0.0, 100.0], [0.0, 10.0, 100.0]],
            0.2,
        ));
        let mut ir = e5_two_faces();
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        assert!(report.losses.iter().any(|loss| {
            loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind()
        }));
    }

    #[test]
    fn two_one_packet_chains_after_one_e5_table_are_unreadable() {
        let mut bytes = one_face_chain(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]], 0.2);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        bytes.extend_from_slice(&one_face_chain(
            &[[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [0.0, 10.0, 1.0]],
            0.2,
        ));
        let mut ir = e5_two_faces();
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        let loss = report
            .losses
            .iter()
            .find(|loss| loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind())
            .expect("unreadable one-packet table");
        assert_eq!(loss.count, Some(2));
        assert!(loss.message.contains("2 closed one-packet chains"));
    }

    #[test]
    fn three_one_packet_chains_after_one_e5_table_report_the_chain_count() {
        let mut bytes = one_face_chain(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]], 0.2);
        for _ in 0..2 {
            bytes.extend_from_slice(&0.2f32.to_le_bytes());
            bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
            bytes.extend_from_slice(&[
                0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
            ]);
        }
        bytes.extend_from_slice(&one_face_chain(
            &[[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [0.0, 10.0, 1.0]],
            0.2,
        ));
        let mut ir = e5_two_faces();
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
        let loss = report
            .losses
            .iter()
            .find(|loss| loss.code == CatiaLossCode::GeometryDisplayMeshSurfacicUnreadable.kind())
            .expect("unreadable one-packet table");
        assert_eq!(loss.count, Some(3));
        assert!(loss.message.contains("3 closed one-packet chains"));
    }

    #[test]
    fn two_matching_e5_chains_after_one_table_name_no_face() {
        let mut bytes = one_triangle();
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ]);
        let mut ir = e5_part(0.0);
        let mut report = report();
        assert!(!attach_e5_bytes(&bytes, &mut ir, &mut report));
        assert!(ir.model.tessellations.is_empty());
    }

    fn counted_table_wide(points: &[[f32; 3]]) -> Vec<u8> {
        let count = u32::try_from(points.len()).expect("synthetic table count");
        let mut bytes = vec![0xff, 0xff, 0x02, 0x00, 0x01, 0xff];
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.push(0xff);
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        for point in points {
            for value in point {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn an_e5_chain_does_not_parse_into_the_next_table() {
        let mut points = vec![[0.0f32, 0.0, 0.0]; 256];
        points[1] = [10.0, 0.0, 0.0];
        points[2] = [0.0, 10.0, 0.0];
        let mut bytes = counted_table_wide(&points);
        bytes.extend_from_slice(&0.2f32.to_le_bytes());
        bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
        bytes.extend_from_slice(&[0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        bytes.extend_from_slice(&counted_table(&[
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
        ]));
        let mut ir = e5_part(0.0);
        let mut report = report();
        attach_e5_bytes(&bytes, &mut ir, &mut report);
        assert!(ir.model.tessellations.is_empty());
    }

    #[test]
    fn a_marker_without_a_deflection_after_the_table_states_none() {
        let packet = [
            0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
        ];
        let table = counted_table(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
        for sag in [&[][..], &f32::NAN.to_le_bytes(), &(-0.2f32).to_le_bytes()] {
            let mut bytes = table.clone();
            bytes.extend_from_slice(sag);
            bytes.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 0x01]);
            bytes.extend_from_slice(&packet);
            let mut ir = CadIr::empty();
            attach_bytes(&bytes, &mut ir, &mut report());
            assert_eq!(ir.model.tessellations.len(), 1);
            assert!(ir.model.tessellations[0].chordal_deflection().is_none());

            let mut ir = e5_part(0.0);
            attach_e5_bytes(&bytes, &mut ir, &mut report());
            assert!(ir.model.tessellations.is_empty());
        }
    }

    #[test]
    fn a_far_vertex_can_miss_its_plane_by_its_binary32_spacing() {
        let normal = cadmpeg_ir::math::Vector3::new(0.6, 0.0, 0.8);
        let plane = SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
            )
            .expect("plane"),
        );
        let lies_on = |point: Point3| {
            crate::test_support::with_service_context(|ctx| {
                points_on_surface(ctx, &plane, std::iter::once(point))
            })
            .expect("service work budget")
        };
        // One binary32 step along the plane normal, near and far.
        let far = 40_000.0;
        let step = crate::surface_distance::binary32_spacing(far);
        assert!(step > INCIDENCE_MM);
        let point = |along: f64, off: f64| {
            Point3::new(0.8 * along + 0.6 * off, 0.0, -0.6 * along + 0.8 * off)
        };
        assert!(lies_on(point(1.25 * far, step)));
        assert!(!lies_on(point(1.0, step)));
        assert!(!lies_on(point(1.25 * far, 3.0 * step)));
    }
}
