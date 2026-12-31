// SPDX-License-Identifier: Apache-2.0
//! Lowering decoded PRC `Globals`, `Tree`, and `Tessellation` sections into
//! neutral `cadmpeg-ir` arenas (product hierarchy, unit-scaled transforms,
//! appearances, display meshes, wireframe polylines, and point clouds).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, CurveId, OccurrenceId, PointCloudId, ProductDefinitionId,
    TessellationId,
};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, FiniteVector3};
use cadmpeg_ir::tessellation::{
    Meshed, ShadedTriangle, ShadedVertex, Strip, Strips, Tessellation, TessellationMesh,
    TessellationTriangleGroup,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::brep_lower::BrepOwner;
use crate::globals::PrcGlobals;
use crate::tessellation::{
    PrcFacePrimitive, PrcTess3d, PrcTess3dWire, PrcTessellationEntry, PrcTessellationSection,
};
use crate::tree::{PrcRepresentationItemKind, PrcTree};

/// Aggregate counters returned by lowering one file structure.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LoweredCounts {
    pub(crate) parts: usize,
    pub(crate) occurrences: usize,
    pub(crate) tessellations: usize,
    pub(crate) point_clouds: usize,
    pub(crate) wire_curves: usize,
}

impl LoweredCounts {
    pub(crate) fn add_assign(&mut self, other: Self) -> Result<(), CodecError> {
        self.parts = checked_add(self.parts, other.parts)?;
        self.occurrences = checked_add(self.occurrences, other.occurrences)?;
        self.tessellations = checked_add(self.tessellations, other.tessellations)?;
        self.point_clouds = checked_add(self.point_clouds, other.point_clouds)?;
        self.wire_curves = checked_add(self.wire_curves, other.wire_curves)?;
        Ok(())
    }
}

/// Borrowed sections and framing indices for lowering one `FileStructure`.
pub(crate) struct LowerInput<'a> {
    pub(crate) stream_idx: usize,
    pub(crate) fs_idx: usize,
    pub(crate) mm_per_unit: f64,
    pub(crate) globals: &'a PrcGlobals,
    pub(crate) tree: &'a PrcTree,
    pub(crate) tess_section: &'a PrcTessellationSection,
}

/// Result of lowering one file structure's globals, tree, and tessellations.
pub(crate) struct LowerOutput {
    pub(crate) counts: LoweredCounts,
    pub(crate) brep_owners: Vec<BrepOwner>,
    pub(crate) first_part_id: Option<ProductDefinitionId>,
}

/// Lowers one decoded PRC `FileStructure` into `ir`.
pub(crate) fn lower_file_structure(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: &LowerInput<'_>,
) -> Result<LowerOutput, CodecError> {
    let LowerInput {
        stream_idx,
        fs_idx,
        mm_per_unit,
        globals,
        tree,
        tess_section,
    } = *input;
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return Err(CodecError::Malformed(format!(
            "invalid PRC unit scale {mm_per_unit}"
        )));
    }
    let mut counts = LoweredCounts::default();
    let unit_system = unit_system_for_mm(mm_per_unit);

    let style_ids = lower_appearances(ctx, ir, stream_idx, fs_idx, globals)?;

    let mut brep_owners = Vec::new();
    let mut lctx = LowerCtx {
        ctx,
        ir,
        stream_idx,
        fs_idx,
        mm_per_unit,
        globals,
        tree,
        tess_section,
        style_ids: &style_ids,
        brep_owners: &mut brep_owners,
    };

    // 1. Lower PartDefinitions and their representation items.
    let mut part_def_ids: Vec<ProductDefinitionId> =
        Vec::with_capacity(tree.part_definitions.len());
    for (part_idx, part) in tree.part_definitions.iter().enumerate() {
        let def_id = ProductDefinitionId::mint(format!(
            "prc:model:product#s{stream_idx}-fs{fs_idx}-part{part_idx}"
        ))
        .map_err(|e| CodecError::malformed(format_args!("prc product id: {e}")))?;
        lctx.ctx.charge_entities(1, "PRC part definition")?;

        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        def.source_name.clone_from(&part.name);
        def.label.clone_from(&part.name);
        def.units.clone_from(&unit_system);
        if let Some(pid) = &part.persistent_id {
            if let Some(key) = NonBlankString::new("prc.persistent_id") {
                def.bom_properties.insert(key, pid.clone());
            }
        }
        lctx.ir.model.product_definitions.push(def);
        part_def_ids.push(def_id.clone());
        counts.parts = checked_add(counts.parts, 1)?;

        let mut visited_ris = BTreeSet::new();
        for &ri_idx in &part.representation_item_indices {
            lower_representation_item(
                &mut lctx,
                part_idx,
                &def_id,
                ri_idx,
                &mut visited_ris,
                &mut counts,
            )?;
        }
    }

    // 2. Lower ProductOccurrences and assembly hierarchy.
    if !tree.product_occurrences.is_empty() {
        let occ_counts = lower_product_occurrences(&mut lctx, unit_system.as_ref(), &part_def_ids)?;
        counts.add_assign(occ_counts)?;
    }

    Ok(LowerOutput {
        counts,
        brep_owners,
        first_part_id: part_def_ids.first().cloned(),
    })
}

fn lower_appearances(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream_idx: usize,
    fs_idx: usize,
    globals: &PrcGlobals,
) -> Result<Vec<Option<AppearanceId>>, CodecError> {
    let mut material_ids = Vec::with_capacity(globals.materials.len());
    for (mat_idx, mat) in globals.materials.iter().enumerate() {
        let id = AppearanceId::mint(format!(
            "prc:model:appearance#s{stream_idx}-fs{fs_idx}-mat{mat_idx}"
        ))
        .map_err(|e| CodecError::malformed(format_args!("prc material id: {e}")))?;
        ctx.charge_entities(1, "PRC material appearance")?;
        let mut appearance = Appearance::new(id.clone());
        appearance.name.clone_from(&mat.name);
        appearance.schema = Some("prc_material".to_owned());
        let alpha = (1.0 - mat.transparency).clamp(0.0, 1.0);
        appearance.base_color = Color::new(mat.diffuse[0], mat.diffuse[1], mat.diffuse[2], alpha);
        insert_real_prop(&mut appearance.properties, "shininess", mat.shininess);
        insert_real_prop(&mut appearance.properties, "transparency", mat.transparency);
        insert_rgb_props(&mut appearance.properties, "ambient", mat.ambient);
        insert_rgb_props(&mut appearance.properties, "emissive", mat.emissive);
        insert_rgb_props(&mut appearance.properties, "specular", mat.specular);
        ir.model.appearances.push(appearance);
        material_ids.push(id);
    }

    let mut style_ids = Vec::with_capacity(globals.styles.len());
    for (style_idx, style) in globals.styles.iter().enumerate() {
        if style.is_material {
            let mat_app_id = style
                .material_index
                .and_then(|raw| usize::try_from(raw).ok())
                .and_then(|idx| globals.materials.get(idx).zip(material_ids.get(idx)));
            let Some((mat, mat_id)) = mat_app_id else {
                style_ids.push(None);
                continue;
            };
            if style.transparency.is_none() && style.line_width.is_none() {
                style_ids.push(Some(mat_id.clone()));
                continue;
            }
            let id = AppearanceId::mint(format!(
                "prc:model:appearance#s{stream_idx}-fs{fs_idx}-style{style_idx}"
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc style id: {e}")))?;
            ctx.charge_entities(1, "PRC style appearance")?;
            let mut appearance = Appearance::new(id.clone());
            appearance.name.clone_from(&mat.name);
            appearance.schema = Some("prc_style_material".to_owned());
            let transparency = style.transparency.unwrap_or(mat.transparency);
            let alpha = (1.0 - transparency).clamp(0.0, 1.0);
            appearance.base_color =
                Color::new(mat.diffuse[0], mat.diffuse[1], mat.diffuse[2], alpha);
            insert_real_prop(&mut appearance.properties, "shininess", mat.shininess);
            insert_real_prop(&mut appearance.properties, "transparency", transparency);
            if let Some(lw) = style.line_width {
                insert_real_prop(&mut appearance.properties, "line_width", lw);
            }
            ir.model.appearances.push(appearance);
            style_ids.push(Some(id));
        } else {
            let rgb = style
                .color_index
                .and_then(|raw| usize::try_from(raw).ok())
                .and_then(|idx| globals.colors.get(idx))
                .copied();
            let Some(rgb) = rgb else {
                style_ids.push(None);
                continue;
            };
            let id = AppearanceId::mint(format!(
                "prc:model:appearance#s{stream_idx}-fs{fs_idx}-style{style_idx}"
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc style id: {e}")))?;
            ctx.charge_entities(1, "PRC style color appearance")?;
            let transparency = style.transparency.unwrap_or(0.0);
            let alpha = (1.0 - transparency).clamp(0.0, 1.0);
            let color = Color::new(rgb[0], rgb[1], rgb[2], alpha)
                .ok_or_else(|| CodecError::Malformed("PRC style color out of unit range".into()))?;
            let mut appearance = Appearance::of_color(id.clone(), "prc_style_color", color);
            if let Some(lw) = style.line_width {
                insert_real_prop(&mut appearance.properties, "line_width", lw);
            }
            if let Some(t) = style.transparency {
                insert_real_prop(&mut appearance.properties, "transparency", t);
            }
            ir.model.appearances.push(appearance);
            style_ids.push(Some(id));
        }
    }

    Ok(style_ids)
}

struct LowerCtx<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    ir: &'a mut CadIr,
    stream_idx: usize,
    fs_idx: usize,
    mm_per_unit: f64,
    globals: &'a PrcGlobals,
    tree: &'a PrcTree,
    tess_section: &'a PrcTessellationSection,
    style_ids: &'a [Option<AppearanceId>],
    brep_owners: &'a mut Vec<BrepOwner>,
}

fn lower_representation_item(
    lctx: &mut LowerCtx<'_, '_>,
    part_idx: usize,
    part_def_id: &ProductDefinitionId,
    ri_idx: u32,
    visited_ris: &mut BTreeSet<u32>,
    counts: &mut LoweredCounts,
) -> Result<(), CodecError> {
    if !visited_ris.insert(ri_idx) {
        return Err(CodecError::Malformed(format!(
            "PRC RI_Set cycle detected at representation item {ri_idx}"
        )));
    }
    let idx = usize::try_from(ri_idx)
        .map_err(|_| CodecError::Malformed("PRC representation item index overflow".into()))?;
    let ri = lctx.tree.representation_items.get(idx).ok_or_else(|| {
        CodecError::Malformed(format!(
            "PRC representation item index {ri_idx} out of range"
        ))
    })?;

    match &ri.kind {
        PrcRepresentationItemKind::Set { children } => {
            for &child_idx in children {
                lower_representation_item(
                    lctx,
                    part_idx,
                    part_def_id,
                    child_idx,
                    visited_ris,
                    counts,
                )?;
            }
        }
        PrcRepresentationItemKind::PolyBrepModel { tessellation_index } => {
            let tess_idx = usize::try_from(*tessellation_index)
                .map_err(|_| CodecError::Malformed("PRC tessellation index overflow".into()))?;
            let entry = lctx.tess_section.entries.get(tess_idx).ok_or_else(|| {
                CodecError::Malformed(format!(
                    "PRC tessellation index {tessellation_index} out of range"
                ))
            })?;
            let PrcTessellationEntry::Mesh(mesh) = entry else {
                return Err(CodecError::Malformed(format!(
                    "PRC RI {ri_idx} expects 3D mesh at tessellation index {tessellation_index}"
                )));
            };
            lower_tess_3d(lctx, part_idx, part_def_id, ri_idx, ri, mesh)?;
            counts.tessellations = checked_add(counts.tessellations, 1)?;
        }
        PrcRepresentationItemKind::BrepModel { tessellation_index } => {
            let color = ri
                .style_index
                .and_then(|s| lctx.globals.resolve_style_color(s));
            let appearance_id = ri
                .style_index
                .and_then(|s| resolve_style_appearance_id(lctx.style_ids, s));
            lctx.brep_owners.push(BrepOwner {
                part_def_id: part_def_id.clone(),
                name: ri.name.clone(),
                color,
                visible: ri.visible,
                appearance_id,
            });
            if let Some(tessellation_index) = tessellation_index {
                let tess_idx = usize::try_from(*tessellation_index)
                    .map_err(|_| CodecError::Malformed("PRC tessellation index overflow".into()))?;
                let entry = lctx.tess_section.entries.get(tess_idx).ok_or_else(|| {
                    CodecError::Malformed(format!(
                        "PRC tessellation index {tessellation_index} out of range"
                    ))
                })?;
                let PrcTessellationEntry::Mesh(mesh) = entry else {
                    return Err(CodecError::Malformed(format!(
                        "PRC RI {ri_idx} expects 3D mesh at tessellation index {tessellation_index}"
                    )));
                };
                lower_tess_3d(lctx, part_idx, part_def_id, ri_idx, ri, mesh)?;
                counts.tessellations = checked_add(counts.tessellations, 1)?;
            }
        }
        PrcRepresentationItemKind::PolyWire { tessellation_index } => {
            let tess_idx = usize::try_from(*tessellation_index).map_err(|_| {
                CodecError::Malformed("PRC wire tessellation index overflow".into())
            })?;
            let entry = lctx.tess_section.entries.get(tess_idx).ok_or_else(|| {
                CodecError::Malformed(format!(
                    "PRC wire tessellation index {tessellation_index} out of range"
                ))
            })?;
            let PrcTessellationEntry::Wire(wire) = entry else {
                return Err(CodecError::Malformed(format!(
                    "PRC RI {ri_idx} expects 3D wire at tessellation index {tessellation_index}"
                )));
            };
            let added = lower_tess_3d_wire(lctx, part_idx, ri_idx, ri.style_index, wire)?;
            counts.wire_curves = checked_add(counts.wire_curves, added)?;
        }
        PrcRepresentationItemKind::PointSet { points } => {
            let pc_id = PointCloudId::mint(format!(
                "prc:model:point-cloud#s{}-fs{}-p{part_idx}-ri{ri_idx}",
                lctx.stream_idx, lctx.fs_idx
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc point cloud id: {e}")))?;
            lctx.ctx.charge_entities(1, "PRC point cloud")?;
            let mut positions = Vec::with_capacity(points.len());
            for &p in points {
                positions.push(scale_point(p, lctx.mm_per_unit)?);
            }
            let color = ri
                .style_index
                .and_then(|s| lctx.globals.resolve_style_color(s));
            let name = ri
                .name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(NonBlankString::new);
            let mut pc = PointCloud::new(pc_id.clone(), part_def_id.clone());
            pc.positions = positions;
            pc.name = name;
            pc.color = color;
            pc.visible = ri.visible;
            lctx.ir.model.point_clouds.push(pc);
            if let Some(style_idx) = ri.style_index {
                if let Some(app_id) = resolve_style_appearance_id(lctx.style_ids, style_idx) {
                    if let Some(arena) = NonBlankString::new("point_clouds") {
                        let bind_id = AppearanceBindingId::mint(format!(
                            "prc:model:appearance-binding#s{}-fs{}-p{part_idx}-ri{ri_idx}",
                            lctx.stream_idx, lctx.fs_idx
                        ))
                        .map_err(|e| CodecError::malformed(format_args!("prc binding id: {e}")))?;
                        lctx.ir
                            .model
                            .appearance_bindings
                            .push(AppearanceBinding::new(
                                bind_id,
                                AppearanceTarget::Record {
                                    arena,
                                    id: pc_id.into(),
                                },
                                app_id,
                            ));
                    }
                }
            }
            counts.point_clouds = checked_add(counts.point_clouds, 1)?;
        }
    }
    Ok(())
}

fn lower_tess_3d(
    lctx: &mut LowerCtx<'_, '_>,
    part_idx: usize,
    part_def_id: &ProductDefinitionId,
    ri_idx: u32,
    ri: &crate::tree::PrcRepresentationItem,
    mesh: &PrcTess3d,
) -> Result<(), CodecError> {
    let name = ri.name.as_deref().or(mesh.name.as_deref());
    let ri_style_index = ri.style_index;
    let visible = ri.visible;
    if mesh.coordinates.is_empty() || mesh.faces.is_empty() {
        return Ok(());
    }
    let tess_id = TessellationId::mint(format!(
        "prc:model:tessellation#s{}-fs{}-p{part_idx}-ri{ri_idx}",
        lctx.stream_idx, lctx.fs_idx
    ))
    .map_err(|e| CodecError::malformed(format_args!("prc tessellation id: {e}")))?;
    lctx.ctx.charge_entities(1, "PRC 3D tessellation")?;

    let scaled_coords: Vec<FinitePoint3> = mesh
        .coordinates
        .iter()
        .map(|&p| scale_point(p, lctx.mm_per_unit))
        .collect::<Result<Vec<_>, _>>()?;
    let unit_normals: Vec<FiniteVector3> = mesh
        .normals
        .iter()
        .map(|&n| admit_unit_normal(n))
        .collect::<Result<Vec<_>, _>>()?;

    let mut triangle_groups = Vec::with_capacity(mesh.faces.len());
    let mut face_bindings: Vec<(String, u32)> = Vec::new();
    let mut all_strips = mesh
        .faces
        .iter()
        .all(|f| matches!(&f.primitive, PrcFacePrimitive::Strips { .. }));

    let tess_mesh = if all_strips && !mesh.faces.is_empty() {
        let mut any_normals = false;
        let mut all_have_normals = true;
        for face in &mesh.faces {
            if let PrcFacePrimitive::Strips { normal_strips, .. } = &face.primitive {
                if normal_strips.is_some() {
                    any_normals = true;
                } else {
                    all_have_normals = false;
                }
            }
        }
        if any_normals && !all_have_normals {
            all_strips = false;
        }
        if all_strips {
            build_strip_mesh(
                &scaled_coords,
                &unit_normals,
                &mesh.faces,
                any_normals,
                &mut triangle_groups,
                &mut face_bindings,
            )?
        } else {
            build_triangle_list_mesh(
                &scaled_coords,
                &unit_normals,
                &mesh.faces,
                &mut triangle_groups,
                &mut face_bindings,
            )?
        }
    } else {
        build_triangle_list_mesh(
            &scaled_coords,
            &unit_normals,
            &mesh.faces,
            &mut triangle_groups,
            &mut face_bindings,
        )?
    };

    let mut tess = Tessellation::from_parts(tess_id.clone(), tess_mesh, Vec::new())
        .map_err(|e| CodecError::Malformed(format!("invalid PRC tessellation: {e}")))?;
    let color = ri_style_index.and_then(|s| lctx.globals.resolve_style_color(s));
    let non_blank_name = name
        .filter(|s| !s.trim().is_empty())
        .and_then(NonBlankString::new);
    tess = tess.with_of(Meshed::Definition {
        definition: part_def_id.clone(),
        name: non_blank_name,
        color,
        visible,
    });
    if let Some(deflection) = mesh.chordal_deflection {
        tess.set_chordal_deflection(Some(deflection * lctx.mm_per_unit))
            .map_err(|e| CodecError::Malformed(format!("invalid PRC deflection: {e}")))?;
    }
    if !triangle_groups.is_empty() {
        tess = tess
            .with_triangle_groups(triangle_groups)
            .map_err(|e| CodecError::Malformed(format!("invalid PRC triangle groups: {e}")))?;
    }
    lctx.ir.model.tessellations.push(tess);

    if let Some(style_idx) = ri_style_index {
        if let Some(app_id) = resolve_style_appearance_id(lctx.style_ids, style_idx) {
            let bind_id = AppearanceBindingId::mint(format!(
                "prc:model:appearance-binding#s{}-fs{}-p{part_idx}-ri{ri_idx}",
                lctx.stream_idx, lctx.fs_idx
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc binding id: {e}")))?;
            lctx.ir
                .model
                .appearance_bindings
                .push(AppearanceBinding::new(
                    bind_id,
                    AppearanceTarget::Tessellation(tess_id.clone()),
                    app_id,
                ));
        }
    }

    for (group_idx, (group_name, style_idx)) in face_bindings.into_iter().enumerate() {
        if let Some(app_id) = resolve_style_appearance_id(lctx.style_ids, style_idx) {
            let bind_id = AppearanceBindingId::mint(format!(
                "prc:model:appearance-binding#s{}-fs{}-p{part_idx}-ri{ri_idx}-face{group_idx}",
                lctx.stream_idx, lctx.fs_idx
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc face binding id: {e}")))?;
            lctx.ir
                .model
                .appearance_bindings
                .push(AppearanceBinding::new(
                    bind_id,
                    AppearanceTarget::TriangleGroup {
                        tessellation: tess_id.clone(),
                        group: group_name,
                    },
                    app_id,
                ));
        }
    }
    Ok(())
}

fn build_strip_mesh(
    coords: &[FinitePoint3],
    normals: &[FiniteVector3],
    faces: &[crate::tessellation::PrcTessFace],
    has_normals: bool,
    triangle_groups: &mut Vec<TessellationTriangleGroup>,
    face_bindings: &mut Vec<(String, u32)>,
) -> Result<TessellationMesh<FinitePoint3, FiniteVector3>, CodecError> {
    let mut tri_cursor = 0_u32;
    if has_normals {
        let mut strips_out = Vec::new();
        for (face_idx, face) in faces.iter().enumerate() {
            let PrcFacePrimitive::Strips {
                strips,
                normal_strips: Some(norm_strips),
            } = &face.primitive
            else {
                return Err(CodecError::Malformed(
                    "PRC strip normal mismatch across faces".into(),
                ));
            };
            if strips.len() != norm_strips.len() {
                return Err(CodecError::Malformed(
                    "PRC strip and normal strip count mismatch".into(),
                ));
            }
            let start_tri = tri_cursor;
            for (s, ns) in strips.iter().zip(norm_strips.iter()) {
                if s.len() != ns.len() {
                    return Err(CodecError::Malformed(
                        "PRC strip vertex and normal length mismatch".into(),
                    ));
                }
                let mut verts = Vec::with_capacity(s.len());
                for (&vi, &ni) in s.iter().zip(ns.iter()) {
                    let pos = lookup_point(coords, vi)?;
                    let norm = lookup_normal(normals, ni)?;
                    verts.push(ShadedVertex {
                        position: pos,
                        normal: norm,
                    });
                }
                let strip = Strip::new(verts).ok_or_else(|| {
                    CodecError::Malformed("PRC strip spans fewer than 3 vertices".into())
                })?;
                let tris = u32::try_from(strip.triangle_count())
                    .map_err(|_| CodecError::Malformed("PRC triangle count overflow".into()))?;
                tri_cursor = tri_cursor
                    .checked_add(tris)
                    .ok_or_else(|| CodecError::Malformed("PRC triangle count overflow".into()))?;
                strips_out.push(strip);
            }
            push_face_group(
                face_idx,
                start_tri,
                tri_cursor,
                face.style_index,
                triangle_groups,
                face_bindings,
            )?;
        }
        let strips = Strips::new(strips_out)
            .ok_or_else(|| CodecError::Malformed("PRC strip set invalid or empty".into()))?;
        Ok(TessellationMesh::ShadedStrips { strips })
    } else {
        let mut strips_out = Vec::new();
        for (face_idx, face) in faces.iter().enumerate() {
            let PrcFacePrimitive::Strips { strips, .. } = &face.primitive else {
                return Err(CodecError::Malformed("PRC expected strip face".into()));
            };
            let start_tri = tri_cursor;
            for s in strips {
                let mut verts = Vec::with_capacity(s.len());
                for &vi in s {
                    verts.push(lookup_point(coords, vi)?);
                }
                let strip = Strip::new(verts).ok_or_else(|| {
                    CodecError::Malformed("PRC strip spans fewer than 3 vertices".into())
                })?;
                let tris = u32::try_from(strip.triangle_count())
                    .map_err(|_| CodecError::Malformed("PRC triangle count overflow".into()))?;
                tri_cursor = tri_cursor
                    .checked_add(tris)
                    .ok_or_else(|| CodecError::Malformed("PRC triangle count overflow".into()))?;
                strips_out.push(strip);
            }
            push_face_group(
                face_idx,
                start_tri,
                tri_cursor,
                face.style_index,
                triangle_groups,
                face_bindings,
            )?;
        }
        let strips = Strips::new(strips_out)
            .ok_or_else(|| CodecError::Malformed("PRC strip set invalid or empty".into()))?;
        Ok(TessellationMesh::Strips { strips })
    }
}

fn build_triangle_list_mesh(
    coords: &[FinitePoint3],
    normals: &[FiniteVector3],
    faces: &[crate::tessellation::PrcTessFace],
    triangle_groups: &mut Vec<TessellationTriangleGroup>,
    face_bindings: &mut Vec<(String, u32)>,
) -> Result<TessellationMesh<FinitePoint3, FiniteVector3>, CodecError> {
    let any_normals = faces.iter().any(|f| match &f.primitive {
        PrcFacePrimitive::Triangles { normal_indices, .. } => normal_indices.is_some(),
        PrcFacePrimitive::Strips { normal_strips, .. } => normal_strips.is_some(),
        PrcFacePrimitive::Fans { normal_fans, .. } => normal_fans.is_some(),
    });
    let all_normals = faces.iter().all(|f| match &f.primitive {
        PrcFacePrimitive::Triangles { normal_indices, .. } => normal_indices.is_some(),
        PrcFacePrimitive::Strips { normal_strips, .. } => normal_strips.is_some(),
        PrcFacePrimitive::Fans { normal_fans, .. } => normal_fans.is_some(),
    });
    let use_corner_normals = any_normals && all_normals && !normals.is_empty();
    let coord_len = u32::try_from(coords.len())
        .map_err(|_| CodecError::Malformed("PRC vertex count overflows u32".into()))?;

    let mut plain_tris: Vec<[u32; 3]> = Vec::new();
    let mut shaded_tris: Vec<ShadedTriangle<FiniteVector3>> = Vec::new();
    let mut tri_cursor = 0_u32;

    for (face_idx, face) in faces.iter().enumerate() {
        let start_tri = tri_cursor;
        match &face.primitive {
            PrcFacePrimitive::Triangles {
                indices,
                normal_indices,
            } => {
                for (ti, &tri) in indices.iter().enumerate() {
                    ensure_corners_in_range(tri, coord_len)?;
                    if use_corner_normals {
                        let ntri = normal_indices
                            .as_ref()
                            .and_then(|v| v.get(ti))
                            .copied()
                            .ok_or_else(|| {
                                CodecError::Malformed("PRC missing triangle normal indices".into())
                            })?;
                        shaded_tris.push(ShadedTriangle {
                            corners: tri,
                            normals: [
                                lookup_normal(normals, ntri[0])?,
                                lookup_normal(normals, ntri[1])?,
                                lookup_normal(normals, ntri[2])?,
                            ],
                        });
                    } else {
                        plain_tris.push(tri);
                    }
                    tri_cursor = tri_cursor.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("PRC triangle count overflow".into())
                    })?;
                }
            }
            PrcFacePrimitive::Strips {
                strips,
                normal_strips,
            } => {
                for (si, strip) in strips.iter().enumerate() {
                    let nstrip = normal_strips.as_ref().and_then(|v| v.get(si));
                    let Some(run_tris) = strip.len().checked_sub(2) else {
                        return Err(CodecError::Malformed(
                            "PRC strip spans fewer than 3 vertices".into(),
                        ));
                    };
                    for k in 0..run_tris {
                        let k1 = k.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("PRC strip index overflow".into())
                        })?;
                        let k2 = k.checked_add(2).ok_or_else(|| {
                            CodecError::Malformed("PRC strip index overflow".into())
                        })?;
                        let (a, b, c) = if k.is_multiple_of(2) {
                            (k, k1, k2)
                        } else {
                            (k, k2, k1)
                        };
                        let corners = [strip[a], strip[b], strip[c]];
                        ensure_corners_in_range(corners, coord_len)?;
                        if use_corner_normals {
                            let ns = nstrip.ok_or_else(|| {
                                CodecError::Malformed("PRC missing strip normal indices".into())
                            })?;
                            shaded_tris.push(ShadedTriangle {
                                corners,
                                normals: [
                                    lookup_normal(normals, ns[a])?,
                                    lookup_normal(normals, ns[b])?,
                                    lookup_normal(normals, ns[c])?,
                                ],
                            });
                        } else {
                            plain_tris.push(corners);
                        }
                        tri_cursor = tri_cursor.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("PRC triangle count overflow".into())
                        })?;
                    }
                }
            }
            PrcFacePrimitive::Fans { fans, normal_fans } => {
                for (fi, fan) in fans.iter().enumerate() {
                    let nfan = normal_fans.as_ref().and_then(|v| v.get(fi));
                    let Some(run_tris) = fan.len().checked_sub(2) else {
                        return Err(CodecError::Malformed(
                            "PRC fan spans fewer than 3 vertices".into(),
                        ));
                    };
                    for k in 0..run_tris {
                        let b = k.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("PRC fan index overflow".into())
                        })?;
                        let c = k.checked_add(2).ok_or_else(|| {
                            CodecError::Malformed("PRC fan index overflow".into())
                        })?;
                        let corners = [fan[0], fan[b], fan[c]];
                        ensure_corners_in_range(corners, coord_len)?;
                        if use_corner_normals {
                            let nf = nfan.ok_or_else(|| {
                                CodecError::Malformed("PRC missing fan normal indices".into())
                            })?;
                            shaded_tris.push(ShadedTriangle {
                                corners,
                                normals: [
                                    lookup_normal(normals, nf[0])?,
                                    lookup_normal(normals, nf[b])?,
                                    lookup_normal(normals, nf[c])?,
                                ],
                            });
                        } else {
                            plain_tris.push(corners);
                        }
                        tri_cursor = tri_cursor.checked_add(1).ok_or_else(|| {
                            CodecError::Malformed("PRC triangle count overflow".into())
                        })?;
                    }
                }
            }
        }
        push_face_group(
            face_idx,
            start_tri,
            tri_cursor,
            face.style_index,
            triangle_groups,
            face_bindings,
        )?;
    }

    if use_corner_normals {
        Ok(TessellationMesh::CornerShadedList {
            vertices: coords.to_vec(),
            triangles: shaded_tris,
        })
    } else {
        Ok(TessellationMesh::List {
            vertices: coords.to_vec(),
            triangles: plain_tris,
        })
    }
}

fn push_face_group(
    face_idx: usize,
    start_tri: u32,
    end_tri: u32,
    style_index: Option<u32>,
    triangle_groups: &mut Vec<TessellationTriangleGroup>,
    face_bindings: &mut Vec<(String, u32)>,
) -> Result<(), CodecError> {
    if end_tri > start_tri {
        let group_name = format!("face-{face_idx}");
        let mut tris = Vec::new();
        let mut t = start_tri;
        while t < end_tri {
            tris.push(t);
            t = t
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("PRC triangle ordinal overflow".into()))?;
        }
        triangle_groups.push(TessellationTriangleGroup::new(
            Some(group_name.clone()),
            tris,
        ));
        if let Some(style_idx) = style_index {
            face_bindings.push((group_name, style_idx));
        }
    }
    Ok(())
}

fn lower_tess_3d_wire(
    lctx: &mut LowerCtx<'_, '_>,
    part_idx: usize,
    ri_idx: u32,
    ri_style_index: Option<u32>,
    wire: &PrcTess3dWire,
) -> Result<usize, CodecError> {
    let mut added = 0_usize;
    for (poly_idx, polyline) in wire.polylines.iter().enumerate() {
        if polyline.len() < 2 {
            continue;
        }
        let mut points = Vec::with_capacity(polyline.len());
        for &p in polyline {
            points.push(scale_point(p, lctx.mm_per_unit)?);
        }
        let members = NonEmptyMembers::try_from(points)
            .map_err(|e| CodecError::Malformed(format!("PRC wire polyline invalid: {e}")))?;
        let curve_geom = PolylineCurve::from_checked_samples(
            PolylineSamples::Unparameterized { points: members },
            None,
        )
        .map_err(|e| CodecError::Malformed(format!("PRC wire polyline error: {e}")))?;
        let curve_id = CurveId::mint(format!(
            "prc:geometry:curve#s{}-fs{}-p{part_idx}-ri{ri_idx}-wire{poly_idx}",
            lctx.stream_idx, lctx.fs_idx
        ))
        .map_err(|e| CodecError::malformed(format_args!("prc curve id: {e}")))?;
        lctx.ctx.charge_entities(1, "PRC wireframe polyline")?;
        lctx.ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(curve_geom)),
        ));
        if let Some(style_idx) = ri_style_index {
            if let Some(app_id) = resolve_style_appearance_id(lctx.style_ids, style_idx) {
                let bind_id = AppearanceBindingId::mint(format!(
                    "prc:model:appearance-binding#s{}-fs{}-p{part_idx}-ri{ri_idx}-wire{poly_idx}",
                    lctx.stream_idx, lctx.fs_idx
                ))
                .map_err(|e| CodecError::malformed(format_args!("prc wire binding id: {e}")))?;
                lctx.ir
                    .model
                    .appearance_bindings
                    .push(AppearanceBinding::new(
                        bind_id,
                        AppearanceTarget::Curve(curve_id),
                        app_id,
                    ));
            }
        }
        added = checked_add(added, 1)?;
    }
    Ok(added)
}

fn lower_product_occurrences(
    lctx: &mut LowerCtx<'_, '_>,
    unit_system: Option<&UnitSystem>,
    part_def_ids: &[ProductDefinitionId],
) -> Result<LoweredCounts, CodecError> {
    let occ_len = lctx.tree.product_occurrences.len();
    let mut is_child = lctx
        .ctx
        .alloc_filled(occ_len, false, "PRC child occurrence flags")?;
    for occ in &lctx.tree.product_occurrences {
        for &son in &occ.son_occurrence_indices {
            let son_idx = usize::try_from(son)
                .map_err(|_| CodecError::Malformed("PRC child occurrence index overflow".into()))?;
            let slot = is_child.get_mut(son_idx).ok_or_else(|| {
                CodecError::Malformed(format!("PRC child occurrence index {son} out of range"))
            })?;
            *slot = true;
        }
    }

    // Mint assembly ProductDefinitionIds for occurrences that own child occurrences
    // without referencing a single PartDefinition.
    let mut asm_def_ids: BTreeMap<usize, ProductDefinitionId> = BTreeMap::new();
    for (occ_idx, occ) in lctx.tree.product_occurrences.iter().enumerate() {
        if !occ.son_occurrence_indices.is_empty() && occ.part_index.is_none() {
            let asm_id = ProductDefinitionId::mint(format!(
                "prc:model:product#s{}-fs{}-asm{occ_idx}",
                lctx.stream_idx, lctx.fs_idx
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc assembly id: {e}")))?;
            asm_def_ids.insert(occ_idx, asm_id);
        }
    }

    // Guard against occurrence graph cycles via DFS coloring.
    let mut color = lctx
        .ctx
        .alloc_filled(occ_len, 0_u8, "PRC occurrence cycle colors")?;
    for start in 0..occ_len {
        if color[start] == 0 {
            check_occ_cycles(start, &lctx.tree.product_occurrences, &mut color)?;
        }
    }

    let mut counts = LoweredCounts::default();

    // Emit assembly ProductDefinitions first and record each child occurrence.
    for (occ_idx, occ) in lctx.tree.product_occurrences.iter().enumerate() {
        let Some(asm_id) = asm_def_ids.get(&occ_idx).cloned() else {
            continue;
        };
        lctx.ctx.charge_entities(1, "PRC assembly definition")?;
        let mut def = if is_child[occ_idx] {
            ProductDefinition::new(asm_id.clone(), Storage::Embedded)
        } else {
            ProductDefinition::root(asm_id.clone(), ExternalDocument::default())
        };
        def.kind = Some(ProductDefinitionKind::Assembly);
        def.source_name.clone_from(&occ.name);
        def.label.clone_from(&occ.name);
        def.units = unit_system.cloned();
        if let Some(pid) = &occ.persistent_id {
            if let Some(key) = NonBlankString::new("prc.persistent_id") {
                def.bom_properties.insert(key, pid.clone());
            }
        }

        for &son in &occ.son_occurrence_indices {
            let son_idx = usize::try_from(son)
                .map_err(|_| CodecError::Malformed("PRC child occurrence index overflow".into()))?;
            let son_occ = lctx.tree.product_occurrences.get(son_idx).ok_or_else(|| {
                CodecError::Malformed(format!("PRC child occurrence index {son} out of range"))
            })?;
            let prototype = resolve_prototype(son_idx, son_occ, part_def_ids, &asm_def_ids)?;
            let occ_id = OccurrenceId::mint(format!(
                "prc:model:occurrence#s{}-fs{}-p{occ_idx}-occ{son_idx}",
                lctx.stream_idx, lctx.fs_idx
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc occurrence id: {e}")))?;
            lctx.ctx.charge_entities(1, "PRC product occurrence")?;
            let transform = resolve_occurrence_transform(son_occ, lctx.globals, lctx.mm_per_unit)?;
            let mut ir_occ = Occurrence::new(occ_id.clone(), prototype, Some(transform));
            ir_occ.name.clone_from(&son_occ.name);
            ir_occ.visible = son_occ.visible;
            def.occurrences.push(occ_id);
            lctx.ir.model.occurrences.push(ir_occ);
            counts.occurrences = checked_add(counts.occurrences, 1)?;
        }

        lctx.ir.model.product_definitions.push(def);
    }

    Ok(counts)
}

fn check_occ_cycles(
    node: usize,
    occs: &[crate::tree::PrcProductOccurrence],
    color: &mut [u8],
) -> Result<(), CodecError> {
    color[node] = 1;
    for &son in &occs[node].son_occurrence_indices {
        let son_idx = usize::try_from(son)
            .map_err(|_| CodecError::Malformed("PRC child occurrence index overflow".into()))?;
        if son_idx >= occs.len() {
            return Err(CodecError::Malformed(format!(
                "PRC child occurrence index {son} out of range"
            )));
        }
        match color[son_idx] {
            1 => {
                return Err(CodecError::Malformed(format!(
                    "PRC product occurrence cycle detected at index {son_idx}"
                )));
            }
            0 => check_occ_cycles(son_idx, occs, color)?,
            _ => {}
        }
    }
    color[node] = 2;
    Ok(())
}

fn resolve_prototype(
    occ_idx: usize,
    occ: &crate::tree::PrcProductOccurrence,
    part_def_ids: &[ProductDefinitionId],
    asm_def_ids: &BTreeMap<usize, ProductDefinitionId>,
) -> Result<ProductDefinitionId, CodecError> {
    if let Some(part_raw) = occ.part_index {
        let p_idx = usize::try_from(part_raw)
            .map_err(|_| CodecError::Malformed("PRC part index overflow".into()))?;
        return part_def_ids.get(p_idx).cloned().ok_or_else(|| {
            CodecError::Malformed(format!(
                "PRC occurrence {occ_idx} references missing part {part_raw}"
            ))
        });
    }
    if let Some(proto_raw) = occ.prototype_index {
        let proto_idx = usize::try_from(proto_raw)
            .map_err(|_| CodecError::Malformed("PRC prototype index overflow".into()))?;
        if let Some(id) = asm_def_ids.get(&proto_idx) {
            return Ok(id.clone());
        }
        if let Some(id) = part_def_ids.get(proto_idx) {
            return Ok(id.clone());
        }
        return Err(CodecError::Malformed(format!(
            "PRC occurrence {occ_idx} references missing prototype {proto_raw}"
        )));
    }
    if let Some(id) = asm_def_ids.get(&occ_idx) {
        return Ok(id.clone());
    }
    Err(CodecError::Malformed(format!(
        "PRC occurrence {occ_idx} has neither part, prototype, nor children"
    )))
}

fn resolve_occurrence_transform(
    occ: &crate::tree::PrcProductOccurrence,
    globals: &PrcGlobals,
    mm_per_unit: f64,
) -> Result<cadmpeg_ir::transform::Transform, CodecError> {
    if let Some(loc) = &occ.location {
        return loc.to_cadir_transform(mm_per_unit);
    }
    if let Some(loc_raw) = occ.location_index {
        let idx = usize::try_from(loc_raw)
            .map_err(|_| CodecError::Malformed("PRC location index overflow".into()))?;
        let loc = globals.transforms.get(idx).ok_or_else(|| {
            CodecError::Malformed(format!(
                "PRC globals transform index {loc_raw} out of range"
            ))
        })?;
        return loc.to_cadir_transform(mm_per_unit);
    }
    Ok(cadmpeg_ir::transform::Transform::identity())
}

fn resolve_style_appearance_id(
    style_ids: &[Option<AppearanceId>],
    style_index: u32,
) -> Option<AppearanceId> {
    let idx = usize::try_from(style_index).ok()?;
    style_ids.get(idx).and_then(Clone::clone)
}

fn scale_point(raw: [f64; 3], mm_per_unit: f64) -> Result<FinitePoint3, CodecError> {
    let x = FiniteReal::new(raw[0] * mm_per_unit)
        .ok_or_else(|| CodecError::Malformed("PRC scaled point x is non-finite".into()))?;
    let y = FiniteReal::new(raw[1] * mm_per_unit)
        .ok_or_else(|| CodecError::Malformed("PRC scaled point y is non-finite".into()))?;
    let z = FiniteReal::new(raw[2] * mm_per_unit)
        .ok_or_else(|| CodecError::Malformed("PRC scaled point z is non-finite".into()))?;
    Ok(FinitePoint3::from_coordinates(x, y, z))
}

fn admit_unit_normal(raw: [f64; 3]) -> Result<FiniteVector3, CodecError> {
    let len_sq = raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2];
    if !len_sq.is_finite() || len_sq <= 0.0 {
        return Err(CodecError::Malformed(
            "PRC tessellation normal is zero-length or non-finite".into(),
        ));
    }
    let inv = 1.0 / len_sq.sqrt();
    let x = FiniteReal::new(raw[0] * inv)
        .ok_or_else(|| CodecError::Malformed("PRC normal x is non-finite".into()))?;
    let y = FiniteReal::new(raw[1] * inv)
        .ok_or_else(|| CodecError::Malformed("PRC normal y is non-finite".into()))?;
    let z = FiniteReal::new(raw[2] * inv)
        .ok_or_else(|| CodecError::Malformed("PRC normal z is non-finite".into()))?;
    Ok(FiniteVector3::from_components(x, y, z))
}

fn lookup_point(coords: &[FinitePoint3], raw_idx: u32) -> Result<FinitePoint3, CodecError> {
    let idx = usize::try_from(raw_idx)
        .map_err(|_| CodecError::Malformed("PRC vertex index overflows usize".into()))?;
    coords.get(idx).copied().ok_or_else(|| {
        CodecError::Malformed(format!(
            "PRC vertex index {idx} out of range (len {})",
            coords.len()
        ))
    })
}

fn lookup_normal(normals: &[FiniteVector3], raw_idx: u32) -> Result<FiniteVector3, CodecError> {
    let idx = usize::try_from(raw_idx)
        .map_err(|_| CodecError::Malformed("PRC normal index overflows usize".into()))?;
    normals.get(idx).copied().ok_or_else(|| {
        CodecError::Malformed(format!(
            "PRC normal index {idx} out of range (len {})",
            normals.len()
        ))
    })
}

fn ensure_corners_in_range(corners: [u32; 3], len: u32) -> Result<(), CodecError> {
    for c in corners {
        if c >= len {
            return Err(CodecError::Malformed(format!(
                "PRC triangle corner index {c} out of range (len {len})"
            )));
        }
    }
    Ok(())
}

fn insert_real_prop(map: &mut BTreeMap<NonBlankString, FiniteReal>, name: &str, value: f64) {
    if let (Some(key), Some(real)) = (NonBlankString::new(name), FiniteReal::new(value)) {
        map.insert(key, real);
    }
}

fn insert_rgb_props(map: &mut BTreeMap<NonBlankString, FiniteReal>, prefix: &str, rgb: [f64; 3]) {
    insert_real_prop(map, &format!("{prefix}_r"), rgb[0]);
    insert_real_prop(map, &format!("{prefix}_g"), rgb[1]);
    insert_real_prop(map, &format!("{prefix}_b"), rgb[2]);
}

/// Relative tolerance used when matching a resolved `mm_per_unit` scalar to
/// a standard [`UnitSymbol`].
const UNIT_SCALE_REL_TOL: f64 = 1.0e-9;

fn unit_system_for_mm(mm_per_unit: f64) -> Option<UnitSystem> {
    const LENGTH_UNITS: &[UnitSymbol] = &[
        UnitSymbol::Nm,
        UnitSymbol::Um,
        UnitSymbol::Mm,
        UnitSymbol::Cm,
        UnitSymbol::M,
        UnitSymbol::Km,
        UnitSymbol::In,
        UnitSymbol::Ft,
        UnitSymbol::Yd,
    ];
    LENGTH_UNITS
        .iter()
        .copied()
        .find(|symbol| {
            let factor = symbol.canonical().0;
            ((mm_per_unit - factor) / factor).abs() <= UNIT_SCALE_REL_TOL
        })
        .map(UnitSystem::new)
}

fn checked_add(a: usize, b: usize) -> Result<usize, CodecError> {
    a.checked_add(b)
        .ok_or_else(|| CodecError::malformed("PRC lowered entity count overflow"))
}
