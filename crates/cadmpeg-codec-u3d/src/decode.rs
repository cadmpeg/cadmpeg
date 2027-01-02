// SPDX-License-Identifier: Apache-2.0
//! Bounded decoding for ECMA-363 Universal 3D streams and 3D PDF containers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearanceTarget, TextureAssetId, TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CurveId, EdgeId, OccurrenceId, PointCloudId,
    PointId, ProductDefinitionId, RegionId, ShellId, TessellationId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteReal, FiniteVector3};
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, Meshed, ShadedTriangle, Tessellation, TessellationMesh,
    TessellationTriangleGroup, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Color, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, OpenedU3dStream};
use crate::dialect::{self, U3dDialect};
use crate::loss::U3dLossCode;
use crate::pdf_views;
use crate::texture::{self, ResolvedTexture};
use crate::u3d::{
    U3dBaseMesh, U3dLineSet, U3dLitTextureShader, U3dMaterial, U3dMetadataValue, U3dNodeKind,
    U3dPointSet, U3dShadingModifier,
};

/// Maximum file-header metadata entries mirrored into `SourceMeta` attributes.
// resource-cap: MAX_EXPOSED_METADATA_ATTRS = 2
const MAX_EXPOSED_METADATA_ATTRS: usize = 64;

/// Affine matrix bottom-row tolerance when checking ECMA-363 4x4 node matrices.
const AFFINE_HOMOGENEOUS_TOL: f64 = 1.0e-5;

/// Decodes a standalone U3D stream or 3D PDF container into neutral [`CadIr`].
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let mut opened = container::open(ctx, root)?;
    let mut losses = std::mem::take(&mut opened.losses);
    let mut given_up = std::mem::take(&mut opened.given_up);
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

    if let Some(pdf_header) = opened.pdf_header() {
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
        if !opened.unsupported_streams().is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_unsupported_stream_count"),
                opened.unsupported_streams().len().to_string(),
            );
        }
        if opened.failed_stream_count > 0 {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_failed_stream_count"),
                opened.failed_stream_count.to_string(),
            );
        }
        if !opened.annotations().is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_annotation_count"),
                opened.annotations().len().to_string(),
            );
        }
        if !opened.views().is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_view_count"),
                opened.views().len().to_string(),
            );
        }
        if !opened.callouts().is_empty() {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_callout_count"),
                opened.callouts().len().to_string(),
            );
        }
        if opened.unresolved_link_count() > 0 {
            insert_attribute(
                &mut attributes,
                cadmpeg_core::nonblank_const!("u3d.pdf_unresolved_link_count"),
                opened.unresolved_link_count().to_string(),
            );
        }
    }

    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);
    let mut has_compressed_faces = false;
    let mut has_progressive_pending = false;
    let mut has_point_set_pending = false;
    let mut has_line_set_pending = false;
    let mut pending_shading_reasons: Vec<String> = Vec::new();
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
            || !stream.parsed.decoded_point_sets.is_empty()
            || !stream.parsed.line_sets.is_empty()
            || !stream.parsed.decoded_line_sets.is_empty()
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
        if stream.parsed.progressive_mesh_failed > 0
            || stream
                .parsed
                .base_meshes
                .iter()
                .any(|m| m.progressive_texcoord_diffs_omitted)
        {
            has_progressive_pending = true;
        }
        let decoded_point_names: BTreeSet<&str> = stream
            .parsed
            .decoded_point_sets
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        if stream.parsed.point_set_failed > 0
            || stream
                .parsed
                .point_sets
                .iter()
                .any(|d| !decoded_point_names.contains(d.name.as_str()))
        {
            has_point_set_pending = true;
        }
        let decoded_line_names: BTreeSet<&str> = stream
            .parsed
            .decoded_line_sets
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        if stream.parsed.line_set_failed > 0
            || stream
                .parsed
                .line_sets
                .iter()
                .any(|d| !decoded_line_names.contains(d.name.as_str()))
        {
            has_line_set_pending = true;
        }
        let material_names: BTreeSet<&str> = stream
            .parsed
            .materials
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        let resolved_textures = texture::resolve_textures(
            &stream.parsed.texture_declarations,
            &stream.parsed.texture_continuations,
        );
        let embedded_tex_names: BTreeSet<&str> = resolved_textures
            .iter()
            .filter_map(|t| match t {
                ResolvedTexture::Embedded { name, .. } => Some(name.as_str()),
                ResolvedTexture::Pending { .. } => None,
            })
            .collect();
        for tex in &resolved_textures {
            if let ResolvedTexture::Pending { name, reason } = tex {
                pending_shading_reasons.push(format!("{name}: {reason}"));
            }
        }
        let declared_tex_names: BTreeSet<&str> = stream
            .parsed
            .texture_declarations
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        for name in &stream.parsed.texture_names {
            if !declared_tex_names.contains(name.as_str()) {
                pending_shading_reasons.push(format!("{name}: unreadable texture declaration"));
            }
        }
        for shader in &stream.parsed.shaders {
            if !shader.material_name.is_empty()
                && !material_names.contains(shader.material_name.as_str())
            {
                pending_shading_reasons.push(format!(
                    "unresolved shader material `{}`",
                    shader.material_name
                ));
            }
            for layer in &shader.texture_layers {
                if !embedded_tex_names.contains(layer.texture_name.as_str()) {
                    pending_shading_reasons.push(format!(
                        "unbound texture layer `{}` on shader `{}`",
                        layer.texture_name, shader.name
                    ));
                }
            }
        }
        if stream.parsed.unsupported_modifier_count > 0 {
            has_unsupported_modifiers = true;
        }
        if stream.parsed.unsupported_block_count > 0 {
            has_unsupported_blocks = true;
        }

        if holds_model {
            let stream_outcome = ctx.run_part(|| {
                emit_stream_model(
                    ctx,
                    stream,
                    stream_idx,
                    &resolved_textures,
                    &mut ir,
                    &mut losses,
                    &mut given_up,
                )
            })?;
            if let Err(error) = stream_outcome {
                let part = Part::new("u3d", "stream-model", stream.view, [ArenaClass::Model])
                    .named(format!("u3d-stream[{stream_idx}]"))
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            }
        }
    }

    if holds_model {
        let primary_scale_to_mm = opened
            .streams
            .first()
            .and_then(|s| s.header.units_scaling_factor)
            .map_or(1.0, |m| {
                m * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get()
            });
        let views_outcome = ctx.run_part(|| {
            pdf_views::apply_pdf_views_and_nodes(
                ctx,
                opened.views(),
                primary_scale_to_mm,
                &mut ir,
                &mut losses,
            )
        })?;
        if let Err(error) = views_outcome {
            let part = Part::at("u3d", "pdf-views", 0, &[], [ArenaClass::Model])
                .named("pdf-3dviews")
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
        }
        if let Some(note) = opened
            .pdf
            .as_ref()
            .and_then(cadmpeg_pdf::PdfExtraction::graphic_annotation_note)
        {
            losses.push(U3dLossCode::PmiSemanticsUnavailable.note(note));
        }
        losses.extend(
            opened
                .pdf
                .iter()
                .flat_map(cadmpeg_pdf::PdfExtraction::attachment_notes)
                .map(|note| U3dLossCode::PdfAttachmentNotDecoded.note(note)),
        );
        if has_compressed_faces {
            losses.push(U3dLossCode::CompressedContinuationPending.note(
                "U3D arithmetic-coded CLOD Base Mesh Continuation face indices are pending decode",
            ));
        }
        if has_progressive_pending
            && !losses
                .iter()
                .any(|l| l.code.local_code() == "mesh.progressive-continuation-pending")
        {
            losses.push(U3dLossCode::ProgressiveContinuationPending.note(
                "U3D CLOD Progressive Mesh Continuation omitted optional texture coordinate diffs",
            ));
        }
        if has_point_set_pending
            && !losses
                .iter()
                .any(|l| l.code.local_code() == "point-set.decode-pending")
        {
            losses
                .push(U3dLossCode::PointSetPending.note(
                    "U3D Point Set declaration lacks a decoded Point Set Continuation block",
                ));
        }
        if has_line_set_pending
            && !losses
                .iter()
                .any(|l| l.code.local_code() == "line-set.decode-pending")
        {
            losses.push(
                U3dLossCode::LineSetPending
                    .note("U3D Line Set declaration lacks a decoded Line Set Continuation block"),
            );
        }
        if !pending_shading_reasons.is_empty() {
            let mut unique: Vec<String> = Vec::new();
            for reason in pending_shading_reasons {
                if !unique.contains(&reason) {
                    unique.push(reason);
                }
            }
            losses.push(U3dLossCode::ShadingResourcesPending.note(format!(
                "U3D shading resources incomplete ({})",
                unique.join("; ")
            )));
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
    } else if has_model_content || !opened.views().is_empty() {
        body.source_holds(ArenaClass::Model);
    }

    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;

    ir.source = Some(SourceMeta::classified(
        dialect::layers(opened.dialect, declared),
        attributes,
    ));
    body.losses.extend(losses);
    body.transfer = DecodeTransfer::at(ctx.depth(), ir.has_transferred_geometry());
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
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
    resolved_textures: &[ResolvedTexture],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let (scale_to_mm, units_unspecified) = match stream.header.units_scaling_factor {
        Some(meters_per_unit) => (
            meters_per_unit * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get(),
            false,
        ),
        None => (1.0, true),
    };

    let scene_nodes: Vec<_> = stream
        .parsed
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, U3dNodeKind::Group | U3dNodeKind::Model))
        .collect();

    let mut mesh_owner_by_resource: BTreeMap<&str, ProductDefinitionId> = BTreeMap::new();
    let mut node_name_by_resource: BTreeMap<&str, &str> = BTreeMap::new();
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
                losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(format!(
                    "node `{}` at index {node_idx} repeats an earlier node name; kept the first definition",
                    node.name
                )));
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
                if let Some(existing) = mesh_owner_by_resource.get(res_name) {
                    losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(format!(
                        "resource `{res_name}` is also named by node `{}` (index {node_idx}); kept owner {existing}",
                        node.name
                    )));
                } else {
                    mesh_owner_by_resource.insert(res_name, def_id.clone());
                }
                node_name_by_resource
                    .entry(res_name)
                    .or_insert(node.name.as_str());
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
                    losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(format!(
                        "node `{}` names itself as parent; edge skipped",
                        node.name
                    )));
                    continue;
                }
                let parent_id = if parent_name.is_empty() {
                    root_id.clone()
                } else if let Some(pid) = node_def_ids.get(parent_name) {
                    if would_create_cycle(parent_name, &node.name, &parent_edges) {
                        losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(format!(
                            "parent edge `{parent_name}` -> `{}` would create a cycle; edge skipped",
                            node.name
                        )));
                        continue;
                    }
                    parent_edges.insert((parent_name.to_owned(), node.name.clone()));
                    pid.clone()
                } else {
                    losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(format!(
                        "node `{}` references missing parent `{parent_name}`; attached to root",
                        node.name
                    )));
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

    let embedded_assets_by_name = emit_texture_assets(ctx, stream_idx, resolved_textures, ir)?;
    let appearances_by_name = emit_appearances(
        ctx,
        stream_idx,
        &stream.parsed.materials,
        &stream.parsed.shaders,
        &embedded_assets_by_name,
        ir,
        losses,
    )?;
    let shaders_by_name: BTreeMap<&str, &U3dLitTextureShader> = stream
        .parsed
        .shaders
        .iter()
        .map(|s| (s.name.as_str(), s))
        .collect();
    let shading_mods_by_chain: BTreeMap<&str, &U3dShadingModifier> = stream
        .parsed
        .shading_modifiers
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();

    for (mesh_idx, base_mesh) in stream.parsed.base_meshes.iter().enumerate() {
        if base_mesh.triangles.is_empty() {
            continue;
        }
        let owner = mesh_owner_by_resource.get(base_mesh.name.as_str()).cloned();
        let shading_mod = shading_mods_by_chain
            .get(base_mesh.name.as_str())
            .copied()
            .or_else(|| {
                node_name_by_resource
                    .get(base_mesh.name.as_str())
                    .and_then(|node_name| shading_mods_by_chain.get(node_name).copied())
            });
        let mesh_outcome = ctx.run_part(|| {
            emit_mesh_with_args(
                ctx,
                &MeshEmitArgs {
                    stream_idx,
                    mesh_idx,
                    base_mesh,
                    scale_to_mm,
                    owner,
                    shading_mod,
                    shaders_by_name: &shaders_by_name,
                    appearances_by_name: &appearances_by_name,
                },
                ir,
                losses,
            )
        })?;
        match mesh_outcome {
            Ok(true) => emitted_spatial_data = true,
            Ok(false) => {}
            Err(error) => {
                let part = Part::at("u3d", "mesh", 0, &[], [ArenaClass::Model])
                    .named(&base_mesh.name)
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(U3dLossCode::MeshUnreadable.note(format!(
                    "U3D base mesh `{}` could not be emitted",
                    base_mesh.name
                )));
            }
        }
    }

    for (point_idx, point_set) in stream.parsed.decoded_point_sets.iter().enumerate() {
        if point_set.positions.is_empty() {
            continue;
        }
        let owner = match mesh_owner_by_resource.get(point_set.name.as_str()).cloned() {
            Some(def_id) => def_id,
            None => ensure_fallback_product_def(
                ctx,
                ir,
                format!("u3d:model:product#stream-{stream_idx}-point-set-{point_idx}"),
                &point_set.name,
            )?,
        };
        let ps_outcome = ctx.run_part(|| {
            emit_point_set(
                ctx,
                &PointSetEmitArgs {
                    stream_idx,
                    point_idx,
                    point_set,
                    scale_to_mm,
                    owner,
                },
                ir,
                losses,
            )
        })?;
        match ps_outcome {
            Ok(true) => emitted_spatial_data = true,
            Ok(false) => {}
            Err(error) => {
                let part = Part::at("u3d", "point-set", 0, &[], [ArenaClass::Model])
                    .named(&point_set.name)
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(U3dLossCode::PointSetPending.note(format!(
                    "U3D point set `{}` could not be emitted",
                    point_set.name
                )));
            }
        }
    }

    for (line_idx, line_set) in stream.parsed.decoded_line_sets.iter().enumerate() {
        if line_set.segments.is_empty() {
            continue;
        }
        let owner = match mesh_owner_by_resource.get(line_set.name.as_str()).cloned() {
            Some(def_id) => Some(def_id),
            None => Some(ensure_fallback_product_def(
                ctx,
                ir,
                format!("u3d:model:product#stream-{stream_idx}-line-set-{line_idx}"),
                &line_set.name,
            )?),
        };
        let ls_outcome = ctx.run_part(|| {
            emit_line_set(
                ctx,
                &LineSetEmitArgs {
                    stream_idx,
                    line_idx,
                    line_set,
                    scale_to_mm,
                    owner,
                },
                ir,
                losses,
            )
        })?;
        match ls_outcome {
            Ok(true) => emitted_spatial_data = true,
            Ok(false) => {}
            Err(error) => {
                let part = Part::at("u3d", "line-set", 0, &[], [ArenaClass::Model])
                    .named(&line_set.name)
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                losses.push(U3dLossCode::LineSetPending.note(format!(
                    "U3D line set `{}` could not be emitted",
                    line_set.name
                )));
            }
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
    shading_mod: Option<&'a U3dShadingModifier>,
    shaders_by_name: &'a BTreeMap<&'a str, &'a U3dLitTextureShader>,
    appearances_by_name: &'a BTreeMap<String, AppearanceId>,
}

fn emit_texture_assets(
    ctx: &DecodeContext<'_>,
    stream_idx: usize,
    resolved_textures: &[ResolvedTexture],
    ir: &mut CadIr,
) -> Result<BTreeMap<String, AssetId>, CodecError> {
    let mut map: BTreeMap<String, AssetId> = BTreeMap::new();
    for (tex_idx, tex) in resolved_textures.iter().enumerate() {
        let ResolvedTexture::Embedded {
            name,
            media_type,
            bytes,
        } = tex
        else {
            continue;
        };
        if map.contains_key(name) {
            continue;
        }
        let asset_id = AssetId::mint(format!("u3d:model:asset#stream-{stream_idx}-tex-{tex_idx}"))
            .map_err(|error| {
                CodecError::malformed(format_args!("u3d texture asset id: {error}"))
            })?;
        let display_name = if name.trim().is_empty() {
            None
        } else {
            Some(name.as_str())
        };
        if let Some(asset) = Asset::embed(
            ctx,
            "retain U3D embedded texture",
            asset_id.clone(),
            display_name,
            Some(*media_type),
            bytes,
        )? {
            ctx.charge_entities(1, "U3D embedded texture asset")?;
            ir.model.assets.push(asset);
            map.insert(name.clone(), asset_id);
        }
    }
    Ok(map)
}

fn emit_appearances(
    ctx: &DecodeContext<'_>,
    stream_idx: usize,
    materials: &[U3dMaterial],
    shaders: &[U3dLitTextureShader],
    embedded_assets_by_name: &BTreeMap<String, AssetId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, AppearanceId>, CodecError> {
    let mut map: BTreeMap<String, AppearanceId> = BTreeMap::new();
    let mut clamped_materials = Vec::new();
    for (mat_idx, mat) in materials.iter().enumerate() {
        if map.contains_key(&mat.name) {
            continue;
        }
        let app_id = AppearanceId::mint(format!(
            "u3d:model:appearance#stream-{stream_idx}-mat-{mat_idx}"
        ))
        .map_err(|error| CodecError::malformed(format_args!("u3d appearance id: {error}")))?;
        let mut appearance = Appearance::new(app_id.clone());
        if !mat.name.trim().is_empty() {
            appearance.name = Some(mat.name.clone());
        }
        appearance.schema = Some("u3d-material".to_owned());

        let mut out_of_range = false;
        let mut unit = |value: f64| {
            out_of_range |= !(0.0..=1.0).contains(&value);
            value.clamp(0.0, 1.0)
        };

        let r = f64::from(mat.diffuse[0]);
        let g = f64::from(mat.diffuse[1]);
        let b = f64::from(mat.diffuse[2]);
        let a = f64::from(mat.opacity);
        if r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite() {
            appearance.base_color = Color::new(unit(r), unit(g), unit(b), unit(a));
        }

        let refl = f64::from(mat.reflectivity);
        if refl.is_finite() {
            let clamped_refl = unit(refl);
            if let Some(val) = FiniteReal::new(clamped_refl) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("reflectivity"), val);
            }
            if let Some(val) = FiniteReal::new(1.0 - clamped_refl) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("roughness"), val);
            }
        }
        if a.is_finite() {
            if let Some(val) = FiniteReal::new(unit(a)) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("opacity"), val);
            }
        }
        for (key, raw) in [
            (cadmpeg_core::nonblank_const!("ambient_r"), mat.ambient[0]),
            (cadmpeg_core::nonblank_const!("ambient_g"), mat.ambient[1]),
            (cadmpeg_core::nonblank_const!("ambient_b"), mat.ambient[2]),
            (cadmpeg_core::nonblank_const!("specular_r"), mat.specular[0]),
            (cadmpeg_core::nonblank_const!("specular_g"), mat.specular[1]),
            (cadmpeg_core::nonblank_const!("specular_b"), mat.specular[2]),
            (cadmpeg_core::nonblank_const!("emissive_r"), mat.emissive[0]),
            (cadmpeg_core::nonblank_const!("emissive_g"), mat.emissive[1]),
            (cadmpeg_core::nonblank_const!("emissive_b"), mat.emissive[2]),
        ] {
            if let Some(val) = FiniteReal::new(f64::from(raw)) {
                appearance.properties.insert(key, val);
            }
        }

        for shader in shaders {
            if shader.material_name != mat.name {
                continue;
            }
            for layer in &shader.texture_layers {
                let Some(asset_id) = embedded_assets_by_name.get(&layer.texture_name) else {
                    continue;
                };
                let slot = if layer.channel_bit == 0 {
                    "generic_diffuse".to_owned()
                } else {
                    format!("u3d_layer_{}", layer.channel_bit)
                };
                let already_bound = appearance.textures.iter().any(|t| {
                    t.slot == slot && t.asset_guid == TextureAssetId::Asset(asset_id.clone())
                });
                if already_bound {
                    continue;
                }
                let mut mapping = TextureMap2d::new();
                mapping.map_channel = Some(u32::from(layer.channel_bit));
                mapping.coordinates = Some(cadmpeg_core::nonblank_const!("uv0"));
                if let Some(rep) = layer.repeat {
                    mapping.repeat_u = Some(rep);
                    mapping.repeat_v = Some(rep);
                }
                appearance.textures.push(TextureRef {
                    bump: None,
                    urn: None,
                    ..TextureRef::new(
                        TextureAssetId::Asset(asset_id.clone()),
                        slot,
                        "u3d-texture".to_owned(),
                        mapping,
                    )
                });
            }
        }

        ctx.charge_entities(1, "U3D appearance")?;
        if out_of_range {
            clamped_materials.push(mat_idx);
        }
        ir.model.appearances.push(appearance);
        map.insert(mat.name.clone(), app_id);
    }
    if !clamped_materials.is_empty() {
        losses.push(U3dLossCode::MaterialValueClamped.note(format!(
            "{} material(s) state a colour or surface value outside 0 to 1; the value is moved to the range.",
            clamped_materials.len()
        )));
    }
    Ok(map)
}

fn ensure_fallback_product_def(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    minted_id: String,
    name: &str,
) -> Result<ProductDefinitionId, CodecError> {
    let def_id = ProductDefinitionId::mint(minted_id)
        .map_err(|error| CodecError::malformed(format_args!("u3d product def id: {error}")))?;
    let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
    def.kind = Some(ProductDefinitionKind::Part);
    if !name.trim().is_empty() {
        def.source_name = Some(name.to_owned());
    }
    ctx.charge_entities(1, "U3D primitive product definition")?;
    ir.model.product_definitions.push(def);
    Ok(def_id)
}

fn resolve_shading_appearance<'a>(
    shading_id: u32,
    shading_mod: Option<&'a U3dShadingModifier>,
    shaders_by_name: &'a BTreeMap<&'a str, &'a U3dLitTextureShader>,
    appearances_by_name: &'a BTreeMap<String, AppearanceId>,
) -> Option<&'a AppearanceId> {
    let modifier = shading_mod?;
    let idx = usize::try_from(shading_id).ok()?;
    let shader_name = modifier.shader_lists.get(idx)?.first()?;
    let shader = shaders_by_name.get(shader_name.as_str())?;
    appearances_by_name.get(&shader.material_name)
}

struct PointSetEmitArgs<'a> {
    stream_idx: usize,
    point_idx: usize,
    point_set: &'a U3dPointSet,
    scale_to_mm: f64,
    owner: ProductDefinitionId,
}

fn emit_point_set(
    ctx: &DecodeContext<'_>,
    args: &PointSetEmitArgs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let stream_idx = args.stream_idx;
    let point_idx = args.point_idx;
    let point_set = args.point_set;
    let scale_to_mm = args.scale_to_mm;
    let owner = args.owner.clone();
    let mut positions = Vec::new();
    for &[x, y, z] in &point_set.positions {
        let Some(pt) = FinitePoint3::new(Point3::new(
            x * scale_to_mm,
            y * scale_to_mm,
            z * scale_to_mm,
        )) else {
            losses.push(U3dLossCode::PointSetPending.note(format!(
                "U3D point set `{}` contains non-finite coordinate",
                point_set.name
            )));
            return Ok(false);
        };
        positions.push(pt);
    }

    let mut normals = Vec::new();
    if point_set.normals.len() == point_set.positions.len() {
        let mut all_finite = true;
        for &[nx, ny, nz] in &point_set.normals {
            if let Some(v) = FiniteVector3::new(Vector3::new(nx, ny, nz)) {
                normals.push(v);
            } else {
                all_finite = false;
                break;
            }
        }
        if !all_finite {
            normals.clear();
        }
    }

    let cloud_id = PointCloudId::mint(format!(
        "u3d:model:point-cloud#stream-{stream_idx}-points-{point_idx}"
    ))
    .map_err(|error| CodecError::malformed(format_args!("u3d point cloud id: {error}")))?;
    let name = if point_set.name.trim().is_empty() {
        None
    } else {
        NonBlankString::new(point_set.name.clone())
    };
    ctx.charge_entities(1, "U3D point cloud")?;
    ir.model.point_clouds.push(PointCloud {
        name,
        positions,
        normals,
        ..PointCloud::new(cloud_id, owner)
    });
    Ok(true)
}

struct LineSetEmitArgs<'a> {
    stream_idx: usize,
    line_idx: usize,
    line_set: &'a U3dLineSet,
    scale_to_mm: f64,
    owner: Option<ProductDefinitionId>,
}

fn emit_line_set(
    ctx: &DecodeContext<'_>,
    args: &LineSetEmitArgs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let stream_idx = args.stream_idx;
    let line_idx = args.line_idx;
    let line_set = args.line_set;
    let scale_to_mm = args.scale_to_mm;
    let owner = args.owner.clone();
    let mut scaled_positions = Vec::new();
    for &[x, y, z] in &line_set.positions {
        let Some(pt) = FinitePoint3::new(Point3::new(
            x * scale_to_mm,
            y * scale_to_mm,
            z * scale_to_mm,
        )) else {
            losses.push(U3dLossCode::LineSetPending.note(format!(
                "U3D line set `{}` contains non-finite coordinate",
                line_set.name
            )));
            return Ok(false);
        };
        scaled_positions.push(pt);
    }

    let mut vertex_ids: BTreeMap<u32, VertexId> = BTreeMap::new();
    let mut wire_edges: Vec<EdgeId> = Vec::new();

    for (seg_idx, seg) in line_set.segments.iter().enumerate() {
        let (Ok(si), Ok(ei)) = (usize::try_from(seg.start), usize::try_from(seg.end)) else {
            continue;
        };
        let (Some(&p_start), Some(&p_end)) = (scaled_positions.get(si), scaled_positions.get(ei))
        else {
            continue;
        };
        let s_raw = p_start.get();
        let e_raw = p_end.get();
        let delta = Vector3::new(e_raw.x - s_raw.x, e_raw.y - s_raw.y, e_raw.z - s_raw.z);
        let len_sq = delta.x * delta.x + delta.y * delta.y + delta.z * delta.z;
        if !len_sq.is_finite() || len_sq <= 0.0 {
            continue;
        }
        let length = len_sq.sqrt();
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        let dir = Vector3::new(delta.x / length, delta.y / length, delta.z / length);
        let Ok(line_curve) = LineCurve::try_new(s_raw, dir) else {
            continue;
        };
        let cid = CurveId::mint(format!(
            "u3d:geometry:curve#stream-{stream_idx}-line-{line_idx}-seg-{seg_idx}"
        ))
        .map_err(|error| CodecError::malformed(format_args!("u3d curve id: {error}")))?;
        let Ok(carrier) = EdgeCarrier::new(Some(cid.clone()), Some([0.0, length])) else {
            continue;
        };

        let start_vid = if let Some(vid) = vertex_ids.get(&seg.start) {
            vid.clone()
        } else {
            let pid = PointId::mint(format!(
                "u3d:geometry:point#stream-{stream_idx}-line-{line_idx}-pt-{}",
                seg.start
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d point id: {error}")))?;
            let vid = VertexId::mint(format!(
                "u3d:geometry:vertex#stream-{stream_idx}-line-{line_idx}-v-{}",
                seg.start
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d vertex id: {error}")))?;
            ir.geometry
                .points
                .push(Point::new(pid.clone(), p_start, None));
            ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
            vertex_ids.insert(seg.start, vid.clone());
            vid
        };

        let end_vid = if let Some(vid) = vertex_ids.get(&seg.end) {
            vid.clone()
        } else {
            let pid = PointId::mint(format!(
                "u3d:geometry:point#stream-{stream_idx}-line-{line_idx}-pt-{}",
                seg.end
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d point id: {error}")))?;
            let vid = VertexId::mint(format!(
                "u3d:geometry:vertex#stream-{stream_idx}-line-{line_idx}-v-{}",
                seg.end
            ))
            .map_err(|error| CodecError::malformed(format_args!("u3d vertex id: {error}")))?;
            ir.geometry
                .points
                .push(Point::new(pid.clone(), p_end, None));
            ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
            vertex_ids.insert(seg.end, vid.clone());
            vid
        };

        let eid = EdgeId::mint(format!(
            "u3d:geometry:edge#stream-{stream_idx}-line-{line_idx}-seg-{seg_idx}"
        ))
        .map_err(|error| CodecError::malformed(format_args!("u3d edge id: {error}")))?;
        ir.geometry.curves.push(Curve::new(
            cid,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(start_vid, end_vid)),
            ..Edge::new(eid.clone(), carrier)
        });
        wire_edges.push(eid);
    }

    if wire_edges.is_empty() {
        return Ok(false);
    }

    let body_id = BodyId::mint(format!(
        "u3d:geometry:body#stream-{stream_idx}-line-{line_idx}"
    ))
    .map_err(|error| CodecError::malformed(format_args!("u3d body id: {error}")))?;
    let region_id = RegionId::mint(format!(
        "u3d:geometry:region#stream-{stream_idx}-line-{line_idx}"
    ))
    .map_err(|error| CodecError::malformed(format_args!("u3d region id: {error}")))?;
    let shell_id = ShellId::mint(format!(
        "u3d:geometry:shell#stream-{stream_idx}-line-{line_idx}"
    ))
    .map_err(|error| CodecError::malformed(format_args!("u3d shell id: {error}")))?;

    ir.geometry.shells.push(Shell::with_members(
        shell_id.clone(),
        region_id.clone(),
        wire_edges,
        Vec::new(),
    ));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body {
        name: if line_set.name.trim().is_empty() {
            None
        } else {
            Some(line_set.name.clone())
        },
        ..Body::new(body_id.clone(), BodyKind::Wire)
    });

    if let Some(def_id) = owner {
        if let Some(def) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|d| d.id == def_id)
        {
            def.bodies.push(body_id);
        }
    }

    ctx.charge_entities(1, "U3D wire body")?;
    Ok(true)
}

fn emit_mesh_with_args(
    ctx: &DecodeContext<'_>,
    args: &MeshEmitArgs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let base_mesh = args.base_mesh;
    let mut vertices = Vec::new();
    for &[x, y, z] in &base_mesh.positions {
        let pt = Point3::new(
            x * args.scale_to_mm,
            y * args.scale_to_mm,
            z * args.scale_to_mm,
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
            let mut shaded = Vec::new();
            let mut all_finite = true;
            for (&corners, &tri_normals) in base_mesh.triangles.iter().zip(raw_cn.iter()) {
                let mut admitted_normals = [FiniteVector3::ZERO; 3];
                for (slot, &[nx, ny, nz]) in admitted_normals.iter_mut().zip(tri_normals.iter()) {
                    if let Some(v) = FiniteVector3::new(Vector3::new(nx, ny, nz)) {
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

    let mut shading_buckets: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    if base_mesh.face_shading_ids.len() == base_mesh.triangles.len() {
        for (tri_idx, &sid) in base_mesh.face_shading_ids.iter().enumerate() {
            if let Ok(tri_u32) = u32::try_from(tri_idx) {
                shading_buckets.entry(sid).or_default().push(tri_u32);
            }
        }
    }

    let mut tessellation = match Tessellation::from_parts(tess_id.clone(), mesh, Vec::new()) {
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

    if shading_buckets.len() > 1 {
        let groups: Vec<TessellationTriangleGroup> = shading_buckets
            .iter()
            .map(|(sid, triangles)| {
                TessellationTriangleGroup::new(Some(format!("shading-{sid}")), triangles.clone())
            })
            .collect();
        match tessellation.clone().with_triangle_groups(groups) {
            Ok(grouped) => {
                tessellation = grouped;
                for &sid in shading_buckets.keys() {
                    if let Some(app_id) = resolve_shading_appearance(
                        sid,
                        args.shading_mod,
                        args.shaders_by_name,
                        args.appearances_by_name,
                    ) {
                        let binding_id = AppearanceBindingId::mint(format!(
                            "u3d:model:appearance-binding#stream-{}-mesh-{}-shading-{sid}",
                            args.stream_idx, args.mesh_idx
                        ))
                        .map_err(|error| {
                            CodecError::malformed(format_args!(
                                "u3d appearance binding id: {error}"
                            ))
                        })?;
                        ctx.charge_entities(1, "U3D triangle group appearance binding")?;
                        ir.model.appearance_bindings.push(AppearanceBinding::new(
                            binding_id,
                            AppearanceTarget::TriangleGroup {
                                tessellation: tess_id.clone(),
                                group: format!("shading-{sid}"),
                            },
                            app_id.clone(),
                        ));
                    }
                }
            }
            Err(error) => {
                losses.push(U3dLossCode::ShadingResourcesPending.note(format!(
                    "U3D base mesh `{}` triangle groups omitted: {error}",
                    base_mesh.name
                )));
            }
        }
    } else if let Some((&sid, _)) = shading_buckets.iter().next() {
        if let Some(app_id) = resolve_shading_appearance(
            sid,
            args.shading_mod,
            args.shaders_by_name,
            args.appearances_by_name,
        ) {
            let binding_id = AppearanceBindingId::mint(format!(
                "u3d:model:appearance-binding#stream-{}-mesh-{}-shading-{sid}",
                args.stream_idx, args.mesh_idx
            ))
            .map_err(|error| {
                CodecError::malformed(format_args!("u3d appearance binding id: {error}"))
            })?;
            ctx.charge_entities(1, "U3D tessellation appearance binding")?;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                binding_id,
                AppearanceTarget::Tessellation(tess_id),
                app_id.clone(),
            ));
        }
    }

    if let Some(ref raw_uvs) = base_mesh.corner_texcoords {
        if raw_uvs.len() == base_mesh.triangles.len() {
            let mut values = Vec::new();
            let mut all_finite = true;
            for tri_uv in raw_uvs {
                for &[u, v] in tri_uv {
                    if let Some(pt) = FinitePoint2::new(Point2 { u, v }) {
                        values.push(pt);
                    } else {
                        all_finite = false;
                        break;
                    }
                }
                if !all_finite {
                    break;
                }
            }
            if all_finite && !values.is_empty() {
                let uv_set = TextureCoordinates {
                    values,
                    ..TextureCoordinates::new(
                        cadmpeg_core::nonblank_const!("uv0"),
                        TextureCoordinateAddressing::Corner,
                    )
                };
                match tessellation.clone().with_texture_coordinates(vec![uv_set]) {
                    Ok(with_uvs) => tessellation = with_uvs,
                    Err(error) => {
                        losses.push(U3dLossCode::ShadingResourcesPending.note(format!(
                            "U3D base mesh `{}` texture coordinates omitted: {error}",
                            base_mesh.name
                        )));
                    }
                }
            }
        }
    }

    if let Some(ref raw_colors) = base_mesh.corner_diffuse_colors {
        if raw_colors.len() == base_mesh.triangles.len() {
            let mut values = Vec::new();
            let mut all_valid = true;
            let mut out_of_range = false;
            let mut unit = |value: f64| {
                out_of_range |= !(0.0..=1.0).contains(&value);
                value.clamp(0.0, 1.0)
            };
            for tri_col in raw_colors {
                for &[r, g, b, a] in tri_col {
                    if r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite() {
                        if let Some(c) = Color::new(unit(r), unit(g), unit(b), unit(a)) {
                            values.push(c);
                        } else {
                            all_valid = false;
                            break;
                        }
                    } else {
                        all_valid = false;
                        break;
                    }
                }
                if !all_valid {
                    break;
                }
            }
            if out_of_range {
                losses.push(U3dLossCode::MaterialValueClamped.note(
                    "a mesh corner colour has a component outside 0 to 1; the component is moved to the range.",
                ));
            }
            if all_valid && !values.is_empty() {
                let mesh_colors = MeshColors {
                    values,
                    ..MeshColors::new(ColorAddressing::Corner)
                };
                match tessellation.clone().with_colors(Some(mesh_colors)) {
                    Ok(with_colors) => tessellation = with_colors,
                    Err(error) => {
                        losses.push(U3dLossCode::ShadingResourcesPending.note(format!(
                            "U3D base mesh `{}` vertex colors omitted: {error}",
                            base_mesh.name
                        )));
                    }
                }
            }
        }
    }

    ctx.charge_entities(1, "U3D tessellation")?;
    ir.model.tessellations.push(tessellation);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{emit_appearances, tessellation_lane_bytes};
    use crate::loss::U3dLossCode;
    use crate::u3d::U3dMaterial;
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

    #[test]
    fn a_material_value_outside_the_unit_range_is_reported() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let ctx = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("empty test input")
        .0;
        let material = U3dMaterial {
            name: "glass".to_owned(),
            ambient: [0.0; 3],
            diffuse: [0.5; 3],
            specular: [0.0; 3],
            emissive: [0.0; 3],
            reflectivity: 0.0,
            opacity: 2.0,
        };
        let mut ir = cadmpeg_ir::CadIr::empty();
        let mut losses = Vec::new();

        emit_appearances(
            &ctx,
            0,
            &[material],
            &[],
            &std::collections::BTreeMap::new(),
            &mut ir,
            &mut losses,
        )
        .expect("appearances");

        assert!(losses
            .iter()
            .any(|note| U3dLossCode::MaterialValueClamped.matches(note)));
    }
}
