// SPDX-License-Identifier: Apache-2.0
//! Schema-directed object-graph extractors for placement-domain Revit elements.

use cadmpeg_ir::transform::Transform;

use crate::model::{ElementSummary, FamilyEntry, LevelEntry, PhaseEntry, RvtModel, TypeEntry};
use crate::reader::{GraphObject, ObjectGraph};
use crate::space;
use crate::value::{format_guid, FieldValue, ObjData};

use super::{
    ActiveGeoTracker, ArrayRecord, AssemblyRecord, AssemblyTypeRecord, BasePointRecord,
    CurveDrivenInfo, DesignOptionSetRecord, FamSymSurrogateRecord, FamilyInstanceRecord,
    FamilyMetaRecord, FamilySurrogateRecord, GeoLocationRecord, GeoSiteRecord, GroupRecord,
    GroupTypeRecord, JoistSystemRecord, LevelAliasRecord, LevelRecord, LinkInstanceRecord,
    LinkSymbolRecord, PhaseRecord, PlacementData, SketchPlaneRecord, SymbolRecord, TrussRecord,
};

fn positive_elem_id(val: Option<&FieldValue>) -> Option<u64> {
    val?.elem_id_nonneg()
}

fn nonzero_elem_id(val: Option<&FieldValue>) -> Option<u64> {
    val?.elem_id_pos()
}

fn non_empty_str(val: Option<&FieldValue>) -> Option<String> {
    let v = val?;
    let s = v
        .as_str()
        .or_else(|| v.as_obj()?.get("m_str")?.as_str())?
        .trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn first_obj_of<'a>(graph: &'a ObjectGraph, class_name: &str) -> Option<(usize, &'a GraphObject)> {
    graph
        .objects
        .iter()
        .enumerate()
        .find(|(_, o)| o.class_name.as_ref() == class_name)
}

fn first_obj_ending<'a>(graph: &'a ObjectGraph, suffix: &str) -> Option<(usize, &'a GraphObject)> {
    graph
        .objects
        .iter()
        .enumerate()
        .find(|(_, o)| o.class_name.ends_with(suffix))
}

pub(crate) fn symbol_info_name(graph: &ObjectGraph, root_idx: usize) -> Option<String> {
    if let Some((_, sym_info)) = graph.follow_field(root_idx, "m_symbolInfo") {
        if let Some(name) = non_empty_str(sym_info.field("m_name")) {
            return Some(name);
        }
    }
    if let Some(sym_val) = graph
        .objects
        .get(root_idx)
        .and_then(|o| o.field("m_symbolInfo"))
    {
        if let Some(name) = non_empty_str(sym_val.get("m_name")) {
            return Some(name);
        }
    }
    first_obj_of(graph, "SymbolInfo").and_then(|(_, obj)| non_empty_str(obj.field("m_name")))
}

fn extract_trf_rows(trf: &ObjData) -> Option<([[f64; 3]; 3], [f64; 3])> {
    let rows_val = trf.array_field("m_3x3")?;
    if rows_val.len() != 3 {
        return None;
    }
    let mut rows = [[0.0_f64; 3]; 3];
    for (dst, rv) in rows.iter_mut().zip(rows_val.iter()) {
        let pt = rv.as_point3_ft()?;
        if !pt.iter().all(|c| c.is_finite()) {
            return None;
        }
        *dst = pt;
    }
    let origin = trf.get("m_or")?.as_point3_ft()?;
    if !origin.iter().all(|c| c.is_finite()) {
        return None;
    }
    Some((rows, origin))
}

fn extract_instance_info(graph: &ObjectGraph, root_idx: usize) -> Option<&ObjData> {
    if let Some((_, info)) = graph.follow_field(root_idx, "m_pInstanceInfo") {
        if info.class_name.as_ref() == "InstanceInfo" {
            return Some(&info.fields);
        }
    }
    first_obj_of(graph, "InstanceInfo").map(|(_, info)| &info.fields)
}

fn extract_trf_transform(trf: &ObjData) -> (Option<Transform>, bool) {
    let Some((rows, origin)) = extract_trf_rows(trf) else {
        return (None, true);
    };
    match space::transform_from_rows_ft(rows, origin) {
        Some(xf) => (Some(xf), false),
        None => (None, true),
    }
}

fn curve_endpoints_from_obj(curve: &ObjData) -> (Option<[f64; 3]>, Option<[f64; 3]>) {
    if let (Some(p0), Some(p1)) = (
        curve.get("m_start").and_then(FieldValue::as_point3_ft),
        curve.get("m_end").and_then(FieldValue::as_point3_ft),
    ) {
        return (Some(p0), Some(p1));
    }
    if let Some(ends) = curve.array_field("m_ends") {
        if ends.len() == 2 {
            let p0 = ends[0].as_point3_ft();
            let p1 = ends[1].as_point3_ft();
            if p0.is_some() && p1.is_some() {
                return (p0, p1);
            }
        }
    }
    // `GLine` representation: m_origin + m_endParams[i] * m_dirVec.
    if let (Some(origin), Some(dir), Some(params)) = (
        curve.get("m_origin").and_then(FieldValue::as_point3_ft),
        curve.get("m_dirVec").and_then(FieldValue::as_point3_ft),
        curve.array_field("m_endParams"),
    ) {
        if params.len() == 2 {
            if let (Some(t0), Some(t1)) = (params[0].as_f64(), params[1].as_f64()) {
                if t0.is_finite()
                    && t1.is_finite()
                    && origin.iter().all(|c| c.is_finite())
                    && dir.iter().all(|c| c.is_finite())
                {
                    let p0 = [
                        origin[0] + t0 * dir[0],
                        origin[1] + t0 * dir[1],
                        origin[2] + t0 * dir[2],
                    ];
                    let p1 = [
                        origin[0] + t1 * dir[0],
                        origin[1] + t1 * dir[1],
                        origin[2] + t1 * dir[2],
                    ];
                    return (Some(p0), Some(p1));
                }
            }
        }
    }
    (None, None)
}

fn extract_curve_pair(
    graph: &ObjectGraph,
    driver_idx: usize,
    obj: &ObjData,
) -> (Option<[f64; 3]>, Option<[f64; 3]>) {
    for key in ["m_oInsertionCurve", "m_oLocationCurve", "m_pCrv"] {
        if let Some((_, curve_obj)) = graph.follow_field(driver_idx, key) {
            let (p0, p1) = curve_endpoints_from_obj(&curve_obj.fields);
            if p0.is_some() && p1.is_some() {
                return (p0, p1);
            }
        }
        if let Some(curve) = obj.get(key).and_then(FieldValue::as_obj) {
            let (p0, p1) = curve_endpoints_from_obj(curve);
            if p0.is_some() && p1.is_some() {
                return (p0, p1);
            }
        }
    }
    (None, None)
}

fn extract_curve_driver(graph: &ObjectGraph, root_idx: usize) -> Option<CurveDrivenInfo> {
    let (driver_idx, driver) = graph.follow_field(root_idx, "m_pCurveDriver")?;
    let mut info = CurveDrivenInfo {
        driver_class: driver.class_name.to_string(),
        ref_level_id: nonzero_elem_id(driver.field("m_refLevelId")),
        rotation_rad: driver
            .field("m_rotation")
            .or_else(|| driver.field("m_orientationAngle"))
            .and_then(FieldValue::as_f64)
            .filter(|v| v.is_finite()),
        ..CurveDrivenInfo::default()
    };
    if let Some(levels) = driver.field("m_refLevels").and_then(FieldValue::as_array) {
        info.ref_level_ids = levels
            .iter()
            .filter_map(|v| nonzero_elem_id(Some(v)))
            .collect();
    }
    if let Some(offsets) = driver
        .field("m_refLevelOffsets")
        .and_then(FieldValue::as_array)
    {
        info.ref_level_offsets_ft = offsets
            .iter()
            .filter_map(FieldValue::as_f64)
            .filter(|v| v.is_finite())
            .collect();
    }
    let (start, end) = extract_curve_pair(graph, driver_idx, &driver.fields);
    info.start_ft = start;
    info.end_ft = end;
    Some(info)
}

fn extract_elem_id_pair_set(graph: &ObjectGraph) -> Vec<(u64, Option<i64>)> {
    let Some((_, set_obj)) = first_obj_of(graph, "ElementIdIndexPairSet") else {
        return Vec::new();
    };
    let Some(items) = set_obj.field("m_data").and_then(FieldValue::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(obj) = item.as_obj() else {
            continue;
        };
        if let Some(eid) = nonzero_elem_id(obj.get("m_elementId")) {
            let idx = obj.get("m_index").and_then(FieldValue::as_i64);
            out.push((eid, idx));
        }
    }
    out
}

fn extract_i64_set(root: &GraphObject, field_name: &str) -> std::collections::BTreeSet<i64> {
    root.field(field_name)
        .and_then(FieldValue::as_array)
        .map(|items| items.iter().filter_map(FieldValue::as_i64).collect())
        .unwrap_or_default()
}

pub(crate) fn handle_family_instance(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut rec = FamilyInstanceRecord {
        id: elem.id,
        category_id: elem.category_id,
        master_symbol_id: nonzero_elem_id(root.field("m_masterSymbolId")),
        level_id: nonzero_elem_id(root.field("m_assocLevelId")).or(elem.level_id),
        schedule_level_id: nonzero_elem_id(root.field("m_scheduleOnlyLevelId")),
        elevation_ft: root
            .field("m_elevation")
            .and_then(FieldValue::as_f64)
            .filter(|v| v.is_finite()),
        host_id: nonzero_elem_id(root.field("m_hostId")),
        owner_view_id: nonzero_elem_id(root.field("m_ownerDBViewId")),
        super_instance_id: nonzero_elem_id(root.field("m_superInstanceId")),
        flipped_x: root.field("m_flippedX").and_then(FieldValue::as_bool),
        flipped_y: root.field("m_flippedY").and_then(FieldValue::as_bool),
        flipped_from_to_room: root
            .field("m_flippedFromToRoom")
            .and_then(FieldValue::as_bool),
        flags: if root
            .field("m_workPlaneBased")
            .and_then(FieldValue::as_bool)
            .unwrap_or(false)
        {
            FamilyInstanceRecord::FLAG_WORK_PLANE_BASED
        } else {
            0
        } | if root
            .field("m_invisible")
            .and_then(FieldValue::as_bool)
            .unwrap_or(false)
        {
            FamilyInstanceRecord::FLAG_INVISIBLE
        } else {
            0
        } | if first_obj_of(graph, "CopyGeomToInstGStep").is_some() {
            FamilyInstanceRecord::FLAG_HAS_OWN_GEOMETRY
        } else {
            0
        },
        work_plane_flipped: root
            .field("m_workPlaneFlipped")
            .and_then(FieldValue::as_bool),
        vertical: root.field("m_bVertical").and_then(FieldValue::as_bool),
        insert_orientation: root
            .field("m_insertOrientation")
            .and_then(FieldValue::as_i64),
        created_phase_id: positive_elem_id(root.field("m_createdPhaseId"))
            .or(elem.created_phase_id),
        demolished_phase_id: positive_elem_id(root.field("m_demolishedPhaseId"))
            .or(elem.demolished_phase_id),
        design_option_id: nonzero_elem_id(root.field("m_designOptionId")).or(elem.design_option_id),
        workset_id: elem.workset_id,
        unplaced_owner_id: nonzero_elem_id(root.field("m_unplacedOwnerId")),
        curve_driven: extract_curve_driver(graph, 0),
        ..FamilyInstanceRecord::default()
    };

    if let Some(sub_table) = root
        .field("m_subInstTable")
        .and_then(FieldValue::map_entries)
    {
        for (first, _) in sub_table {
            if let Some(child_id) = nonzero_elem_id(Some(first)) {
                rec.sub_instance_ids.push(child_id);
            }
        }
    }

    if let Some(info) = extract_instance_info(graph, 0) {
        rec.drawn_symbol_id = nonzero_elem_id(info.get("m_symbolId"));
        if let Some(trf) = info.get("m_Trf").and_then(FieldValue::as_obj) {
            let (xf, invalid) = extract_trf_transform(trf);
            rec.transform_mm = xf;
            rec.transform_invalid = invalid;
            if invalid {
                placement.transform_errors.push((
                    elem.id,
                    "FamilyInstance InstanceInfo.m_Trf is singular or non-finite".to_owned(),
                ));
            }
        }
    }

    if rec.transform_mm.is_none() && !rec.transform_invalid {
        if let (Some(origin), Some(ref_dir), Some(z_axis)) = (
            root.field("m_instOrigin")
                .and_then(FieldValue::as_point3_ft),
            root.field("m_RefDir").and_then(FieldValue::as_point3_ft),
            root.field("m_zAxis").and_then(FieldValue::as_point3_ft),
        ) {
            let y_axis = [
                z_axis[1] * ref_dir[2] - z_axis[2] * ref_dir[1],
                z_axis[2] * ref_dir[0] - z_axis[0] * ref_dir[2],
                z_axis[0] * ref_dir[1] - z_axis[1] * ref_dir[0],
            ];
            if let Some(xf) = space::transform_from_basis_ft(ref_dir, y_axis, z_axis, origin) {
                rec.transform_mm = Some(xf);
                rec.transform_from_axes_fallback = true;
            }
        }
    }

    if let Some((_, dpm)) = first_obj_ending(graph, "FamInstDesignPropertyManager") {
        rec.room_id = nonzero_elem_id(dpm.field("m_idRoom"));
        rec.space_id = nonzero_elem_id(dpm.field("m_idSpace"));
    }

    if let Some((_, grp)) = first_obj_of(graph, "ElementGroupMembership") {
        rec.group_membership_id = nonzero_elem_id(grp.field("m_groupId"));
    }
    if let Some((_, asm)) = first_obj_of(graph, "AssemblyGroupMembership") {
        rec.assembly_membership_id = nonzero_elem_id(asm.field("m_groupId"));
    }
    if let Some((_, arr)) = first_obj_of(graph, "BaseArrayMembership") {
        rec.array_membership_id = nonzero_elem_id(arr.field("m_groupId"));
    }
    if let Some((_, adaptive)) = first_obj_of(graph, "AdaptiveOwnerFamCell") {
        rec.flags |= FamilyInstanceRecord::FLAG_ADAPTIVE;
        rec.adaptive_origin_point_id = nonzero_elem_id(adaptive.field("m_originPointId"));
    } else if first_obj_of(graph, "AdaptiveLoadedFamCell").is_some()
        || first_obj_of(graph, "PointAdaptiveInstanceMembership").is_some()
    {
        rec.flags |= FamilyInstanceRecord::FLAG_ADAPTIVE;
    }

    if rec.is_adaptive() {
        placement.adaptive_instance_ids.insert(elem.id);
    }
    placement.family_instances.insert(elem.id, rec);
}

pub(crate) fn handle_symbol(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = symbol_info_name(graph, 0)
        .or_else(|| non_empty_str(root.field("m_name")))
        .or_else(|| non_empty_str(root.field("m_strName")))
        .or_else(|| elem.name.clone());
    let family_id = nonzero_elem_id(root.field("m_familyId"))
        .or_else(|| nonzero_elem_id(root.field("m_famId")));
    let master_id = nonzero_elem_id(root.field("m_masterId"));
    let category_id = root
        .field("m_categoryId")
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1)
        .or(elem.category_id);

    model.types.insert(
        elem.id,
        TypeEntry {
            id: elem.id,
            family_id,
            name: name.clone(),
            category_id,
        },
    );
    placement.symbols.insert(
        elem.id,
        SymbolRecord {
            class_name: elem.class_name.clone(),
            name,
            family_id,
            master_id,
            category_id,
        },
    );
}

pub(crate) fn handle_family(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = non_empty_str(root.field("m_name")).or_else(|| elem.name.clone());
    let category_id = root
        .field("m_categoryId")
        .and_then(FieldValue::as_elem_id)
        .filter(|&id| id != -1)
        .or(elem.category_id);

    model
        .families
        .entry(elem.id)
        .and_modify(|e| {
            if e.name.is_none() {
                e.name.clone_from(&name);
            }
            if e.category_id.is_none() {
                e.category_id = category_id;
            }
        })
        .or_insert_with(|| FamilyEntry {
            name: name.clone(),
            category_id,
            content_key: None,
            in_content_documents: false,
            symbol_ids: Vec::new(),
        });
    placement
        .families
        .insert(elem.id, FamilyMetaRecord { name, category_id });
}

pub(crate) fn handle_family_surrogate(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    placement.family_surrogates.insert(
        elem.id,
        FamilySurrogateRecord {
            target_elem_id: nonzero_elem_id(root.field("m_elemId")),
            name: non_empty_str(root.field("m_name")),
            category_id: root
                .field("m_categoryId")
                .and_then(FieldValue::as_elem_id)
                .filter(|&id| id != -1),
            is_adaptive: root
                .field("m_bIsAdaptive")
                .and_then(FieldValue::as_bool)
                .unwrap_or(false),
        },
    );
}

pub(crate) fn handle_famsym_surrogate(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    placement.famsym_surrogates.insert(
        elem.id,
        FamSymSurrogateRecord {
            target_elem_id: nonzero_elem_id(root.field("m_elemId")),
            name: non_empty_str(root.field("m_name")),
        },
    );
}

pub(crate) fn handle_link_symbol(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = symbol_info_name(graph, 0);
    let loc = root
        .field("m_otherDocModelLocation")
        .and_then(FieldValue::as_obj);
    let saved_path = loc
        .and_then(|l| l.get("m_lastKnownModelPath"))
        .and_then(FieldValue::as_obj)
        .and_then(|p| non_empty_str(p.get("m_path")));
    let model_guid = loc
        .and_then(|l| l.get("m_modelIdentity"))
        .and_then(FieldValue::as_obj)
        .and_then(|m| m.get("m_identityGUID"))
        .and_then(FieldValue::as_guid_deep)
        .filter(|g| *g != [0_u8; 16])
        .map(format_guid);

    placement.link_symbols.insert(
        elem.id,
        LinkSymbolRecord {
            id: elem.id,
            name,
            saved_path,
            model_guid,
            is_attachment: root
                .field("m_isAttachment")
                .and_then(FieldValue::as_bool)
                .unwrap_or(false),
            is_relative: root
                .field("m_relative")
                .and_then(FieldValue::as_bool)
                .unwrap_or(false),
            should_load_source: root
                .field("m_shouldLoadSource")
                .and_then(FieldValue::as_bool),
        },
    );
}

pub(crate) fn handle_link_instance(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut rec = LinkInstanceRecord {
        id: elem.id,
        instance_name: non_empty_str(root.field("m_name")),
        parent_instance_id: nonzero_elem_id(root.field("m_parentInstanceId")),
        id_in_other_doc: nonzero_elem_id(root.field("m_idInOtherDoc")),
        created_phase_id: positive_elem_id(root.field("m_createdPhaseId"))
            .or(elem.created_phase_id),
        demolished_phase_id: positive_elem_id(root.field("m_demolishedPhaseId"))
            .or(elem.demolished_phase_id),
        design_option_id: nonzero_elem_id(root.field("m_designOptionId")).or(elem.design_option_id),
        workset_id: elem.workset_id,
        ..LinkInstanceRecord::default()
    };
    if let Some(children) = root
        .field("m_childInstanceIds")
        .and_then(FieldValue::as_array)
    {
        rec.child_instance_ids = children
            .iter()
            .filter_map(|v| nonzero_elem_id(Some(v)))
            .collect();
    }
    if let Some(info) = extract_instance_info(graph, 0) {
        rec.symbol_id = nonzero_elem_id(info.get("m_symbolId"));
        if let Some(trf) = info.get("m_Trf").and_then(FieldValue::as_obj) {
            let (xf, invalid) = extract_trf_transform(trf);
            rec.transform_mm = xf;
            rec.transform_invalid = invalid;
            if invalid {
                placement.transform_errors.push((
                    elem.id,
                    "RvtLinkInstance InstanceInfo.m_Trf is singular or non-finite".to_owned(),
                ));
            }
        }
    }
    placement.link_instances.insert(elem.id, rec);
}

pub(crate) fn handle_level(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = non_empty_str(root.field("m_text")).or_else(|| elem.name.clone());
    let is_building_story = root
        .field("m_isBuildingStory")
        .and_then(FieldValue::as_bool);
    let unplaced_owner_id = nonzero_elem_id(root.field("m_unplacedOwnerId"));
    let room_computation_offset_ft = root
        .field("m_roomComputationElevationOffset")
        .and_then(FieldValue::as_f64)
        .filter(|v| v.is_finite());
    let elevation_ft = graph
        .follow_field(0, "m_pSurface")
        .and_then(|(_, surf)| {
            surf.field("m_origin")
                .or_else(|| surf.field("m_plane").and_then(|p| p.get("m_origin")))
                .and_then(FieldValue::as_point3_ft)
                .map(|pt| pt[2])
        })
        .or_else(|| {
            root.field("m_plane")
                .and_then(|p| p.get("m_origin"))
                .and_then(FieldValue::as_point3_ft)
                .map(|pt| pt[2])
        })
        .or_else(|| {
            first_obj_of(graph, "Plane")
                .and_then(|(_, pl)| pl.field("m_origin"))
                .and_then(FieldValue::as_point3_ft)
                .map(|pt| pt[2])
        })
        .filter(|v| v.is_finite());

    // Only standalone project Levels (`m_unplacedOwnerId` unset) are document
    // levels; copies owned by group types or containers are stored as aliases
    // so group references resolve back to the matching standalone storey.
    if unplaced_owner_id.is_none() {
        model.levels.insert(
            elem.id,
            LevelEntry {
                name: name.clone(),
                elevation_ft,
            },
        );
        placement.levels.insert(
            elem.id,
            LevelRecord {
                id: elem.id,
                name,
                elevation_ft,
                is_building_story,
                room_computation_offset_ft,
            },
        );
    } else {
        placement
            .level_aliases
            .insert(elem.id, LevelAliasRecord { name, elevation_ft });
    }
}

pub(crate) fn handle_sketch_plane(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let mut rec = SketchPlaneRecord {
        ..SketchPlaneRecord::default()
    };
    if let Some((_, gop)) = first_obj_of(graph, "GeomOnPlaneRef") {
        rec.face_host_elem_id = gop
            .field("m_geomRef")
            .and_then(|r| r.get("m_elemId"))
            .and_then(|v| nonzero_elem_id(Some(v)));
    }
    if let Some((_, odp)) = first_obj_of(graph, "OnDatumPlaneRef") {
        rec.datum_plane_id = nonzero_elem_id(odp.field("m_datumPlaneId"));
    }
    if rec.face_host_elem_id.is_some() || rec.datum_plane_id.is_some() {
        placement.sketch_planes.insert(elem.id, rec);
    }
}

pub(crate) fn handle_active_geo_tracker(
    _elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    placement.active_geo_count += 1;
    placement.active_geo = Some(ActiveGeoTracker {
        active_location_id: nonzero_elem_id(root.field("m_activeGeoLocationId")),
    });
}

pub(crate) fn handle_geo_location(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut rec = GeoLocationRecord {
        name: non_empty_str(root.field("m_name")),
        ..GeoLocationRecord::default()
    };
    if let Some(info) = extract_instance_info(graph, 0) {
        rec.site_id = nonzero_elem_id(info.get("m_symbolId"));
        if let Some(trf) = info.get("m_Trf").and_then(FieldValue::as_obj) {
            if let Some((rows, origin)) = extract_trf_rows(trf) {
                rec.shared_to_internal_rows = Some(rows);
                rec.shared_to_internal_origin_ft = Some(origin);
            }
        }
    }
    placement.geo_locations.insert(elem.id, rec);
}

pub(crate) fn handle_geo_site(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    placement.geo_sites.insert(
        elem.id,
        GeoSiteRecord {
            latitude_rad: root
                .field("m_dLatitude")
                .and_then(FieldValue::as_f64)
                .filter(|v| v.is_finite()),
            longitude_rad: root
                .field("m_dLongitude")
                .and_then(FieldValue::as_f64)
                .filter(|v| v.is_finite()),
            elevation_ft: root
                .field("m_dElevation")
                .and_then(FieldValue::as_f64)
                .filter(|v| v.is_finite()),
            time_zone: root
                .field("m_dTimeZone")
                .and_then(FieldValue::as_f64)
                .filter(|v| v.is_finite()),
            place_name: non_empty_str(root.field("m_placeName")),
            geo_coordinate_system: non_empty_str(root.field("m_geoCoordinateSystem")),
        },
    );
}

pub(crate) fn handle_base_point(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let pos_ft = first_obj_of(graph, "GPoint")
        .and_then(|(_, gp)| gp.field("m_coord"))
        .and_then(FieldValue::as_point3_ft)
        .filter(|pt| pt.iter().all(|c| c.is_finite()))
        .or_else(|| {
            root.field("m_transformedPosition")
                .and_then(FieldValue::as_point3_ft)
                .filter(|pt| pt.iter().all(|c| c.is_finite()))
        });
    placement.base_points.insert(
        elem.id,
        BasePointRecord {
            location_type: root.field("m_locationType").and_then(FieldValue::as_i64),
            clipped_to_shared: root
                .field("m_isClippedToShared")
                .and_then(FieldValue::as_bool),
            position_ft: pos_ft,
        },
    );
}

pub(crate) fn handle_true_north(
    _elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    if let Some(angle) = root
        .field("m_angle")
        .and_then(FieldValue::as_f64)
        .filter(|v| v.is_finite())
    {
        placement.true_north_angle_rad = Some(angle);
    }
}

pub(crate) fn handle_all_project_phases(
    _elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    // Skip embedded/family-local phase lists (`m_famId` set).
    if nonzero_elem_id(root.field("m_famId")).is_some() {
        return;
    }
    let Some(ids) = root.field("m_phaseIds").and_then(FieldValue::as_array) else {
        return;
    };
    let order: Vec<u64> = ids
        .iter()
        .filter_map(|v| positive_elem_id(Some(v)))
        .collect();
    if !order.is_empty() {
        placement.project_phase_order = order;
    }
}

pub(crate) fn handle_phase(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name =
        non_empty_str(root.field("m_name")).or_else(|| non_empty_str(root.field("m_strName")));
    model
        .phases
        .insert(elem.id, PhaseEntry { name: name.clone() });
    placement.phases.insert(elem.id, PhaseRecord { name });
}

pub(crate) fn handle_room_phase(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    if let Some(root) = graph.root() {
        if let Some(pid) = positive_elem_id(root.field("m_phaseId")) {
            placement.room_phases.insert(elem.id, pid);
        }
    }
}

pub(crate) fn handle_design_option_set(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let option_ids = root
        .field("m_sDesignOptions")
        .and_then(FieldValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| nonzero_elem_id(Some(v)))
                .collect()
        })
        .unwrap_or_default();
    placement.design_option_sets.insert(
        elem.id,
        DesignOptionSetRecord {
            id: elem.id,
            name: non_empty_str(root.field("m_strName")),
            option_ids,
            main_option_id: nonzero_elem_id(root.field("m_mainDesignOption")),
        },
    );
}

pub(crate) fn handle_design_option(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
    placement: &mut PlacementData,
) {
    let Some(_root) = graph.root() else {
        return;
    };
    model.design_options.insert(elem.id);
    placement.design_options.insert(elem.id);
}

pub(crate) fn handle_element_group(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let type_id = first_obj_of(graph, "GroupAssocMembership")
        .and_then(|(_, gm)| nonzero_elem_id(gm.field("m_groupId")));
    placement.groups.insert(
        elem.id,
        GroupRecord {
            type_id,
            members: extract_elem_id_pair_set(graph),
            excluded_indices: extract_i64_set(root, "m_excludedIndices"),
            deleted_indices: extract_i64_set(root, "m_deletedIndices"),
            removed_indices: extract_i64_set(root, "m_removedIndices"),
            attached_parent_id: nonzero_elem_id(root.field("m_attachedParentId")),
            is_detail_presentation: root
                .field("m_isDetailPresentationType")
                .and_then(FieldValue::as_bool)
                .unwrap_or(false),
            level_id: nonzero_elem_id(root.field("m_assocLevelId")).or(elem.level_id),
            created_phase_id: positive_elem_id(root.field("m_createdPhaseId"))
                .or(elem.created_phase_id),
            demolished_phase_id: positive_elem_id(root.field("m_demolishedPhaseId"))
                .or(elem.demolished_phase_id),
            design_option_id: nonzero_elem_id(root.field("m_designOptionId"))
                .or(elem.design_option_id),
            workset_id: elem.workset_id,
        },
    );
}

pub(crate) fn handle_element_group_type(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let is_model_group = first_obj_of(graph, "ModelGroupPlacementHelper").is_some();
    let is_detail_group = first_obj_of(graph, "ViewSpecificGroupPlacementHelper").is_some();
    placement.group_types.insert(
        elem.id,
        GroupTypeRecord {
            name: symbol_info_name(graph, 0),
            is_model_group,
            is_detail_group,
            attached_parent_id: nonzero_elem_id(root.field("m_attachedParentId")),
        },
    );
}

pub(crate) fn handle_assembly_instance(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let member_ids: Vec<u64> = extract_elem_id_pair_set(graph)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let transform_mm = root
        .field("m_trf")
        .and_then(FieldValue::as_obj)
        .and_then(|trf| extract_trf_transform(trf).0);
    placement.assemblies.insert(
        elem.id,
        AssemblyRecord {
            naming_category_id: root
                .field("m_namingCategoryId")
                .and_then(FieldValue::as_elem_id)
                .filter(|&v| v != -1),
            member_ids,
            transform_mm,
            level_id: nonzero_elem_id(root.field("m_assocLevelId")).or(elem.level_id),
            created_phase_id: positive_elem_id(root.field("m_createdPhaseId"))
                .or(elem.created_phase_id),
            demolished_phase_id: positive_elem_id(root.field("m_demolishedPhaseId"))
                .or(elem.demolished_phase_id),
            design_option_id: nonzero_elem_id(root.field("m_designOptionId"))
                .or(elem.design_option_id),
            workset_id: elem.workset_id,
        },
    );
}

pub(crate) fn handle_assembly_type(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    if graph.root().is_none() {
        return;
    }
    placement.assembly_types.insert(
        elem.id,
        AssemblyTypeRecord {
            name: symbol_info_name(graph, 0),
        },
    );
}

pub(crate) fn handle_assembly_tracker(
    _elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let Some(entries) = root
        .field("m_mapTypeInsts")
        .and_then(FieldValue::map_entries)
    else {
        return;
    };
    for (first, second) in entries {
        let Some(type_id) = nonzero_elem_id(Some(first)) else {
            continue;
        };
        let Some(insts) = second.get("m_elementIds").and_then(FieldValue::as_array) else {
            continue;
        };
        for inst_val in insts {
            if let Some(inst_id) = nonzero_elem_id(Some(inst_val)) {
                placement.assembly_type_of_instance.insert(inst_id, type_id);
            }
        }
    }
}

pub(crate) fn handle_joist_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut member_beam_ids = Vec::new();
    let mut lowest_end_ft: Option<f64> = None;
    if let Some(beams) = root.field("m_heldBeams").and_then(FieldValue::as_array) {
        for beam in beams {
            let Some(obj) = beam.as_obj() else {
                continue;
            };
            if obj.get("m_beamDeleted").and_then(FieldValue::as_bool) == Some(true) {
                continue;
            }
            if let Some(bid) = nonzero_elem_id(obj.get("m_existingBeamId")) {
                member_beam_ids.push(bid);
            }
            if let Some(ends) = obj.array_field("m_ends") {
                for end in ends {
                    if let Some(pt) = end.as_point3_ft() {
                        if pt[2].is_finite() {
                            lowest_end_ft = Some(match lowest_end_ft {
                                Some(cur) => cur.min(pt[2]),
                                None => pt[2],
                            });
                        }
                    }
                }
            }
        }
    }
    placement.joist_systems.insert(
        elem.id,
        JoistSystemRecord {
            type_id: nonzero_elem_id(root.field("m_symbolId")),
            member_beam_ids,
            lowest_end_ft,
            level_id: nonzero_elem_id(root.field("m_assocLevelId")).or(elem.level_id),
            created_phase_id: positive_elem_id(root.field("m_createdPhaseId"))
                .or(elem.created_phase_id),
            demolished_phase_id: positive_elem_id(root.field("m_demolishedPhaseId"))
                .or(elem.demolished_phase_id),
            design_option_id: nonzero_elem_id(root.field("m_designOptionId"))
                .or(elem.design_option_id),
            workset_id: elem.workset_id,
        },
    );
}

pub(crate) fn handle_joist_system_attr(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    if let Some(name) = symbol_info_name(graph, 0) {
        placement.joist_system_types.insert(elem.id, name);
    }
}

pub(crate) fn handle_truss(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let member_ids = root
        .field("m_heldElems")
        .and_then(FieldValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|v| v.get("m_elemDeleted").and_then(FieldValue::as_bool) != Some(true))
                .filter_map(|v| v.get("m_elemId"))
                .filter_map(|v| nonzero_elem_id(Some(v)))
                .collect()
        })
        .unwrap_or_default();
    let keeper_instance_id = first_obj_of(graph, "FamilyInstanceKeeper")
        .and_then(|(_, obj)| nonzero_elem_id(obj.field("m_famInstId")));
    let ref_level_id = first_obj_of(graph, "TrussCurveDriver")
        .and_then(|(_, obj)| nonzero_elem_id(obj.field("m_refLevelId")));
    placement.trusses.insert(
        elem.id,
        TrussRecord {
            keeper_instance_id,
            member_ids,
            ref_level_id,
            created_phase_id: positive_elem_id(root.field("m_createdPhaseId"))
                .or(elem.created_phase_id),
            demolished_phase_id: positive_elem_id(root.field("m_demolishedPhaseId"))
                .or(elem.demolished_phase_id),
            design_option_id: nonzero_elem_id(root.field("m_designOptionId"))
                .or(elem.design_option_id),
            workset_id: elem.workset_id,
        },
    );
}

pub(crate) fn handle_array(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let origin_member_ids = root
        .field("m_origIds")
        .and_then(FieldValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| nonzero_elem_id(Some(v)))
                .collect()
        })
        .unwrap_or_default();
    let mut copy_member_ids = Vec::new();
    if let Some(copies) = root.field("m_copyIdArrs").and_then(FieldValue::as_array) {
        for group in copies {
            if let Some(arr) = group.as_array() {
                for id_val in arr {
                    if let Some(id) = nonzero_elem_id(Some(id_val)) {
                        copy_member_ids.push(id);
                    }
                }
            } else if let Some(id) = nonzero_elem_id(Some(group)) {
                copy_member_ids.push(id);
            }
        }
    }
    placement.arrays.insert(
        elem.id,
        ArrayRecord {
            origin_member_ids,
            copy_member_ids,
        },
    );
}

pub(crate) fn handle_part_maker(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    if graph.root().is_none() {
        return;
    }
    placement.part_makers.insert(elem.id);
}

pub(crate) fn handle_part(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    if graph.root().is_none() {
        return;
    }
    placement.parts.insert(elem.id);
}

pub(crate) fn handle_point_element(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    placement: &mut PlacementData,
) {
    if first_obj_of(graph, "AdaptivePointElementData").is_some() {
        placement.adaptive_points.insert(elem.id);
    }
}
