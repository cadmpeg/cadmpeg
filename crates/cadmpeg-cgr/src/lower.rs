// SPDX-License-Identifier: Apache-2.0
//! Projection of a [`Scene`] into CADIR tessellations and appearances.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{
    Meshed, ShadedTriangle, ShadedVertex, Tessellation, TessellationMesh, TessellationTriangleGroup,
};
use cadmpeg_ir::CadIr;

use crate::mesh::Polyline;
use crate::scene::{add_to, Scene, SceneMesh, Summary};

/// Where the tessellations of a scene go.
pub struct Target<'a> {
    /// The identifier prefix of the codec, such as `cgr:model`.
    pub namespace: &'a str,
    /// A key that distinguishes this scene within the document.
    pub key: &'a str,
    /// The definition that owns the meshes.
    pub definition: &'a ProductDefinitionId,
}

/// What the projection produced and could not keep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lowered {
    /// Tessellations that hold triangles.
    pub surfaces: usize,
    /// Tessellations that hold only edges.
    pub wires: usize,
    /// Surfaces that keep no normals because a corner has none.
    pub without_normals: usize,
    /// Face colour bindings dropped by the appearance callback.
    pub colors_dropped: usize,
    /// Chordal deflections rejected by the document.
    pub deflections_rejected: usize,
    /// Spans that the document rejected.
    pub rejected: usize,
}

/// Returns the appearance of an RGBA colour, adding it when it is new.
pub type Appearances<'a> =
    dyn FnMut(&mut CadIr, [u8; 4]) -> Result<Option<AppearanceId>, CodecError> + 'a;

fn point([x, y, z]: [f32; 3]) -> Point3 {
    Point3::new(f64::from(x), f64::from(y), f64::from(z))
}

fn vector([x, y, z]: [f32; 3]) -> Vector3 {
    Vector3::new(f64::from(x), f64::from(y), f64::from(z))
}

/// Adds every mesh of `scene` to `ir`.
pub fn lower(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scene: &Scene,
    target: &Target<'_>,
    appearances: &mut Appearances<'_>,
) -> Result<Lowered, CodecError> {
    let mut lowered = Lowered::default();
    for (index, mesh) in scene.meshes.iter().enumerate() {
        let key = format!("{}-{index}", target.key);
        let surface_rows = surface_rows(mesh);
        let (feature_edges, lines) = edges(mesh, &surface_rows);
        if !surface_rows.is_empty() {
            let mut out = SurfaceSink {
                ir,
                appearances,
                lowered: &mut lowered,
            };
            surface(
                ctx,
                mesh,
                target,
                &key,
                &surface_rows,
                feature_edges,
                &mut out,
            )?;
        }
        if !lines.0.is_empty() {
            wire(ctx, ir, mesh, target, &key, lines, &mut lowered)?;
        }
    }
    Ok(lowered)
}

/// The point-table rows that triangles use, numbered in table order.
fn surface_rows(mesh: &SceneMesh) -> BTreeMap<u32, u32> {
    let used: BTreeSet<u32> = mesh
        .mesh
        .faces
        .iter()
        .flat_map(|face| face.triangles.iter().flatten().copied())
        .collect();
    used.into_iter().zip(0..).collect()
}

type Lines = (Vec<[f32; 3]>, BTreeSet<[u32; 2]>);

/// Splits the edges into segments between surface vertices and segments with
/// their own vertices.
fn edges(mesh: &SceneMesh, surface_rows: &BTreeMap<u32, u32>) -> (BTreeSet<[u32; 2]>, Lines) {
    let mut feature_edges = BTreeSet::new();
    let mut points = Vec::new();
    let mut segments = BTreeSet::new();
    let mut own: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    let mut vertex = |position: [f32; 3]| -> Option<u32> {
        if let Some(&existing) = own.get(&position.map(f32::to_bits)) {
            return Some(existing);
        }
        let id = u32::try_from(points.len()).ok()?;
        points.push(position);
        own.insert(position.map(f32::to_bits), id);
        Some(id)
    };
    let segment = |set: &mut BTreeSet<[u32; 2]>, a: u32, b: u32| {
        if a != b {
            set.insert([a.min(b), a.max(b)]);
        }
    };
    let position = |row: u32| {
        usize::try_from(row)
            .ok()
            .and_then(|row| mesh.mesh.positions.get(row))
            .copied()
    };
    for edge in &mesh.mesh.edges {
        match edge {
            Polyline::Rows(rows) => {
                for pair in rows.windows(2) {
                    let &[a, b] = pair else { continue };
                    match (surface_rows.get(&a), surface_rows.get(&b)) {
                        (Some(&a), Some(&b)) => segment(&mut feature_edges, a, b),
                        _ => {
                            if let (Some(a), Some(b)) = (position(a), position(b)) {
                                if let (Some(a), Some(b)) = (vertex(a), vertex(b)) {
                                    segment(&mut segments, a, b);
                                }
                            }
                        }
                    }
                }
            }
            Polyline::Points(stored) => {
                for pair in stored.windows(2) {
                    let &[a, b] = pair else { continue };
                    if let (Some(a), Some(b)) = (vertex(a), vertex(b)) {
                        segment(&mut segments, a, b);
                    }
                }
            }
        }
    }
    (feature_edges, (points, segments))
}

struct SurfaceSink<'a, 'b> {
    ir: &'a mut CadIr,
    appearances: &'a mut Appearances<'b>,
    lowered: &'a mut Lowered,
}

fn surface(
    ctx: &DecodeContext<'_>,
    mesh: &SceneMesh,
    target: &Target<'_>,
    key: &str,
    rows: &BTreeMap<u32, u32>,
    feature_edges: BTreeSet<[u32; 2]>,
    out: &mut SurfaceSink<'_, '_>,
) -> Result<(), CodecError> {
    let ir = &mut *out.ir;
    let appearances = &mut *out.appearances;
    let lowered = &mut *out.lowered;
    let table = |row: u32| usize::try_from(row).ok();
    let positions: Option<Vec<[f32; 3]>> = rows
        .keys()
        .map(|&row| mesh.mesh.positions.get(table(row)?).copied())
        .collect();
    let normals: Option<Vec<[f32; 3]>> = rows
        .keys()
        .map(|&row| mesh.mesh.normals.get(table(row)?).copied())
        .collect();
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    let mut corner_normals: Option<Vec<[f64; 3]>> = None;
    let can_corner_shade = normals.is_none() && !mesh.mesh.normals.is_empty();
    let mut corner_shade_ok = can_corner_shade;
    let mut corner_list = if can_corner_shade {
        Some(Vec::new())
    } else {
        None
    };
    for (ordinal, face) in mesh.mesh.faces.iter().enumerate() {
        let first = triangles.len();
        for &[a, b, c] in &face.triangles {
            let (Some(&na), Some(&nb), Some(&nc)) = (rows.get(&a), rows.get(&b), rows.get(&c))
            else {
                continue;
            };
            triangles.push([na, nb, nc]);
            if let Some(list) = corner_list.as_mut() {
                // On a planar face (`kind & 8`), use the stored face normal so
                // corners shared with an adjacent curved face keep the planar
                // normal and vertices past the vertex-normal table stay shaded.
                let corner = |row: u32| {
                    face.normal.or_else(|| {
                        table(row)
                            .and_then(|i| mesh.mesh.normals.get(i).copied())
                            .map(|n| n.map(f64::from))
                    })
                };
                match (corner(a), corner(b), corner(c)) {
                    (Some(n0), Some(n1), Some(n2)) => list.push([n0, n1, n2]),
                    _ => {
                        corner_shade_ok = false;
                        corner_list = None;
                    }
                }
            }
        }
        let members: Vec<u32> = (first..triangles.len())
            .filter_map(|triangle| u32::try_from(triangle).ok())
            .collect();
        if !members.is_empty() {
            groups.push((format!("face-{ordinal}"), members, face.color));
        }
    }
    if corner_shade_ok {
        corner_normals = corner_list.map(|list| list.into_iter().flatten().collect());
    }
    let Some(positions) = positions else {
        add_to(&mut lowered.rejected, 1);
        return Ok(());
    };
    let pos_bytes = u64_from_index(positions.len())
        .checked_mul(if corner_normals.is_some() { 24 } else { 48 })
        .ok_or_else(|| CodecError::malformed("mesh vertex byte count overflow"))?;
    let tri_bytes = u64_from_index(triangles.len())
        .checked_mul(if corner_normals.is_some() { 84 } else { 16 })
        .ok_or_else(|| CodecError::malformed("mesh triangle byte count overflow"))?;
    let retain_bytes = pos_bytes
        .checked_add(tri_bytes)
        .ok_or_else(|| CodecError::malformed("mesh byte count overflow"))?;
    ctx.retain_bytes(retain_bytes, "retain CATIA visualization mesh")?;
    let vertices = positions.iter().copied().map(point);
    let rows_mesh = match (&normals, corner_normals) {
        (Some(normals), _) => TessellationMesh::ShadedList {
            vertices: vertices
                .zip(normals.iter().copied().map(vector))
                .map(|(position, normal)| ShadedVertex { position, normal })
                .collect(),
            triangles,
        },
        (None, Some(mut corner_flat)) => {
            let mut it = corner_flat.drain(..).map(|[x, y, z]| Vector3::new(x, y, z));
            let shaded = triangles
                .into_iter()
                .filter_map(|corners| {
                    Some(ShadedTriangle {
                        corners,
                        normals: [it.next()?, it.next()?, it.next()?],
                    })
                })
                .collect();
            TessellationMesh::CornerShadedList {
                vertices: vertices.collect(),
                triangles: shaded,
            }
        }
        (None, None) => {
            if !mesh.mesh.normals.is_empty() {
                add_to(&mut lowered.without_normals, 1);
            }
            TessellationMesh::List {
                vertices: vertices.collect(),
                triangles,
            }
        }
    };
    let id = TessellationId::mint(format!("{}:tessellation#{key}", target.namespace))
        .map_err(|error| CodecError::malformed(format!("invalid tessellation id: {error}")))?;
    let tessellation = Tessellation::new(id.clone(), rows_mesh, Vec::new())
        .and_then(|tessellation| {
            tessellation.with_feature_edges(feature_edges.into_iter().collect())
        })
        .and_then(|tessellation| {
            tessellation.with_triangle_groups(
                groups
                    .iter()
                    .map(|(source, members, _)| {
                        TessellationTriangleGroup::new(Some(source.clone()), members.clone())
                    })
                    .collect(),
            )
        });
    let Ok(mut tessellation) = tessellation else {
        add_to(&mut lowered.rejected, 1);
        return Ok(());
    };
    place(&mut tessellation, mesh, target, lowered);
    ctx.charge_entities(1, "CATIA visualization tessellation")?;
    ir.model.tessellations.push(tessellation);
    add_to(&mut lowered.surfaces, 1);

    let shared = groups
        .first()
        .and_then(|(_, _, color)| *color)
        .filter(|first| groups.iter().all(|(_, _, color)| *color == Some(*first)));
    let mut bindings = Vec::new();
    if let Some(color) = shared {
        bindings.push((key.to_owned(), AppearanceTarget::Tessellation(id), color));
    } else {
        for (source, _, color) in &groups {
            if let Some(color) = color {
                bindings.push((
                    format!("{key}-{source}"),
                    AppearanceTarget::TriangleGroup {
                        tessellation: id.clone(),
                        group: source.clone(),
                    },
                    *color,
                ));
            }
        }
    }
    for (key, bound, color) in bindings {
        let Some(appearance) = appearances(ir, color)? else {
            add_to(&mut lowered.colors_dropped, 1);
            continue;
        };
        let binding =
            AppearanceBindingId::mint(format!("{}:appearance_binding#{key}", target.namespace))
                .map_err(|error| CodecError::malformed(format!("invalid binding id: {error}")))?;
        ctx.charge_entities(1, "CATIA visualization appearance binding")?;
        ir.model
            .appearance_bindings
            .push(AppearanceBinding::new(binding, bound, appearance));
    }
    Ok(())
}

fn wire(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    mesh: &SceneMesh,
    target: &Target<'_>,
    key: &str,
    (points, segments): Lines,
    lowered: &mut Lowered,
) -> Result<(), CodecError> {
    let pos_bytes = u64_from_index(points.len())
        .checked_mul(24)
        .ok_or_else(|| CodecError::malformed("wire point byte count overflow"))?;
    let seg_bytes = u64_from_index(segments.len())
        .checked_mul(8)
        .ok_or_else(|| CodecError::malformed("wire segment byte count overflow"))?;
    let retain_bytes = pos_bytes
        .checked_add(seg_bytes)
        .ok_or_else(|| CodecError::malformed("wire byte count overflow"))?;
    ctx.retain_bytes(retain_bytes, "retain CATIA visualization edges")?;
    let id = TessellationId::mint(format!("{}:tessellation#{key}-edges", target.namespace))
        .map_err(|error| CodecError::malformed(format!("invalid tessellation id: {error}")))?;
    let rows = TessellationMesh::List {
        vertices: points.into_iter().map(point).collect(),
        triangles: Vec::new(),
    };
    let tessellation = Tessellation::new(id, rows, Vec::new())
        .and_then(|tessellation| tessellation.with_feature_edges(segments.into_iter().collect()));
    let Ok(mut tessellation) = tessellation else {
        add_to(&mut lowered.rejected, 1);
        return Ok(());
    };
    place(&mut tessellation, mesh, target, lowered);
    ctx.charge_entities(1, "CATIA visualization tessellation")?;
    ir.model.tessellations.push(tessellation);
    add_to(&mut lowered.wires, 1);
    Ok(())
}

fn place(
    tessellation: &mut Tessellation,
    mesh: &SceneMesh,
    target: &Target<'_>,
    lowered: &mut Lowered,
) {
    tessellation.set_of(Meshed::Definition {
        definition: target.definition.clone(),
        name: None,
        color: None,
        visible: (!mesh.visible).then_some(false),
    });
    let sag = mesh
        .mesh
        .sag
        .filter(|sag| sag.is_finite() && *sag > 0.0)
        .map(f64::from);
    if tessellation.set_chordal_deflection(sag).is_err() {
        add_to(&mut lowered.deflections_rejected, 1);
    }
}

/// A sort of content that the projection does not carry. Each codec gives it
/// one of its own loss codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// Faces that yield no triangles.
    Mesh,
    /// Scene-tree content that was not read.
    Scene,
    /// Face colours that were not read.
    Color,
    /// Shading normals that were not kept.
    Normals,
    /// Edge polylines that were not read.
    Edges,
    /// Per-point values with no established meaning.
    PointValues,
    /// Exact surface data.
    ExactGeometry,
}

impl Lowered {
    /// Adds the counts of `other`.
    pub fn add(&mut self, other: &Self) {
        for (to, from) in [
            (&mut self.surfaces, other.surfaces),
            (&mut self.wires, other.wires),
            (&mut self.without_normals, other.without_normals),
            (&mut self.colors_dropped, other.colors_dropped),
            (&mut self.deflections_rejected, other.deflections_rejected),
            (&mut self.rejected, other.rejected),
        ] {
            add_to(to, from);
        }
    }
}

/// What the containers of `summary` and their projection do not carry, with
/// one message each.
pub fn gaps(summary: &Summary, lowered: &Lowered) -> Vec<(Gap, String)> {
    let mut gaps = Vec::new();
    for (reason, tally) in &summary.unread {
        gaps.push((
            Gap::Mesh,
            format!(
                "{} representation span(s) of {} byte(s) were not decoded: {reason}",
                tally.count, tally.bytes
            ),
        ));
    }
    if lowered.rejected > 0 {
        gaps.push((
            Gap::Mesh,
            format!(
                "{} mesh(es) were inconsistent and were not kept",
                lowered.rejected
            ),
        ));
    }
    for (opcode, tally) in &summary.other_spans {
        gaps.push((
            Gap::Scene,
            format!(
                "{} scene-tree span(s) of opcode {opcode:#04x}, {} byte(s), were not decoded",
                tally.count, tally.bytes
            ),
        ));
    }
    if summary.stopped > 0 || summary.capped {
        gaps.push((
            Gap::Scene,
            format!(
                "{} scene tree(s) or directories could not be read to the end (bound reached: {})",
                summary.stopped, summary.capped
            ),
        ));
    }
    if lowered.deflections_rejected > 0 {
        gaps.push((
            Gap::Mesh,
            format!(
                "chordal deflection of {} mesh(es) was rejected and left unset",
                lowered.deflections_rejected
            ),
        ));
    }
    if lowered.colors_dropped > 0 {
        gaps.push((
            Gap::Color,
            format!(
                "{} face colour binding(s) were not kept",
                lowered.colors_dropped
            ),
        ));
    }
    if summary.colors_unread > 0 {
        gaps.push((
            Gap::Color,
            format!(
                "face colours of {} representation(s) were not decoded",
                summary.colors_unread
            ),
        ));
    }
    let normals = summary
        .normals_unread
        .checked_add(lowered.without_normals)
        .unwrap_or(summary.normals_unread);
    if normals > 0 {
        gaps.push((
            Gap::Normals,
            format!("shading normals of {normals} representation(s) were not kept"),
        ));
    }
    if summary.edges_unread > 0 {
        gaps.push((
            Gap::Edges,
            format!(
                "edge polylines of {} representation(s) were not decoded",
                summary.edges_unread
            ),
        ));
    }
    if summary.point_values > 0 {
        gaps.push((
            Gap::PointValues,
            format!(
                "{} representation(s) store per-point values with no established meaning; they were not kept",
                summary.point_values
            ),
        ));
    }
    if summary.exact.count > 0 {
        gaps.push((
            Gap::ExactGeometry,
            format!(
                "exact surface data of {} byte(s) in {} place(s) was not decoded",
                summary.exact.bytes, summary.exact.count
            ),
        ));
    }
    gaps
}
