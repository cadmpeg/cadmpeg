// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX mesh layer element extraction (`Normal`, `UV`, `Color`, `Material`)
//! and alignment across n-gon fan triangulation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, ShadedTriangle, ShadedVertex, TessellationMesh,
    TessellationTriangleGroup, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::Color;

use crate::ast::{FbxNode, FbxProperty};

/// Maximum number of `LayerElementUV` channels retained per mesh.
// resource-cap: MAX_UV_CHANNELS_PER_MESH = 2
const MAX_UV_CHANNELS_PER_MESH: usize = 8;

/// Standard FBX `MappingInformationType` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MappingType {
    ByPolygonVertex,
    ByVertice,
    ByPolygon,
    AllSame,
    Other,
}

impl MappingType {
    fn parse(raw: &str) -> Self {
        match raw.trim() {
            "ByPolygonVertex" => Self::ByPolygonVertex,
            "ByVertice" | "ByControlPoint" => Self::ByVertice,
            "ByPolygon" => Self::ByPolygon,
            "AllSame" => Self::AllSame,
            _ => Self::Other,
        }
    }
}

/// Standard FBX `ReferenceInformationType` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReferenceType {
    Direct,
    IndexToDirect,
    Other,
}

impl ReferenceType {
    fn parse(raw: &str) -> Self {
        match raw.trim() {
            "Direct" => Self::Direct,
            "IndexToDirect" | "Index" => Self::IndexToDirect,
            _ => Self::Other,
        }
    }
}

/// Parsed `LayerElementNormal` lane.
#[derive(Debug, Clone)]
pub(crate) struct FbxLayerNormal {
    pub(crate) mapping: MappingType,
    pub(crate) reference: ReferenceType,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) indices: Vec<i32>,
}

/// Parsed `LayerElementUV` lane.
#[derive(Debug, Clone)]
pub(crate) struct FbxLayerUv {
    pub(crate) element_index: i64,
    pub(crate) mapping: MappingType,
    pub(crate) reference: ReferenceType,
    pub(crate) uvs: Vec<[f64; 2]>,
    pub(crate) indices: Vec<i32>,
}

/// Parsed `LayerElementColor` lane.
#[derive(Debug, Clone)]
pub(crate) struct FbxLayerColor {
    pub(crate) mapping: MappingType,
    pub(crate) reference: ReferenceType,
    pub(crate) colors: Vec<[f64; 4]>,
    pub(crate) indices: Vec<i32>,
}

/// Parsed `LayerElementMaterial` lane.
#[derive(Debug, Clone)]
pub(crate) struct FbxLayerMaterial {
    pub(crate) mapping: MappingType,
    pub(crate) materials: Vec<i32>,
}

/// All supported layer elements extracted from one FBX `Geometry` `Mesh` node.
#[derive(Debug, Default, Clone)]
pub(crate) struct FbxMeshLayers {
    pub(crate) normal: Option<FbxLayerNormal>,
    pub(crate) uvs: Vec<FbxLayerUv>,
    pub(crate) color: Option<FbxLayerColor>,
    pub(crate) material: Option<FbxLayerMaterial>,
}

/// One triangulated polygon triangle with exact source corner and polygon indices.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TriangulatedFace {
    pub(crate) vertices: [u32; 3],
    pub(crate) corners: [usize; 3],
    pub(crate) polygon: usize,
}

/// Extracts supported layer elements (`Normal`, `UV`, `Color`, `Material`) from a mesh node.
pub(crate) fn extract_mesh_layers(geom_node: &FbxNode) -> FbxMeshLayers {
    let mut layers = FbxMeshLayers::default();

    for child in &geom_node.children {
        match child.name.as_str() {
            "LayerElementNormal" if layers.normal.is_none() => {
                layers.normal = parse_layer_normal(child);
            }
            "LayerElementUV" => {
                if let Some(uv) = parse_layer_uv(child) {
                    if !layers
                        .uvs
                        .iter()
                        .any(|existing| existing.element_index == uv.element_index)
                    {
                        layers.uvs.push(uv);
                    }
                }
            }
            "LayerElementColor" if layers.color.is_none() => {
                layers.color = parse_layer_color(child);
            }
            "LayerElementMaterial" if layers.material.is_none() => {
                layers.material = parse_layer_material(child);
            }
            _ => {}
        }
    }

    layers.uvs.sort_by_key(|uv| uv.element_index);
    if layers.uvs.len() > MAX_UV_CHANNELS_PER_MESH {
        layers.uvs.truncate(MAX_UV_CHANNELS_PER_MESH);
    }

    layers
}

fn read_mapping_type(node: &FbxNode) -> MappingType {
    node.child("MappingInformationType")
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_str)
        .map_or(MappingType::Other, MappingType::parse)
}

fn read_reference_type(node: &FbxNode) -> ReferenceType {
    node.child("ReferenceInformationType")
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_str)
        .map_or(ReferenceType::Direct, ReferenceType::parse)
}

fn parse_layer_normal(node: &FbxNode) -> Option<FbxLayerNormal> {
    let mapping = read_mapping_type(node);
    let reference = read_reference_type(node);
    let raw = node.child("Normals")?.extract_f64_values()?;
    if raw.len() < 3 || !raw.len().is_multiple_of(3) {
        return None;
    }
    let normals = raw
        .chunks_exact(3)
        .map(|c| [c[0], c[1], c[2]])
        .collect::<Vec<_>>();
    let indices = node
        .child("NormalsIndex")
        .and_then(FbxNode::extract_i32_values)
        .unwrap_or_default();
    if mapping == MappingType::Other || reference == ReferenceType::Other {
        return None;
    }
    Some(FbxLayerNormal {
        mapping,
        reference,
        normals,
        indices,
    })
}

fn parse_layer_uv(node: &FbxNode) -> Option<FbxLayerUv> {
    let element_index = node
        .properties
        .first()
        .and_then(FbxProperty::as_i64)
        .unwrap_or(0);
    let mapping = read_mapping_type(node);
    let reference = read_reference_type(node);
    let raw = node.child("UV")?.extract_f64_values()?;
    if raw.len() < 2 || !raw.len().is_multiple_of(2) {
        return None;
    }
    let uvs = raw
        .chunks_exact(2)
        .map(|c| [c[0], c[1]])
        .collect::<Vec<_>>();
    let indices = node
        .child("UVIndex")
        .and_then(FbxNode::extract_i32_values)
        .unwrap_or_default();
    if mapping == MappingType::Other || reference == ReferenceType::Other {
        return None;
    }
    Some(FbxLayerUv {
        element_index,
        mapping,
        reference,
        uvs,
        indices,
    })
}

fn parse_layer_color(node: &FbxNode) -> Option<FbxLayerColor> {
    let mapping = read_mapping_type(node);
    let reference = read_reference_type(node);
    let raw = node.child("Colors")?.extract_f64_values()?;
    if raw.len() < 4 || !raw.len().is_multiple_of(4) {
        return None;
    }
    let colors = raw
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect::<Vec<_>>();
    let indices = node
        .child("ColorIndex")
        .and_then(FbxNode::extract_i32_values)
        .unwrap_or_default();
    if mapping == MappingType::Other || reference == ReferenceType::Other {
        return None;
    }
    Some(FbxLayerColor {
        mapping,
        reference,
        colors,
        indices,
    })
}

fn parse_layer_material(node: &FbxNode) -> Option<FbxLayerMaterial> {
    let mapping = read_mapping_type(node);
    if !matches!(mapping, MappingType::ByPolygon | MappingType::AllSame) {
        return None;
    }
    let materials = node.child("Materials")?.extract_i32_values()?;
    if materials.is_empty() {
        return None;
    }
    Some(FbxLayerMaterial { mapping, materials })
}

fn resolve_index(
    mapping: MappingType,
    reference: ReferenceType,
    indices: &[i32],
    vertex_idx: usize,
    corner_idx: usize,
    polygon_idx: usize,
) -> Option<usize> {
    let slot = match mapping {
        MappingType::AllSame => 0,
        MappingType::ByPolygon => polygon_idx,
        MappingType::ByPolygonVertex => corner_idx,
        MappingType::ByVertice => vertex_idx,
        MappingType::Other => return None,
    };
    match reference {
        ReferenceType::Direct => Some(slot),
        ReferenceType::IndexToDirect => {
            let raw = *indices.get(slot)?;
            usize::try_from(raw).ok()
        }
        ReferenceType::Other => None,
    }
}

fn normalize_unit(v: [f64; 3]) -> Option<FiniteVector3> {
    if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
        return None;
    }
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-24 {
        return None;
    }
    let inv = 1.0 / len_sq.sqrt();
    FiniteVector3::new(Vector3::new(v[0] * inv, v[1] * inv, v[2] * inv))
}

/// Applies the inverse-transpose of a 3x3 linear matrix to a normal vector.
fn transform_normal(inv_t: &[[f64; 3]; 3], n: [f64; 3]) -> [f64; 3] {
    [
        inv_t[0][0] * n[0] + inv_t[0][1] * n[1] + inv_t[0][2] * n[2],
        inv_t[1][0] * n[0] + inv_t[1][1] * n[1] + inv_t[1][2] * n[2],
        inv_t[2][0] * n[0] + inv_t[2][1] * n[1] + inv_t[2][2] * n[2],
    ]
}

/// Builds the appropriate CADIR [`TessellationMesh`] (unshaded `List`, per-vertex
/// `ShadedList`, or per-corner `CornerShadedList`) with optional normal matrix.
pub(crate) fn build_tessellation_mesh(
    vertices: Vec<FinitePoint3>,
    faces: &[TriangulatedFace],
    layer_normal: Option<&FbxLayerNormal>,
    normal_inv_t: Option<&[[f64; 3]; 3]>,
) -> TessellationMesh<FinitePoint3, FiniteVector3> {
    let raw_tris = faces.iter().map(|f| f.vertices).collect::<Vec<_>>();
    let Some(ln) = layer_normal else {
        return TessellationMesh::List {
            vertices,
            triangles: raw_tris,
        };
    };

    let map_normal = |n: [f64; 3]| -> Option<FiniteVector3> {
        let transformed = match normal_inv_t {
            Some(m) => transform_normal(m, n),
            None => n,
        };
        normalize_unit(transformed)
    };

    if ln.mapping == MappingType::ByVertice {
        let mut shaded = Vec::with_capacity(vertices.len());
        let mut ok = true;
        for (v_idx, &pos) in vertices.iter().enumerate() {
            let Some(norm) = resolve_index(ln.mapping, ln.reference, &ln.indices, v_idx, 0, 0)
                .and_then(|idx| ln.normals.get(idx))
                .copied()
                .and_then(map_normal)
            else {
                ok = false;
                break;
            };
            shaded.push(ShadedVertex {
                position: pos,
                normal: norm,
            });
        }
        if ok {
            return TessellationMesh::ShadedList {
                vertices: shaded,
                triangles: raw_tris,
            };
        }
    } else {
        let mut shaded_tris = Vec::with_capacity(faces.len());
        let mut ok = true;
        for face in faces {
            let mut corner_normals = Vec::with_capacity(3);
            for k in 0..3 {
                let v_idx = cadmpeg_core::decode::index_from_u32(face.vertices[k]);
                let c_idx = face.corners[k];
                let Some(norm) = resolve_index(
                    ln.mapping,
                    ln.reference,
                    &ln.indices,
                    v_idx,
                    c_idx,
                    face.polygon,
                )
                .and_then(|idx| ln.normals.get(idx))
                .copied()
                .and_then(map_normal) else {
                    ok = false;
                    break;
                };
                corner_normals.push(norm);
            }
            if !ok || corner_normals.len() != 3 {
                ok = false;
                break;
            }
            shaded_tris.push(ShadedTriangle {
                corners: face.vertices,
                normals: [corner_normals[0], corner_normals[1], corner_normals[2]],
            });
        }
        if ok {
            return TessellationMesh::CornerShadedList {
                vertices,
                triangles: shaded_tris,
            };
        }
    }

    TessellationMesh::List {
        vertices,
        triangles: raw_tris,
    }
}

/// Lowers all extracted FBX `LayerElementUV` channels into CADIR [`TextureCoordinates`]
/// named `"uv0"`, `"uv1"`, ... in sorted channel order.
pub(crate) fn build_all_uv_coordinates(
    layer_uvs: &[FbxLayerUv],
    vertex_count: usize,
    faces: &[TriangulatedFace],
) -> Vec<TextureCoordinates> {
    let mut out = Vec::with_capacity(layer_uvs.len());
    for (slot, layer_uv) in layer_uvs.iter().enumerate() {
        let Some(name) = NonBlankString::new(format!("uv{slot}")) else {
            continue;
        };
        if let Some(coords) = build_uv_coordinates(layer_uv, name, vertex_count, faces) {
            out.push(coords);
        }
    }
    out
}

/// Lowers one FBX `LayerElementUV` into CADIR [`TextureCoordinates`] with the given name.
fn build_uv_coordinates(
    layer_uv: &FbxLayerUv,
    name: NonBlankString,
    vertex_count: usize,
    faces: &[TriangulatedFace],
) -> Option<TextureCoordinates> {
    if layer_uv.mapping == MappingType::ByVertice {
        let mut values = Vec::with_capacity(vertex_count);
        for v_idx in 0..vertex_count {
            let uv_idx = resolve_index(
                layer_uv.mapping,
                layer_uv.reference,
                &layer_uv.indices,
                v_idx,
                0,
                0,
            )?;
            let &[u, v] = layer_uv.uvs.get(uv_idx)?;
            values.push(FinitePoint2::new(Point2::new(u, v))?);
        }
        return Some(TextureCoordinates {
            values,
            ..TextureCoordinates::new(name, TextureCoordinateAddressing::Vertex)
        });
    }

    let capacity = faces.len().checked_mul(3)?;
    let mut values = Vec::with_capacity(capacity);
    for face in faces {
        for k in 0..3 {
            let v_idx = cadmpeg_core::decode::index_from_u32(face.vertices[k]);
            let uv_idx = resolve_index(
                layer_uv.mapping,
                layer_uv.reference,
                &layer_uv.indices,
                v_idx,
                face.corners[k],
                face.polygon,
            )?;
            let &[u, v] = layer_uv.uvs.get(uv_idx)?;
            values.push(FinitePoint2::new(Point2::new(u, v))?);
        }
    }
    Some(TextureCoordinates {
        values,
        ..TextureCoordinates::new(name, TextureCoordinateAddressing::Corner)
    })
}

/// Lowers FBX `LayerElementColor` into CADIR [`MeshColors`].
pub(crate) fn build_mesh_colors(
    layer_color: &FbxLayerColor,
    vertex_count: usize,
    faces: &[TriangulatedFace],
) -> Option<MeshColors> {
    let to_color = |[r, g, b, a]: [f64; 4]| Color::new(r, g, b, a);
    match layer_color.mapping {
        MappingType::ByVertice => {
            let mut values = Vec::with_capacity(vertex_count);
            for v_idx in 0..vertex_count {
                let c_idx = resolve_index(
                    layer_color.mapping,
                    layer_color.reference,
                    &layer_color.indices,
                    v_idx,
                    0,
                    0,
                )?;
                let rgba = *layer_color.colors.get(c_idx)?;
                values.push(to_color(rgba)?);
            }
            Some(MeshColors {
                values,
                ..MeshColors::new(ColorAddressing::Vertex)
            })
        }
        MappingType::ByPolygon | MappingType::AllSame => {
            let mut values = Vec::with_capacity(faces.len());
            for face in faces {
                let c_idx = resolve_index(
                    layer_color.mapping,
                    layer_color.reference,
                    &layer_color.indices,
                    0,
                    0,
                    face.polygon,
                )?;
                let rgba = *layer_color.colors.get(c_idx)?;
                values.push(to_color(rgba)?);
            }
            Some(MeshColors {
                values,
                ..MeshColors::new(ColorAddressing::Triangle)
            })
        }
        MappingType::ByPolygonVertex => {
            let capacity = faces.len().checked_mul(3)?;
            let mut values = Vec::with_capacity(capacity);
            for face in faces {
                for k in 0..3 {
                    let v_idx = cadmpeg_core::decode::index_from_u32(face.vertices[k]);
                    let c_idx = resolve_index(
                        layer_color.mapping,
                        layer_color.reference,
                        &layer_color.indices,
                        v_idx,
                        face.corners[k],
                        face.polygon,
                    )?;
                    let rgba = *layer_color.colors.get(c_idx)?;
                    values.push(to_color(rgba)?);
                }
            }
            Some(MeshColors {
                values,
                ..MeshColors::new(ColorAddressing::Corner)
            })
        }
        MappingType::Other => None,
    }
}

/// Builds a complete CADIR triangle-group partition keyed by material slot index.
///
/// Returns `(groups, slot_to_group_name)`. If a single slot covers the entire
/// mesh or any triangle lacks a valid non-negative material slot, returns `None`.
pub(crate) fn build_material_groups(
    layer_mat: &FbxLayerMaterial,
    faces: &[TriangulatedFace],
) -> Option<(Vec<TessellationTriangleGroup>, BTreeMap<usize, String>)> {
    if faces.is_empty() {
        return None;
    }
    let mut by_slot: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (tri_idx, face) in faces.iter().enumerate() {
        let raw_slot = match layer_mat.mapping {
            MappingType::AllSame => *layer_mat.materials.first()?,
            MappingType::ByPolygon => *layer_mat.materials.get(face.polygon)?,
            _ => return None,
        };
        let slot = usize::try_from(raw_slot).ok()?;
        let tri_ord = u32::try_from(tri_idx).ok()?;
        by_slot.entry(slot).or_default().push(tri_ord);
    }

    if by_slot.is_empty() {
        return None;
    }

    let mut groups = Vec::with_capacity(by_slot.len());
    let mut slot_names = BTreeMap::new();
    for (slot, triangles) in by_slot {
        let group_name = format!("mat-{slot}");
        slot_names.insert(slot, group_name.clone());
        groups.push(TessellationTriangleGroup::new(Some(group_name), triangles));
    }
    Some((groups, slot_names))
}
