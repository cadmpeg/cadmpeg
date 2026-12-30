// SPDX-License-Identifier: Apache-2.0
//! Bounded decoding for ECMA-363 Universal 3D streams and 3D PDF containers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId, SavedViewId, TessellationId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{Meshed, ShadedTriangle, Tessellation, TessellationMesh};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::views::SavedView;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, OpenedU3dStream};
use crate::dialect::{self, U3dDialect};
use crate::loss::U3dLossCode;
use crate::u3d::{U3dBaseMesh, U3dMetadataValue, U3dNodeKind};

/// Maximum file-header metadata entries mirrored into `SourceMeta` attributes.
// resource-cap: MAX_EXPOSED_METADATA_ATTRS = 2
const MAX_EXPOSED_METADATA_ATTRS: usize = 64;

/// Affine matrix bottom-row tolerance when checking ECMA-363 4x4 node matrices.
const AFFINE_HOMOGENEOUS_TOL: f64 = 1.0e-5;

/// Decodes a standalone U3D stream or 3D PDF container into neutral [`CadIr`].
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses;
    let mut attributes = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let mut ir = CadIr::empty();

    let container_label = match opened.dialect {
        U3dDialect::Stream => "u3d-stream",
        U3dDialect::Pdf3d => "pdf-3d",
    };
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("u3d.container"),
        container_label.to_owned(),
    );

    if let Some(pdf_header) = &opened.pdf_header {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("u3d.pdf_version"),
            pdf_header.version.clone(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("pdf_version"),
            pdf_header.version.clone(),
        ));
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("u3d.pdf_stream_count"),
            opened.streams.len().to_string(),
        );
        declared.push((
            cadmpeg_core::nonblank_const!("u3d_stream_count"),
            opened.streams.len().to_string(),
        ));
        if let Some(first) = opened.streams.first() {
            if let Some(embedding) = first.embedding {
                insert_attribute(
                    &mut attributes,
                    cadmpeg_core::nonblank_const!("u3d.pdf_embedding"),
                    embedding.as_str().to_owned(),
                );
                declared.push((
                    cadmpeg_core::nonblank_const!("u3d_embedding"),
                    embedding.as_str().to_owned(),
                ));
            }
        }
        if !opened.unsupported_streams.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_unsupported_stream_count"),
                opened.unsupported_streams.len().to_string(),
            );
        }
        if opened.failed_stream_count > 0 {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_failed_stream_count"),
                opened.failed_stream_count.to_string(),
            );
        }
        if !opened.annotations.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_annotation_count"),
                opened.annotations.len().to_string(),
            );
        }
        if !opened.views.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_view_count"),
                opened.views.len().to_string(),
            );
        }
        if !opened.callouts.is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_callout_count"),
                opened.callouts.len().to_string(),
            );
        }
        if opened.unresolved_link_count > 0 {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_unresolved_link_count"),
                opened.unresolved_link_count.to_string(),
            );
        }
    }

    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);
    let mut has_compressed_faces = false;
    let mut has_progressive_continuations = false;
    let mut has_point_sets = false;
    let mut has_line_sets = false;
    let mut has_shading_resources = false;
    let mut has_unsupported_modifiers = false;
    let mut has_unsupported_blocks = false;
    let mut has_model_content = false;

    for (stream_idx, stream) in opened.streams.iter().enumerate() {
        if stream_idx == 0 {
            record_primary_stream_attributes(stream, &mut attributes, &mut declared);
        }

        let stream_has_model = !stream.parsed.nodes.is_empty()
            || !stream.parsed.mesh_declarations.is_empty()
            || !stream.parsed.base_meshes.is_empty()
            || !stream.parsed.point_sets.is_empty()
            || !stream.parsed.line_sets.is_empty()
            || !stream.parsed.materials.is_empty()
            || !stream.parsed.shader_names.is_empty()
            || !stream.parsed.texture_names.is_empty()
            || stream.parsed.progressive_mesh_continuations > 0
            || stream.parsed.point_set_continuations > 0
            || stream.parsed.line_set_continuations > 0;
        if stream_has_model {
            has_model_content = true;
        }

        if stream
            .parsed
            .base_meshes
            .iter()
            .any(|m| m.compressed_faces_pending)
        {
            has_compressed_faces = true;
        }
        if stream.parsed.progressive_mesh_continuations > 0 {
            has_progressive_continuations = true;
        }
        if !stream.parsed.point_sets.is_empty() || stream.parsed.point_set_continuations > 0 {
            has_point_sets = true;
        }
        if !stream.parsed.line_sets.is_empty() || stream.parsed.line_set_continuations > 0 {
            has_line_sets = true;
        }
        if !stream.parsed.materials.is_empty()
            || !stream.parsed.shader_names.is_empty()
            || !stream.parsed.texture_names.is_empty()
        {
            has_shading_resources = true;
        }
        if stream.parsed.unsupported_modifier_count > 0 {
            has_unsupported_modifiers = true;
        }
        if stream.parsed.unsupported_block_count > 0 {
            has_unsupported_blocks = true;
        }

        if holds_model {
            emit_stream_model(ctx, stream, stream_idx, &mut ir, &mut losses)?;
        }
    }

    if holds_model {
        for view in &opened.views {
            let camera = view.to_view_camera();
            let section = view.to_view_section();
            if camera.is_none() && section.is_none() {
                losses.push(U3dLossCode::PdfViewIncomplete.note(format!(
                    "PDF /Type /3DView obj {} {} lacks complete camera or cross-section data for neutral SavedView",
                    view.object_id.0, view.object_id.1
                )));
                continue;
            }
            let view_id = SavedViewId::mint(format!(
                "u3d:model:saved-view#pdf-obj-{}-{}",
                view.object_id.0, view.object_id.1
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d saved view id: {error}")))?;
            ctx.charge_entities(1, "U3D PDF saved view")?;
            let mut saved = SavedView::new(view_id, view.is_default);
            saved.name = view.display_name().map(str::to_owned);
            saved.camera = camera;
            saved.section = section;
            ir.model.saved_views.push(saved);
        }
        if !opened.callouts.is_empty() {
            losses.push(U3dLossCode::PmiSemanticsUnavailable.note(format!(
                "3D PDF carries {} graphic-only callout annotation(s); no semantic PMI requirement is inferred",
                opened.callouts.len()
            )));
        }
        if has_compressed_faces {
            losses.push(U3dLossCode::CompressedContinuationPending.note(
                "U3D arithmetic-coded CLOD Base Mesh Continuation face indices are pending decode",
            ));
        }
        if has_progressive_continuations {
            losses.push(U3dLossCode::ProgressiveContinuationPending.note(
                "U3D CLOD Progressive Mesh Continuation refinement blocks are pending decode",
            ));
        }
        if has_point_sets {
            losses.push(
                U3dLossCode::PointSetPending
                    .note("U3D Point Set declarations and continuations are pending decode"),
            );
        }
        if has_line_sets {
            losses.push(
                U3dLossCode::LineSetPending
                    .note("U3D Line Set declarations and continuations are pending decode"),
            );
        }
        if has_shading_resources {
            losses.push(U3dLossCode::ShadingResourcesPending.note(
                "U3D material, shader, and texture resources are not yet lowered to CADIR appearances",
            ));
        }
        if has_unsupported_modifiers {
            losses.push(U3dLossCode::UnsupportedModifier.note(
                "U3D modifier blocks (subdivision, animation, bone weight, 2D glyph, or CLOD) are unsupported",
            ));
        }
        if has_unsupported_blocks {
            losses.push(
                U3dLossCode::UnsupportedBlock
                    .note("U3D extension or unrecognized block types were skipped"),
            );
        }
    } else if has_model_content || !opened.views.is_empty() {
        body.source_holds(ArenaClass::Model);
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.dialect, declared),
        attributes,
    ));
    body.losses.extend(losses);
    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn record_primary_stream_attributes(
    stream: &OpenedU3dStream<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    let version = format!(
        "{}.{}",
        stream.header.major_version, stream.header.minor_version
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.version"),
        version.clone(),
    );
    declared.push((cadmpeg_core::nonblank_const!("version"), version));

    let profile = stream.header.profile_flags_label();
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.profile"),
        profile.clone(),
    );
    declared.push((cadmpeg_core::nonblank_const!("profile"), profile));

    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.character_encoding"),
        stream.header.character_encoding.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.declaration_size"),
        stream.header.declaration_size.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.file_size"),
        stream.header.file_size.to_string(),
    );
    if let Some(units) = stream.header.units_scaling_factor {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("u3d.units_scaling_factor"),
            format!("{units}"),
        );
    }

    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.block_count"),
        stream.parsed.total_block_count.to_string(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("blocks"),
        stream.parsed.total_block_count.to_string(),
    ));
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.node_count"),
        stream.parsed.nodes.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.mesh_declaration_count"),
        stream.parsed.mesh_declarations.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("u3d.base_mesh_count"),
        stream.parsed.base_meshes.len().to_string(),
    );
    if !stream.parsed.point_sets.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("u3d.point_set_count"),
            stream.parsed.point_sets.len().to_string(),
        );
    }
    if !stream.parsed.line_sets.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("u3d.line_set_count"),
            stream.parsed.line_sets.len().to_string(),
        );
    }
    if !stream.parsed.materials.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("u3d.material_count"),
            stream.parsed.materials.len().to_string(),
        );
    }
    if !stream.parsed.shader_names.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("u3d.shader_count"),
            stream.parsed.shader_names.len().to_string(),
        );
    }
    if !stream.parsed.texture_names.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("u3d.texture_count"),
            stream.parsed.texture_names.len().to_string(),
        );
    }

    for entry in stream
        .header
        .metadata
        .iter()
        .take(MAX_EXPOSED_METADATA_ATTRS)
    {
        if let U3dMetadataValue::String(ref text) = entry.value {
            let trimmed_key = entry.key.trim();
            if !trimmed_key.is_empty() && !text.is_empty() {
                if let Some(attr_key) = NonBlankString::new(format!("u3d.meta.{trimmed_key}")) {
                    attributes.insert(attr_key, text.clone());
                }
            }
        }
    }
}

fn emit_stream_model(
    ctx: &DecodeContext<'_>,
    stream: &OpenedU3dStream<'_>,
    stream_idx: usize,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (scale_to_mm, units_unspecified) = match stream.header.units_scaling_factor {
        Some(meters_per_unit) => (meters_per_unit * 1000.0, false),
        None => (1.0, true),
    };

    let scene_nodes: Vec<_> = stream
        .parsed
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, U3dNodeKind::Group | U3dNodeKind::Model))
        .collect();

    let mut mesh_owner_by_resource: BTreeMap<&str, ProductDefinitionId> = BTreeMap::new();
    let mut emitted_spatial_data = false;

    if !scene_nodes.is_empty() {
        let root_id =
            ProductDefinitionId::mint(format!("u3d:model:product#stream-{stream_idx}-root"))
                .map_err(|error| CodecError::malformed(format_args!("u3d root def id: {error}")))?;
        let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
        root_def.kind = Some(ProductDefinitionKind::Assembly);

        let mut node_def_ids: BTreeMap<&str, ProductDefinitionId> = BTreeMap::new();
        let mut child_defs: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();

        for (node_idx, node) in scene_nodes.iter().enumerate() {
            if node_def_ids.contains_key(node.name.as_str()) {
                continue;
            }
            let def_id = ProductDefinitionId::mint(format!(
                "u3d:model:product#stream-{stream_idx}-node-{node_idx}"
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d node def id: {error}")))?;
            let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
            def.kind = Some(match node.kind {
                U3dNodeKind::Group => ProductDefinitionKind::Group,
                U3dNodeKind::Model => ProductDefinitionKind::Part,
                U3dNodeKind::Light | U3dNodeKind::View => ProductDefinitionKind::Object,
            });
            if !node.name.trim().is_empty() {
                def.source_name = Some(node.name.clone());
            }
            if let Some(res_name) = node.resource_name.as_deref() {
                mesh_owner_by_resource
                    .entry(res_name)
                    .or_insert_with(|| def_id.clone());
            }
            node_def_ids.insert(node.name.as_str(), def_id.clone());
            child_defs.insert(def_id, def);
        }

        // Prevent cycles by tracking parent -> child edges.
        let mut parent_edges: BTreeSet<(String, String)> = BTreeSet::new();
        let mut occ_counter = 0_usize;

        for node in &scene_nodes {
            let Some(child_id) = node_def_ids.get(node.name.as_str()).cloned() else {
                continue;
            };
            let parents_to_link: Vec<(&str, Option<[f32; 16]>)> = if node.parents.is_empty() {
                vec![("", None)]
            } else {
                node.parents
                    .iter()
                    .map(|link| (link.parent_name.as_str(), Some(link.matrix)))
                    .collect()
            };

            for (parent_name, matrix) in parents_to_link {
                if !parent_name.is_empty() && parent_name == node.name {
                    continue;
                }
                let parent_id = if parent_name.is_empty() {
                    root_id.clone()
                } else if let Some(pid) = node_def_ids.get(parent_name) {
                    if would_create_cycle(parent_name, &node.name, &parent_edges) {
                        continue;
                    }
                    parent_edges.insert((parent_name.to_owned(), node.name.clone()));
                    pid.clone()
                } else {
                    root_id.clone()
                };

                let transform = matrix.and_then(|m| convert_u3d_matrix(m, scale_to_mm));
                if transform.is_some() {
                    emitted_spatial_data = true;
                }
                let occ_id = OccurrenceId::mint(format!(
                    "u3d:model:occurrence#stream-{stream_idx}-occ-{occ_counter}"
                ))
                .map_err(|error| CodecError::malformed(format_args!("u3d occ id: {error}")))?;
                occ_counter = occ_counter
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("u3d occurrence counter overflow"))?;

                let mut occ = Occurrence::new(occ_id.clone(), child_id.clone(), transform);
                if !node.name.trim().is_empty() {
                    occ.name = Some(node.name.clone());
                }
                if let Some(vis) = node.visibility {
                    occ.visible = Some(vis != 0);
                }

                ctx.charge_entities(1, "U3D occurrence")?;
                ir.model.occurrences.push(occ);
                if parent_id == root_id {
                    root_def.occurrences.push(occ_id);
                } else if let Some(parent_def) = child_defs.get_mut(&parent_id) {
                    parent_def.occurrences.push(occ_id);
                }
            }
        }

        ctx.charge_entities(1, "U3D root product definition")?;
        ir.model.product_definitions.push(root_def);
        for (_, def) in child_defs {
            ctx.charge_entities(1, "U3D node product definition")?;
            ir.model.product_definitions.push(def);
        }
    }

    for (mesh_idx, base_mesh) in stream.parsed.base_meshes.iter().enumerate() {
        if base_mesh.triangles.is_empty() {
            continue;
        }
        let owner = mesh_owner_by_resource.get(base_mesh.name.as_str()).cloned();
        if emit_mesh_with_args(
            ctx,
            &MeshEmitArgs {
                stream_idx,
                mesh_idx,
                base_mesh,
                scale_to_mm,
                owner,
            },
            ir,
            losses,
        )? {
            emitted_spatial_data = true;
        }
    }

    if units_unspecified && emitted_spatial_data {
        losses.push(U3dLossCode::UnitsUnspecified.note(
            "U3D file header omits Defined Units flag; coordinates kept at 1.0 unit = 1.0 mm",
        ));
    }

    Ok(())
}

fn would_create_cycle(
    proposed_parent: &str,
    proposed_child: &str,
    edges: &BTreeSet<(String, String)>,
) -> bool {
    if proposed_parent == proposed_child {
        return true;
    }
    let mut stack = vec![proposed_child];
    let mut visited = BTreeSet::new();
    while let Some(curr) = stack.pop() {
        if !visited.insert(curr) {
            continue;
        }
        for (p, c) in edges {
            if p == curr {
                if c == proposed_parent {
                    return true;
                }
                stack.push(c.as_str());
            }
        }
    }
    false
}

/// Converts an ECMA-363 row-vector 4x4 matrix `m[0..16]` (where translation is
/// in `m[12..15]`) into a CADIR column-vector affine [`Transform`].
fn convert_u3d_matrix(m: [f32; 16], scale_to_mm: f64) -> Option<Transform> {
    let m3 = f64::from(m[3]);
    let m7 = f64::from(m[7]);
    let m11 = f64::from(m[11]);
    let m15 = f64::from(m[15]);
    if m3.abs() > AFFINE_HOMOGENEOUS_TOL
        || m7.abs() > AFFINE_HOMOGENEOUS_TOL
        || m11.abs() > AFFINE_HOMOGENEOUS_TOL
        || (m15 - 1.0).abs() > AFFINE_HOMOGENEOUS_TOL
    {
        return None;
    }
    let rows = [
        [
            f64::from(m[0]),
            f64::from(m[4]),
            f64::from(m[8]),
            f64::from(m[12]) * scale_to_mm,
        ],
        [
            f64::from(m[1]),
            f64::from(m[5]),
            f64::from(m[9]),
            f64::from(m[13]) * scale_to_mm,
        ],
        [
            f64::from(m[2]),
            f64::from(m[6]),
            f64::from(m[10]),
            f64::from(m[14]) * scale_to_mm,
        ],
    ];
    Transform::affine(rows)
}

fn tessellation_lane_bytes(vertex_count: usize, triangle_count: usize) -> Result<u64, CodecError> {
    let positions = u64_from_index(vertex_count)
        .checked_mul(u64_from_index(std::mem::size_of::<FinitePoint3>()));
    let triangles =
        u64_from_index(triangle_count).checked_mul(u64_from_index(std::mem::size_of::<[u32; 3]>()));
    positions
        .zip(triangles)
        .and_then(|(p, t)| p.checked_add(t))
        .ok_or_else(|| CodecError::malformed("u3d mesh byte accounting overflow"))
}

struct MeshEmitArgs<'a> {
    stream_idx: usize,
    mesh_idx: usize,
    base_mesh: &'a U3dBaseMesh,
    scale_to_mm: f64,
    owner: Option<ProductDefinitionId>,
}

fn emit_mesh_with_args(
    ctx: &DecodeContext<'_>,
    args: &MeshEmitArgs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let base_mesh = args.base_mesh;
    let mut vertices = Vec::with_capacity(base_mesh.positions.len());
    for &[x, y, z] in &base_mesh.positions {
        let pt = Point3::new(
            f64::from(x) * args.scale_to_mm,
            f64::from(y) * args.scale_to_mm,
            f64::from(z) * args.scale_to_mm,
        );
        let Some(admitted) = FinitePoint3::new(pt) else {
            losses.push(U3dLossCode::MeshUnreadable.note(format!(
                "U3D base mesh `{}` contains non-finite vertex coordinate",
                base_mesh.name
            )));
            return Ok(false);
        };
        vertices.push(admitted);
    }

    let mesh = if let Some(ref raw_cn) = base_mesh.corner_normals {
        if raw_cn.len() == base_mesh.triangles.len() {
            let mut shaded = Vec::with_capacity(base_mesh.triangles.len());
            let mut all_finite = true;
            for (&corners, &tri_normals) in base_mesh.triangles.iter().zip(raw_cn.iter()) {
                let mut admitted_normals = [FiniteVector3::ZERO; 3];
                for (slot, &[nx, ny, nz]) in admitted_normals.iter_mut().zip(tri_normals.iter()) {
                    if let Some(v) = FiniteVector3::new(Vector3::new(
                        f64::from(nx),
                        f64::from(ny),
                        f64::from(nz),
                    )) {
                        *slot = v;
                    } else {
                        all_finite = false;
                        break;
                    }
                }
                if !all_finite {
                    break;
                }
                shaded.push(ShadedTriangle {
                    corners,
                    normals: admitted_normals,
                });
            }
            if all_finite {
                TessellationMesh::CornerShadedList {
                    vertices,
                    triangles: shaded,
                }
            } else {
                TessellationMesh::List {
                    vertices,
                    triangles: base_mesh.triangles.clone(),
                }
            }
        } else {
            TessellationMesh::List {
                vertices,
                triangles: base_mesh.triangles.clone(),
            }
        }
    } else {
        TessellationMesh::List {
            vertices,
            triangles: base_mesh.triangles.clone(),
        }
    };

    let lane_bytes = tessellation_lane_bytes(base_mesh.positions.len(), base_mesh.triangles.len())?;
    ctx.retain_bytes(lane_bytes, "retain U3D base mesh")?;

    let tess_id = TessellationId::mint(format!(
        "u3d:model:tessellation#stream-{}-mesh-{}",
        args.stream_idx, args.mesh_idx
    ))
    .map_err(|error| CodecError::malformed(format_args!("u3d tessellation id: {error}")))?;

    let tessellation = match Tessellation::from_parts(tess_id, mesh, Vec::new()) {
        Ok(tess) => match &args.owner {
            Some(def_id) => {
                let name = if base_mesh.name.trim().is_empty() {
                    None
                } else {
                    NonBlankString::new(base_mesh.name.clone())
                };
                tess.with_of(Meshed::Definition {
                    definition: def_id.clone(),
                    name,
                    color: None,
                    visible: None,
                })
            }
            None => tess,
        },
        Err(error) => {
            losses.push(U3dLossCode::MeshUnreadable.note(format!(
                "U3D base mesh `{}` failed tessellation admission: {error}",
                base_mesh.name
            )));
            return Ok(false);
        }
    };

    ctx.charge_entities(1, "U3D tessellation")?;
    ir.model.tessellations.push(tessellation);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::tessellation_lane_bytes;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::scalar::FinitePoint3;

    #[test]
    fn tessellation_lane_bytes_checks_overflow() {
        let expected = 3_u64 * u64::try_from(std::mem::size_of::<FinitePoint3>()).unwrap()
            + 2_u64 * u64::try_from(std::mem::size_of::<[u32; 3]>()).unwrap();
        assert_eq!(tessellation_lane_bytes(3, 2).expect("valid"), expected);
        #[cfg(target_pointer_width = "64")]
        assert!(matches!(
            tessellation_lane_bytes(usize::MAX, usize::MAX),
            Err(CodecError::Malformed(_))
        ));
    }
}
