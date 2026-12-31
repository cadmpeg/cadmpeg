// SPDX-License-Identifier: Apache-2.0
//! Bounded CADIR v11 lowering for BRL-CAD v4 and v5 (`.g`) databases.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::point_cloud::{PointChannel, PointCloud};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, FiniteVector3};
use cadmpeg_ir::tessellation::{Meshed, ShadedTriangle, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceFidelity, SourceMeta};

use crate::container::{self, insert_attribute, OpenedBrlcad};
use crate::csg_brep::{self, LoweredCsg};
use crate::dialect::{self, BrlcadDialect};
use crate::ids;
use crate::loss::BrlcadLossCode;
use crate::pnts::ParsedPnts;
use crate::v4::ParsedV4;
use crate::v5::{ParsedBot, ParsedV5, V5BrlcadMinor, V5MajorType, V5Object, V5ObjectPayload};

/// Maximum extra `_GLOBAL` attributes mirrored into `SourceMeta`.
// resource-cap: MAX_EXPOSED_GLOBAL_ATTRS = 2
const MAX_EXPOSED_GLOBAL_ATTRS: usize = 64;

/// Homogeneous bottom-row tolerance when validating BRL-CAD 4x4 matrices.
const AFFINE_HOMOGENEOUS_TOL: f64 = 1.0e-6;

/// Decodes a BRL-CAD v5 or v4 database into validated neutral [`CadIr`].
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(root)?;
    match opened {
        OpenedBrlcad::V5 { parsed, losses } => decode_v5(ctx, root, &parsed, losses),
        OpenedBrlcad::V4 { parsed, losses } => decode_v4(ctx, root, &parsed, losses),
    }
}

fn decode_v5(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    parsed: &ParsedV5,
    mut losses: Vec<LossNote>,
) -> Result<Decoded, CodecError> {
    let mut attributes = BTreeMap::new();
    let mut declared = vec![
        (cadmpeg_core::nonblank_const!("version"), "5".to_owned()),
        (
            cadmpeg_core::nonblank_const!("records"),
            parsed.total_record_count.to_string(),
        ),
        (
            cadmpeg_core::nonblank_const!("objects"),
            parsed.objects.len().to_string(),
        ),
    ];

    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.version"),
        "5".to_owned(),
    );
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.record_count"),
        parsed.total_record_count.to_string(),
    );
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.object_count"),
        parsed.objects.len().to_string(),
    );
    if parsed.free_object_count > 0 {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.free_object_count"),
            parsed.free_object_count.to_string(),
        );
    }

    if let Some(ref title) = parsed.global.title {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.title"),
            title.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("title"), title.clone()));
    }
    if let Some(ref units_raw) = parsed.global.units_raw {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.units_mm_per_local"),
            units_raw.clone(),
        );
    }
    if let Some(label) = parsed.global.unit_label {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.local_unit"),
            label.to_owned(),
        );
        declared.push((cadmpeg_core::nonblank_const!("units"), label.to_owned()));
    }
    if parsed.global.regionid_colortable_raw.is_some() {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.regionid_colortable_entries"),
            parsed.global.regionid_colortable_entries.to_string(),
        );
    }

    for (key, value) in parsed
        .global
        .extra_attributes
        .iter()
        .take(MAX_EXPOSED_GLOBAL_ATTRS)
    {
        let trimmed = key.trim();
        if !trimmed.is_empty() && !value.is_empty() {
            if let Some(attr_key) = NonBlankString::new(format!("brlcad.global.{trimmed}")) {
                attributes.insert(attr_key, value.clone());
            }
        }
    }

    let mut bot_count = 0_usize;
    let mut comb_count = 0_usize;
    let mut csg_primitives: Vec<(String, &'static str)> = Vec::new();
    let mut brep_names: Vec<String> = Vec::new();
    let mut binary_objects: Vec<(String, &'static str)> = Vec::new();
    let mut opaque_attr_count = 0_usize;

    if parsed.global.regionid_colortable_raw.is_some() {
        opaque_attr_count = opaque_attr_count
            .checked_add(1)
            .unwrap_or(opaque_attr_count);
    }
    if let Some(next) = opaque_attr_count.checked_add(parsed.global.extra_attributes.len()) {
        opaque_attr_count = next;
    }

    for obj in &parsed.objects {
        for attr_key in obj.attributes.keys() {
            if !is_lowered_object_attribute(attr_key) {
                if let Some(next) = opaque_attr_count.checked_add(1) {
                    opaque_attr_count = next;
                }
            }
        }
        match obj.brlcad_minor {
            Some(V5BrlcadMinor::Bot) => {
                if let Some(next) = bot_count.checked_add(1) {
                    bot_count = next;
                }
            }
            Some(V5BrlcadMinor::Combination) => {
                if let Some(next) = comb_count.checked_add(1) {
                    comb_count = next;
                }
            }
            Some(V5BrlcadMinor::Brep) => {
                brep_names.push(obj.name.clone());
            }
            Some(minor) if minor.is_csg_primitive() => {
                csg_primitives.push((obj.name.clone(), minor.label()));
            }
            Some(minor) => {
                binary_objects.push((obj.name.clone(), minor.label()));
            }
            None => {
                binary_objects.push((obj.name.clone(), obj.major_type.label()));
            }
        }
    }

    if bot_count > 0 {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.bot_count"),
            bot_count.to_string(),
        );
    }
    if comb_count > 0 {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.combination_count"),
            comb_count.to_string(),
        );
    }
    if !csg_primitives.is_empty() {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.csg_primitive_count"),
            csg_primitives.len().to_string(),
        );
    }
    if !brep_names.is_empty() {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.brep_count"),
            brep_names.len().to_string(),
        );
    }
    if !binary_objects.is_empty() {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.binary_object_count"),
            binary_objects.len().to_string(),
        );
    }

    let unit_system = parsed.global.unit_symbol.map(UnitSystem::new);
    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);
    let mut ir = CadIr::empty();
    let mut geometry_transferred = false;

    if holds_model {
        if !parsed.objects.is_empty() {
            let outcome = lower_v5_model(ctx, parsed, unit_system.as_ref(), &mut ir, &mut losses)?;
            geometry_transferred = outcome.geometry_transferred;

            if !outcome.pending_csg.is_empty() {
                let sample = format_sample_pairs(&outcome.pending_csg, 4);
                losses.push(BrlcadLossCode::CsgPrimitivePending.note(format!(
                    "{} BRL-CAD CSG primitive(s) are not yet lowered to CADIR geometry ({sample})",
                    outcome.pending_csg.len()
                )));
            }
            if !outcome.pending_binary.is_empty() {
                let sample = format_sample_pairs(&outcome.pending_binary, 4);
                losses.push(BrlcadLossCode::BinaryObjectPending.note(format!(
                    "{} BRL-CAD non-mesh/binary object(s) are not lowered ({sample})",
                    outcome.pending_binary.len()
                )));
            }
        }

        if !brep_names.is_empty() {
            let sample = format_sample_names(&brep_names, 4);
            losses.push(BrlcadLossCode::BrepPending.note(format!(
                "{} BRL-CAD ID_BREP (OpenNURBS) object(s) are pending decode ({sample})",
                brep_names.len()
            )));
        }
        if opaque_attr_count > 0 {
            losses.push(BrlcadLossCode::AttributesOpaque.note(format!(
                "{opaque_attr_count} opaque BRL-CAD attribute/table entry(ies) (e.g. oshader, regionid_colortable, custom AVS keys) were not lowered to semantic CADIR properties"
            )));
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(BrlcadDialect::V5, declared),
        attributes,
    ));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
    if !holds_model && !parsed.objects.is_empty() {
        body.source_holds(ArenaClass::Model);
    }
    body.losses.extend(losses);

    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

struct LowerV5Outcome {
    geometry_transferred: bool,
    pending_csg: Vec<(String, &'static str)>,
    pending_binary: Vec<(String, &'static str)>,
}

fn lower_v5_model(
    ctx: &DecodeContext<'_>,
    parsed: &ParsedV5,
    unit_system: Option<&UnitSystem>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<LowerV5Outcome, CodecError> {
    let root_id = ids::document();
    let mut root_def = ProductDefinition::root(root_id, ExternalDocument::default());
    root_def.kind = Some(if parsed.objects.len() > 1 {
        ProductDefinitionKind::Assembly
    } else {
        ProductDefinitionKind::Part
    });
    root_def.source_name.clone_from(&parsed.global.title);
    root_def.units = unit_system.cloned();

    let mut index_by_name: BTreeMap<&str, usize> = BTreeMap::new();
    let mut object_defs: Vec<ProductDefinition> = Vec::with_capacity(parsed.objects.len());

    for (obj_idx, obj) in parsed.objects.iter().enumerate() {
        if !obj.name.is_empty() {
            index_by_name.entry(obj.name.as_str()).or_insert(obj_idx);
        }
        let def_id = ids::object(obj_idx);
        let mut def = ProductDefinition::new(def_id, Storage::Embedded);
        def.kind = Some(object_definition_kind(obj));
        if !obj.name.trim().is_empty() {
            def.source_name = Some(obj.name.clone());
        }
        def.units = unit_system.cloned();

        let type_label = obj
            .brlcad_minor
            .map_or_else(|| obj.major_type.label(), V5BrlcadMinor::label);
        def.bom_properties.insert(
            cadmpeg_core::nonblank_const!("brlcad.type"),
            type_label.to_owned(),
        );
        if obj.is_region() {
            def.bom_properties.insert(
                cadmpeg_core::nonblank_const!("brlcad.region"),
                "true".to_owned(),
            );
        }
        for (src_key, dst_key) in [
            (
                "region_id",
                cadmpeg_core::nonblank_const!("brlcad.region_id"),
            ),
            (
                "material_id",
                cadmpeg_core::nonblank_const!("brlcad.material_id"),
            ),
            ("los", cadmpeg_core::nonblank_const!("brlcad.los")),
            ("aircode", cadmpeg_core::nonblank_const!("brlcad.aircode")),
            ("rgb", cadmpeg_core::nonblank_const!("brlcad.rgb")),
        ] {
            if let Some(val) = obj.attributes.get(src_key) {
                if !val.trim().is_empty() {
                    def.bom_properties.insert(dst_key, val.trim().to_owned());
                }
            }
        }
        object_defs.push(def);
    }

    let mut dag_edges: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut placed_children: BTreeSet<usize> = BTreeSet::new();

    for (parent_idx, obj) in parsed.objects.iter().enumerate() {
        let V5ObjectPayload::Combination(comb) = &obj.payload else {
            continue;
        };
        if !comb.rpn_valid {
            continue;
        }
        if comb.has_non_union_ops {
            losses.push(BrlcadLossCode::CsgBooleanUnlowered.note(format!(
                "BRL-CAD ID_COMBINATION `{}` uses non-union CSG boolean operators (intersect={}, subtract={}, xor={}, not={}); boolean evaluation is not yet lowered",
                obj.name,
                comb.intersect_op_count,
                comb.subtract_op_count,
                comb.xor_op_count,
                comb.not_op_count
            )));
            if let Some(parent_def) = object_defs.get_mut(parent_idx) {
                parent_def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.csg_boolean"),
                    "true".to_owned(),
                );
                parent_def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.member_count"),
                    comb.leaves.len().to_string(),
                );
            }
            continue;
        }

        for (leaf_idx, leaf) in comb.leaves.iter().enumerate() {
            let Some(&child_idx) = index_by_name.get(leaf.name.as_str()) else {
                losses.push(BrlcadLossCode::CombinationReferenceUnresolved.note(format!(
                    "BRL-CAD ID_COMBINATION `{}` references missing object `{}`",
                    obj.name, leaf.name
                )));
                continue;
            };
            if would_create_cycle(&dag_edges, parent_idx, child_idx) {
                losses.push(BrlcadLossCode::CombinationCycleBroken.note(format!(
                    "BRL-CAD ID_COMBINATION `{}` -> `{}` introduces a cycle and was omitted",
                    obj.name, leaf.name
                )));
                continue;
            }
            let transform = match leaf.matrix_index {
                Some(mat_idx) => match comb.matrices.get(mat_idx) {
                    Some(&mat) => match convert_brlcad_matrix(mat) {
                        Some(tf) => Some(tf),
                        None => {
                            losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                                "BRL-CAD ID_COMBINATION `{}` member `{}` has non-affine or non-finite 4x4 matrix; using identity",
                                obj.name, leaf.name
                            )));
                            None
                        }
                    },
                    None => None,
                },
                None => None,
            };

            let occ_id = ids::occurrence(parent_idx, leaf_idx);
            let mut occ = Occurrence::new(occ_id.clone(), ids::object(child_idx), transform);
            if !leaf.name.trim().is_empty() {
                occ.name = Some(leaf.name.clone());
            }
            ctx.charge_entities(1, "BRL-CAD combination occurrence")?;
            ir.model.occurrences.push(occ);
            if let Some(parent_def) = object_defs.get_mut(parent_idx) {
                parent_def.occurrences.push(occ_id);
            }
            dag_edges.entry(parent_idx).or_default().push(child_idx);
            placed_children.insert(child_idx);
        }
    }

    // Place all top-level (unreferenced) objects under the document root.
    for (obj_idx, obj) in parsed.objects.iter().enumerate() {
        if placed_children.contains(&obj_idx) {
            continue;
        }
        let occ_id = ids::root_occurrence(obj_idx);
        let mut occ = Occurrence::new(occ_id.clone(), ids::object(obj_idx), None);
        if !obj.name.trim().is_empty() {
            occ.name = Some(obj.name.clone());
        }
        ctx.charge_entities(1, "BRL-CAD root occurrence")?;
        ir.model.occurrences.push(occ);
        root_def.occurrences.push(occ_id);
    }

    let mut geometry_transferred = false;
    let mut pending_csg: Vec<(String, &'static str)> = Vec::new();
    let mut pending_binary: Vec<(String, &'static str)> = Vec::new();

    for (obj_idx, obj) in parsed.objects.iter().enumerate() {
        match &obj.payload {
            V5ObjectPayload::Bot(bot) => {
                if emit_bot_mesh(ctx, obj_idx, obj, bot, ir, losses)? {
                    geometry_transferred = true;
                }
            }
            V5ObjectPayload::CsgPrimitive(prim) => {
                let color = obj.rgb().map(|[r, g, b]| Color::from_rgba8(r, g, b, 255));
                match csg_brep::lower_csg_primitive(ctx, obj_idx, &obj.name, color, prim, ir)? {
                    Some(LoweredCsg::Brep(body_id)) => {
                        if let Some(def) = object_defs.get_mut(obj_idx) {
                            def.bodies.push(body_id);
                        }
                        geometry_transferred = true;
                    }
                    Some(LoweredCsg::Tessellated) => {
                        geometry_transferred = true;
                    }
                    None => {
                        pending_csg.push((obj.name.clone(), prim.label()));
                    }
                }
            }
            V5ObjectPayload::Pnts(pnts) => {
                if emit_point_cloud(ctx, obj_idx, obj, pnts, ir)? {
                    geometry_transferred = true;
                } else {
                    pending_binary.push((obj.name.clone(), "ID_PNTS"));
                }
            }
            V5ObjectPayload::Combination(_) => {}
            V5ObjectPayload::Unparsed => match obj.brlcad_minor {
                Some(V5BrlcadMinor::Bot | V5BrlcadMinor::Combination | V5BrlcadMinor::Brep) => {}
                Some(minor) if minor.is_csg_primitive() => {
                    pending_csg.push((obj.name.clone(), minor.label()));
                }
                Some(minor) => {
                    pending_binary.push((obj.name.clone(), minor.label()));
                }
                None => {
                    pending_binary.push((obj.name.clone(), obj.major_type.label()));
                }
            },
        }
    }

    ctx.charge_entities(1, "BRL-CAD document product definition")?;
    ir.model.product_definitions.push(root_def);
    for def in object_defs {
        ctx.charge_entities(1, "BRL-CAD object product definition")?;
        ir.model.product_definitions.push(def);
    }

    Ok(LowerV5Outcome {
        geometry_transferred,
        pending_csg,
        pending_binary,
    })
}

fn emit_point_cloud(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    obj: &V5Object,
    pnts: &ParsedPnts,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    if pnts.positions.is_empty() {
        return Ok(false);
    }
    let mut positions = Vec::with_capacity(pnts.positions.len());
    for &[x, y, z] in &pnts.positions {
        let Some(fp) = FinitePoint3::new(Point3::new(x, y, z)) else {
            return Ok(false);
        };
        positions.push(fp);
    }
    let normals = if let Some(ref raw_normals) = pnts.normals {
        if raw_normals.len() != positions.len() {
            return Ok(false);
        }
        let mut out = Vec::with_capacity(raw_normals.len());
        for &[nx, ny, nz] in raw_normals {
            let Some(fv) = FiniteVector3::new(Vector3::new(nx, ny, nz)) else {
                return Ok(false);
            };
            out.push(fv);
        }
        out
    } else {
        Vec::new()
    };
    let colors = if let Some(ref raw_colors) = pnts.colors {
        if raw_colors.len() != positions.len() {
            return Ok(false);
        }
        raw_colors
            .iter()
            .map(|&[r, g, b]| Color::from_rgba8(r, g, b, 255))
            .collect()
    } else {
        Vec::new()
    };
    let mut channels = Vec::new();
    if let Some(ref raw_scales) = pnts.scales {
        if raw_scales.len() == positions.len() {
            let mut vals = Vec::with_capacity(raw_scales.len());
            let mut all_ok = true;
            for &s in raw_scales {
                if let Some(fv) = FiniteReal::new(s) {
                    vals.push(fv);
                } else {
                    all_ok = false;
                    break;
                }
            }
            if all_ok {
                let mut channel = PointChannel::new(cadmpeg_core::nonblank_const!("scale"));
                channel.values = vals;
                channels.push(channel);
            }
        }
    }

    let retained_bytes = positions
        .len()
        .checked_mul(std::mem::size_of::<FinitePoint3>())
        .and_then(|p| {
            normals
                .len()
                .checked_mul(std::mem::size_of::<FiniteVector3>())
                .and_then(|n| p.checked_add(n))
        })
        .and_then(|pn| {
            colors
                .len()
                .checked_mul(std::mem::size_of::<Color>())
                .and_then(|c| pn.checked_add(c))
        })
        .ok_or_else(|| CodecError::Malformed("BRL-CAD ID_PNTS byte accounting overflow".into()))?;
    ctx.retain_bytes(u64_from_index(retained_bytes), "retain BRL-CAD point cloud")?;

    let mut cloud = PointCloud::new(ids::point_cloud(obj_idx), ids::object(obj_idx));
    cloud.positions = positions;
    cloud.name = if obj.name.trim().is_empty() {
        None
    } else {
        NonBlankString::new(obj.name.clone())
    };
    cloud.color = obj.rgb().map(|[r, g, b]| Color::from_rgba8(r, g, b, 255));
    cloud.normals = normals;
    cloud.colors = colors;
    cloud.channels = channels;

    ctx.charge_entities(1, "BRL-CAD point cloud")?;
    ir.model.point_clouds.push(cloud);
    Ok(true)
}

fn emit_bot_mesh(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    obj: &V5Object,
    bot: &ParsedBot,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    if bot.has_plate_thickness {
        losses.push(BrlcadLossCode::BotPlateThicknessUnlowered.note(format!(
            "BRL-CAD ID_BOT `{}` plate-mode face thicknesses are not lowered to CADIR",
            obj.name
        )));
    }
    if bot.has_texture_uvs {
        losses.push(BrlcadLossCode::AttributesOpaque.note(format!(
            "BRL-CAD ID_BOT `{}` texture UV coordinates are not lowered to CADIR",
            obj.name
        )));
    }
    if bot.vertices.is_empty() || bot.faces.is_empty() {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{}` has no triangles ({} vertices, {} faces)",
            obj.name,
            bot.vertices.len(),
            bot.faces.len()
        )));
        return Ok(false);
    }

    let mut vertices = Vec::with_capacity(bot.vertices.len());
    for &[x, y, z] in &bot.vertices {
        let Some(pt) = FinitePoint3::new(Point3::new(x, y, z)) else {
            losses.push(BrlcadLossCode::BotUnreadable.note(format!(
                "BRL-CAD ID_BOT `{}` contains non-finite vertex coordinate",
                obj.name
            )));
            return Ok(false);
        };
        vertices.push(pt);
    }

    let vert_count_u32 = u32::try_from(vertices.len()).map_err(|_| {
        CodecError::Malformed(format!(
            "BRL-CAD ID_BOT `{}` vertex count exceeds u32",
            obj.name
        ))
    })?;

    let mut valid_faces = Vec::with_capacity(bot.faces.len());
    let mut valid_indices = Vec::with_capacity(bot.faces.len());
    let mut dropped_faces = 0_usize;

    for (face_idx, &[a, b, c]) in bot.faces.iter().enumerate() {
        if a >= vert_count_u32 || b >= vert_count_u32 || c >= vert_count_u32 {
            if let Some(next) = dropped_faces.checked_add(1) {
                dropped_faces = next;
            }
            continue;
        }
        if a == b || b == c || a == c {
            if let Some(next) = dropped_faces.checked_add(1) {
                dropped_faces = next;
            }
            continue;
        }
        valid_faces.push([a, b, c]);
        valid_indices.push(face_idx);
    }

    if dropped_faces > 0 {
        losses.push(BrlcadLossCode::BotUnreadable.note(format!(
            "BRL-CAD ID_BOT `{}` skipped {dropped_faces} out-of-range or degenerate triangle(s)",
            obj.name
        )));
    }
    if valid_faces.is_empty() {
        return Ok(false);
    }

    let mesh = if let Some(ref raw_cn) = bot.corner_normals {
        if raw_cn.len() == bot.faces.len() {
            let mut shaded = Vec::with_capacity(valid_faces.len());
            let mut all_finite = true;
            for (&corners, &orig_idx) in valid_faces.iter().zip(valid_indices.iter()) {
                let Some(&tri_normals) = raw_cn.get(orig_idx) else {
                    all_finite = false;
                    break;
                };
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
                    triangles: valid_faces,
                }
            }
        } else {
            TessellationMesh::List {
                vertices,
                triangles: valid_faces,
            }
        }
    } else {
        TessellationMesh::List {
            vertices,
            triangles: valid_faces,
        }
    };

    let retained_bytes = bot
        .vertices
        .len()
        .checked_mul(std::mem::size_of::<FinitePoint3>())
        .and_then(|v| {
            bot.faces
                .len()
                .checked_mul(std::mem::size_of::<[u32; 3]>())
                .and_then(|f| v.checked_add(f))
        })
        .ok_or_else(|| CodecError::Malformed("BRL-CAD BoT byte accounting overflow".into()))?;
    ctx.retain_bytes(u64_from_index(retained_bytes), "retain BRL-CAD BoT mesh")?;

    let tess_id = ids::bot_tessellation(obj_idx);
    let color = obj.rgb().map(|[r, g, b]| Color::from_rgba8(r, g, b, 255));
    let name = if obj.name.trim().is_empty() {
        None
    } else {
        NonBlankString::new(obj.name.clone())
    };

    let tessellation = match Tessellation::from_parts(tess_id, mesh, Vec::new()) {
        Ok(tess) => tess.with_of(Meshed::Definition {
            definition: ids::object(obj_idx),
            name,
            color,
            visible: None,
        }),
        Err(error) => {
            losses.push(BrlcadLossCode::BotUnreadable.note(format!(
                "BRL-CAD ID_BOT `{}` failed tessellation admission: {error}",
                obj.name
            )));
            return Ok(false);
        }
    };

    ctx.charge_entities(1, "BRL-CAD BoT tessellation")?;
    ir.model.tessellations.push(tessellation);
    Ok(true)
}

fn decode_v4(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    parsed: &ParsedV4,
    mut losses: Vec<LossNote>,
) -> Result<Decoded, CodecError> {
    let mut attributes = BTreeMap::new();
    let mut declared = vec![
        (cadmpeg_core::nonblank_const!("version"), "4".to_owned()),
        (
            cadmpeg_core::nonblank_const!("granules"),
            parsed.total_granules.to_string(),
        ),
        (
            cadmpeg_core::nonblank_const!("units"),
            parsed.unit.as_str().to_owned(),
        ),
    ];

    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.version"),
        "4".to_owned(),
    );
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.granule_count"),
        parsed.total_granules.to_string(),
    );
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.body_granule_count"),
        parsed.body_granules.to_string(),
    );
    if parsed.free_granules > 0 {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.free_granule_count"),
            parsed.free_granules.to_string(),
        );
    }
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.local_unit"),
        parsed.unit.as_str().to_owned(),
    );
    insert_attribute(
        &mut attributes,
        cadmpeg_core::nonblank_const!("brlcad.unit_code"),
        parsed.unit_code.to_string(),
    );
    if !parsed.title.is_empty() {
        insert_attribute(
            &mut attributes,
            cadmpeg_core::nonblank_const!("brlcad.title"),
            parsed.title.clone(),
        );
        declared.push((cadmpeg_core::nonblank_const!("title"), parsed.title.clone()));
    }

    for (&kind_label, &count) in &parsed.granule_counts {
        if let Some(attr_key) = NonBlankString::new(format!("brlcad.v4.granules.{kind_label}")) {
            attributes.insert(attr_key, count.to_string());
        }
    }

    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);
    let mut ir = CadIr::empty();

    if holds_model {
        let mut root_def = ProductDefinition::root(ids::document(), ExternalDocument::default());
        root_def.kind = Some(ProductDefinitionKind::Assembly);
        if !parsed.title.is_empty() {
            root_def.source_name = Some(parsed.title.clone());
        }
        root_def.units = parsed.unit.unit_symbol().map(UnitSystem::new);
        ctx.charge_entities(1, "BRL-CAD v4 document product definition")?;
        ir.model.product_definitions.push(root_def);

        if parsed.body_granules > 0 {
            losses.push(BrlcadLossCode::V4BodyPending.note(format!(
                "BRL-CAD v4 database contains {} non-header body granule(s); v4 primitive and combination body decoding is pending",
                parsed.body_granules
            )));
        }
    }

    ir.source = Some(SourceMeta::classified(
        dialect::layers(BrlcadDialect::V4, declared),
        attributes,
    ));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    if !holds_model && parsed.body_granules > 0 {
        body.source_holds(ArenaClass::Model);
    }
    body.losses.extend(losses);

    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn object_definition_kind(obj: &V5Object) -> ProductDefinitionKind {
    match obj.brlcad_minor {
        Some(V5BrlcadMinor::Combination) => {
            if obj.is_region() {
                ProductDefinitionKind::Part
            } else {
                ProductDefinitionKind::Assembly
            }
        }
        Some(V5BrlcadMinor::Bot | V5BrlcadMinor::Brep) => ProductDefinitionKind::Part,
        Some(minor) if minor.is_csg_primitive() => ProductDefinitionKind::Part,
        _ => match obj.major_type {
            V5MajorType::Brlcad => ProductDefinitionKind::Part,
            _ => ProductDefinitionKind::Object,
        },
    }
}

fn is_lowered_object_attribute(key: &str) -> bool {
    matches!(
        key,
        "region" | "region_id" | "material_id" | "los" | "aircode" | "rgb" | "inherit"
    )
}

fn would_create_cycle(
    edges: &BTreeMap<usize, Vec<usize>>,
    proposed_parent: usize,
    proposed_child: usize,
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
        if let Some(children) = edges.get(&curr) {
            for &next in children {
                if next == proposed_parent {
                    return true;
                }
                stack.push(next);
            }
        }
    }
    false
}

/// Converts a BRL-CAD row-major 4x4 homogeneous matrix `m[0..16]` (operating on
/// column vectors `v' = M * v`, with `m[15]` as uniform inverse scale) into a
/// CADIR affine [`Transform`].
fn convert_brlcad_matrix(m: [f64; 16]) -> Option<Transform> {
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    if m[12].abs() > AFFINE_HOMOGENEOUS_TOL
        || m[13].abs() > AFFINE_HOMOGENEOUS_TOL
        || m[14].abs() > AFFINE_HOMOGENEOUS_TOL
        || m[15].abs() <= AFFINE_HOMOGENEOUS_TOL
    {
        return None;
    }
    let inv_w = 1.0 / m[15];
    if !inv_w.is_finite() {
        return None;
    }
    let rows = [
        [m[0] * inv_w, m[1] * inv_w, m[2] * inv_w, m[3] * inv_w],
        [m[4] * inv_w, m[5] * inv_w, m[6] * inv_w, m[7] * inv_w],
        [m[8] * inv_w, m[9] * inv_w, m[10] * inv_w, m[11] * inv_w],
    ];
    Transform::affine(rows)
}

fn format_sample_pairs(items: &[(String, &'static str)], limit: usize) -> String {
    let mut out = String::new();
    for (idx, (name, kind)) in items.iter().take(limit).enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        if name.is_empty() {
            out.push_str(kind);
        } else {
            out.push_str(name);
            out.push(':');
            out.push_str(kind);
        }
    }
    if items.len() > limit {
        out.push_str(", ...");
    }
    out
}

fn format_sample_names(items: &[String], limit: usize) -> String {
    let mut out = String::new();
    for (idx, name) in items.iter().take(limit).enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        if name.is_empty() {
            out.push_str("<unnamed>");
        } else {
            out.push_str(name);
        }
    }
    if items.len() > limit {
        out.push_str(", ...");
    }
    out
}
