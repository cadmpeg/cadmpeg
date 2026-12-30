// SPDX-License-Identifier: Apache-2.0
//! Revit material resolution following Autodesk Revit's precedence order:
//! painted face -> solid face -> instance form/parameter -> type -> category.
//!
//! Phase graphic overrides are exposed separately as data and do not mutate
//! the element's native material resolution.

use crate::model::RvtModel;

/// Source level that supplied a resolved material identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaterialSource {
    /// Explicit face paint override.
    PaintedFace,
    /// Render style stored directly on a solid face (`m_renderStyleId`).
    SolidFace,
    /// Instance-level form override or material parameter.
    InstanceParameter,
    /// Family or system type material (`m_geomTag2MaterialId`, compound layer,
    /// curtain render style, stair/railing type).
    Type,
    /// Category or subcategory graphic-style material (`GStyle.m_materialElemId`).
    Category,
}

/// Resolved material reference and its winning precedence level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedMaterial {
    pub(crate) material_id: u64,
    pub(crate) source: MaterialSource,
}

/// Inputs supplied for one face or solid when resolving its material.
///
/// The `geometry` module populates per-face references (`painted_face_material`,
/// `solid_face_material`, `geom_tag`); this resolver applies Revit's order of
/// precedence.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FaceMaterialQuery {
    pub(crate) element_id: u64,
    pub(crate) type_id: Option<u64>,
    pub(crate) category_id: Option<i64>,
    pub(crate) geom_tag: Option<i64>,
    pub(crate) layer_index: Option<usize>,
    pub(crate) painted_face_material: Option<u64>,
    pub(crate) solid_face_material: Option<u64>,
    pub(crate) instance_material_override: Option<u64>,
}

/// Resolves the winning material for a face or solid according to Revit's
/// precedence order.
pub(crate) fn resolve_face_material(
    model: &RvtModel,
    query: FaceMaterialQuery,
) -> Option<ResolvedMaterial> {
    let valid_mat = |id: u64| model.materials.contains_key(&id);

    if let Some(id) = query.painted_face_material.filter(|&id| valid_mat(id)) {
        return Some(ResolvedMaterial {
            material_id: id,
            source: MaterialSource::PaintedFace,
        });
    }
    if let Some(id) = query.solid_face_material.filter(|&id| valid_mat(id)) {
        return Some(ResolvedMaterial {
            material_id: id,
            source: MaterialSource::SolidFace,
        });
    }
    if let Some(id) = query.instance_material_override.filter(|&id| valid_mat(id)) {
        return Some(ResolvedMaterial {
            material_id: id,
            source: MaterialSource::InstanceParameter,
        });
    }
    if let Some(id) = find_instance_material_param(model, query.element_id) {
        return Some(ResolvedMaterial {
            material_id: id,
            source: MaterialSource::InstanceParameter,
        });
    }

    let type_id = query.type_id.or_else(|| {
        model
            .elements
            .get(&query.element_id)
            .and_then(|e| e.type_id)
    });
    if let Some(tid) = type_id {
        if let Some(id) = find_type_material(model, tid, query.geom_tag, query.layer_index) {
            return Some(ResolvedMaterial {
                material_id: id,
                source: MaterialSource::Type,
            });
        }
    }

    let category_id = query.category_id.or_else(|| {
        model
            .elements
            .get(&query.element_id)
            .and_then(|e| e.category_id)
    });
    if let Some(cid) = category_id {
        if let Some(id) = find_category_material(model, cid) {
            return Some(ResolvedMaterial {
                material_id: id,
                source: MaterialSource::Category,
            });
        }
    }

    None
}

/// Returns the material of the category's projection (type 1) or cut (type 2)
/// `GStyleElem`, preferring projection.
pub(crate) fn find_category_material(model: &RvtModel, category_id: i64) -> Option<u64> {
    let mut cut_fallback = None;
    for gs in model.gstyles.values() {
        if gs.category_id != Some(category_id) {
            continue;
        }
        let Some(mid) = gs
            .material_id
            .filter(|&id| model.materials.contains_key(&id))
        else {
            continue;
        };
        if gs.gstyle_type == Some(1) {
            return Some(mid);
        }
        if cut_fallback.is_none() {
            cut_fallback = Some(mid);
        }
    }
    cut_fallback
}

/// Looks up the first instance-level material parameter referencing a known
/// `MaterialElem`.
fn find_instance_material_param(model: &RvtModel, element_id: u64) -> Option<u64> {
    let params = model.element_params.get(&element_id)?;
    for p in params {
        let Some(eid) = p.elem_id_value.filter(|&id| id > 0) else {
            continue;
        };
        let Ok(uid) = u64::try_from(eid) else {
            continue;
        };
        if model.materials.contains_key(&uid) {
            return Some(uid);
        }
    }
    None
}

fn find_type_material(
    model: &RvtModel,
    type_id: u64,
    geom_tag: Option<i64>,
    layer_index: Option<usize>,
) -> Option<u64> {
    let tm = model.type_materials.get(&type_id)?;
    let valid = |id: u64| model.materials.contains_key(&id);

    if let Some(mid) = tm.primary_material_id.filter(|&id| valid(id)) {
        return Some(mid);
    }
    if let Some(tag) = geom_tag {
        if let Some((_, Some(mid))) = tm
            .geom_tag_materials
            .iter()
            .find(|(t, _)| *t == tag)
            .copied()
        {
            if valid(mid) {
                return Some(mid);
            }
        }
    }
    if let Some(idx) = layer_index {
        if let Some(layer) = tm.layers.get(idx) {
            if let Some(mid) = layer.material_id.filter(|&id| valid(id)) {
                return Some(mid);
            }
        }
    }
    if let Some(mid) = tm
        .geom_tag_materials
        .iter()
        .find_map(|(_, m)| (*m).filter(|&id| valid(id)))
    {
        return Some(mid);
    }
    if let Some(mid) = tm
        .layers
        .iter()
        .find_map(|l| l.material_id.filter(|&id| valid(id)))
    {
        return Some(mid);
    }
    if let Some(mid) = tm
        .part_material_ids
        .iter()
        .find_map(|m| (*m).filter(|&id| valid(id)))
    {
        return Some(mid);
    }
    None
}
