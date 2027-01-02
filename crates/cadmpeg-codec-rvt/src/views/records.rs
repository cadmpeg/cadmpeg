// SPDX-License-Identifier: Apache-2.0
//! Dispatch handlers extracting Revit view, sheet, viewport, schedule, datum,
//! linework, annotation, and import/media records into [`super::ViewsData`].

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::covers_full_turn;

use super::{ViewClassHandler, ViewsData};

use super::helpers::{
    bounded_space_from_obj, bytes_field, curve_from_geom_obj, extract_rtf, find_param_elem_id,
    find_param_int, nonempty_text, obj_pos_id, positive_elem_id, symbol_info_name, vec3,
    MAX_RTF_BYTES,
};
use super::schedules;
use super::types::{
    AnnotationCrop, CurveElemKind, CurveLineRecord, DecalTypeRecord, DimKind, DimSegment,
    DimensionRecord, FontRecord, GridGeometry, GridRecord, ImageHolderRecord, ImageSymbolRecord,
    ImportRecord, ImportSymbolRecord, LeaderRecord, ModelTextRecord, ModelTextStyle,
    PointCloudTypeRecord, RevisionRecord, SheetMeta, TagRecord, TextNoteRecord, TextStyleRecord,
    ViewKind, ViewPlane, ViewRange, ViewRecord, ViewerRecord, ViewportRecord, ViewportStyle,
};

// Built-in parameter IDs for views.
const PARAM_VIEW_PHASE: i64 = -1_012_102;
const PARAM_VIEW_PHASE_FILTER: i64 = -1_012_103;
const PARAM_VIEW_DETAIL_LEVEL: i64 = -1_011_002;
const PARAM_VIEW_DISCIPLINE: i64 = -1_005_163;

const AXIS_TOLERANCE: f64 = 1.0e-6;
const SHORTEST_GRID_FEET: f64 = 1.0e-3;

/// Registered element classes handled by the `views` module.
pub(super) static ENTRIES: &[(&str, ViewClassHandler)] = &[
    ("DBViewPlan", handle_view),
    ("DBView3d", handle_view),
    ("DBViewSection", handle_view),
    ("DBViewDrafting", handle_view),
    ("DBViewAnonDrafting", handle_view),
    ("DBViewLegend", handle_view),
    ("DBViewRendering", handle_view),
    ("DBView3dEnergyAnalysis", handle_view),
    ("DBViewCost", handle_view),
    ("DBViewEnergyAnalysisReport", handle_view),
    ("DBViewHVACLoadsReport", handle_view),
    ("DBViewSystemsAnalysisReport", handle_view),
    ("DBViewGraphSchedColumn", handle_view),
    ("DBViewSchedule", handle_schedule),
    ("PanelScheduleView", handle_view),
    ("Viewer", handle_viewer),
    ("Viewer3d", handle_viewer),
    ("Section", handle_viewer),
    ("InteriorElev", handle_viewer_helper),
    ("InteriorElevArrow", handle_viewer),
    ("ModelClipBox", handle_model_clip_box),
    ("ExtentElem", handle_extent),
    ("DBDrawing", handle_db_drawing),
    ("Viewport", handle_viewport),
    ("ViewportAttributes", handle_viewport_style),
    ("ProjectRevision", handle_revision),
    ("AllProjectRevisions", handle_all_revisions),
    ("GuideGrid", handle_guide_grid),
    ("ScheduleInstance", handle_schedule_instance),
    ("PanelScheduleSheetInstance", handle_schedule_instance),
    ("Grid", handle_grid),
    ("GridChain", handle_grid_chain),
    ("VolumeOfInterest", handle_scope_box),
    ("CurveElem", handle_curve_elem),
    ("FilledRegion", handle_filled_region),
    ("FilledRegionAttributes", handle_filled_region_style),
    ("RevisionCloud", handle_revision_cloud),
    ("Matchline", handle_matchline),
    ("LegendComponent", handle_legend_component),
    ("ColorFillLegend", handle_legend_component),
    ("LinearDimString", handle_dimension),
    ("AngularDim", handle_dimension),
    ("RadialDim", handle_dimension),
    ("ArcLengthDim", handle_dimension),
    ("SpotElevation", handle_dimension),
    ("IndependentTag", handle_tag),
    ("RoomTag", handle_tag),
    ("KeynoteTag", handle_tag),
    ("BeamSystemTag", handle_tag),
    ("ElectricalCircuitTag", handle_tag),
    ("TagNote", handle_tag),
    ("TextNote", handle_text_note),
    ("TextNoteAttributes", handle_text_style),
    ("TagNoteAttributes", handle_text_style),
    ("Text3dElem", handle_model_text),
    ("Text3dAttrSymbol", handle_model_text_style),
    ("FontElem", handle_font),
    ("DimensionStyle", handle_dim_style),
    ("SpotElevationStyle", handle_dim_style),
    ("ImportInstance", handle_import_instance),
    ("ImportSymbol", handle_import_symbol),
    ("MasterImportSymbol", handle_import_symbol),
    ("SlaveImportSymbol", handle_import_symbol),
    ("ImageInstance", handle_image_instance),
    ("ImageSymbol", handle_image_symbol),
    ("ImageHolder", handle_image_holder),
    ("PointCloudInstance", handle_point_cloud),
    ("PointCloudType", handle_point_cloud_type),
    ("DecalElement", handle_decal),
    ("DecalType", handle_decal_type),
];

fn handle_viewer_helper(elem: &ElementSummary, _graph: &ObjectGraph, views: &mut ViewsData) {
    *views
        .non_emitted_view_helpers
        .entry(elem.class_name.clone())
        .or_insert(0) += 1;
}

fn handle_view(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let sheet_number = nonempty_text(rf, "m_sheetNumber");
    let kind = match elem.class_name.as_str() {
        "DBViewPlan" => ViewKind::Plan,
        "DBView3d" | "DBView3dEnergyAnalysis" => ViewKind::ThreeD,
        "DBViewSection" => ViewKind::Section,
        "DBViewDrafting" | "DBViewAnonDrafting" if sheet_number.is_some() => ViewKind::Sheet,
        "DBViewDrafting" | "DBViewAnonDrafting" => ViewKind::Drafting,
        "DBViewLegend" => ViewKind::Legend,
        "DBViewSchedule" | "PanelScheduleView" => ViewKind::Schedule,
        "DBViewEnergyAnalysisReport"
        | "DBViewHVACLoadsReport"
        | "DBViewSystemsAnalysisReport"
        | "DBViewCost" => ViewKind::Report,
        _ => ViewKind::Other,
    };
    let plane = (|| {
        Some(ViewPlane {
            origin_ft: rf.get("m_origin").and_then(vec3)?,
            horz_dir: rf.get("m_horzDir").and_then(vec3)?,
            vert_dir: rf.get("m_vertDir").and_then(vec3)?,
            view_dir: rf.get("m_viewDir").and_then(vec3)?,
        })
    })();
    let view_range = (|| {
        Some(ViewRange {
            bottom: rf.f64_field("m_bottomClipElev")?,
            cut_plane: rf.f64_field("m_cutPlaneElev")?,
            view_depth: rf.f64_field("m_levelBelowElev")?,
            top: rf.f64_field("m_topClipElev")?,
        })
    })();
    let mut hidden_element_ids: Vec<u64> = rf
        .array_field("m_explicitlyHiddenElements")
        .map(|arr| arr.iter().filter_map(positive_elem_id).collect())
        .unwrap_or_default();
    if let Some((_, hs)) = graph.objects_of_class("HiddenElementsViewSettings").next() {
        if let Some(arr) = hs.fields.array_field("m_hiddenElements") {
            for item in arr {
                if let Some(id) = positive_elem_id(item) {
                    if !hidden_element_ids.contains(&id) {
                        hidden_element_ids.push(id);
                    }
                }
            }
        }
    }
    let excluded_category_ids: Vec<i64> = graph
        .objects_of_class("IckyExcludedCategoriesSetPtrWrapper")
        .next()
        .and_then(|(_, obj)| obj.fields.array_field("m_categoryIds"))
        .map(|arr| arr.iter().filter_map(FieldValue::as_elem_id).collect())
        .unwrap_or_default();
    let sheet = sheet_number.map(|number| {
        let revision_ids = rf
            .array_field("m_explicitlyPresentRevisionIds")
            .map(|arr| arr.iter().filter_map(positive_elem_id).collect())
            .unwrap_or_default();
        SheetMeta {
            number,
            date: nonempty_text(rf, "m_date"),
            drawn_by: nonempty_text(rf, "m_drawnBy"),
            checked_by: nonempty_text(rf, "m_checkedBy"),
            designed_by: nonempty_text(rf, "m_designedBy"),
            approved_by: nonempty_text(rf, "m_approvedBy"),
            issue_date: nonempty_text(rf, "m_issueDate"),
            scheduled: rf.bool_field("m_bScheduled"),
            guide_grid_id: obj_pos_id(rf, "m_guideGridId"),
            revision_ids,
        }
    });

    views.views.insert(
        elem.id,
        ViewRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            class_name: elem.class_name.clone(),
            kind,
            name: nonempty_text(rf, "m_viewName").unwrap_or_default(),
            description: nonempty_text(rf, "m_viewDescription"),
            scale: rf
                .f64_field("m_scale")
                .filter(|s| s.is_finite() && *s > 0.0),
            plane,
            viewer_id: obj_pos_id(rf, "m_viewerId"),
            template_id: obj_pos_id(rf, "m_viewTemplateId"),
            is_template: rf.bool_field("m_isTemplate"),
            assoc_level_id: obj_pos_id(rf, "m_assocLevelId"),
            gen_elem_id: obj_pos_id(rf, "m_genElemId"),
            view_range,
            detail_level: find_param_int(graph, PARAM_VIEW_DETAIL_LEVEL),
            discipline: find_param_int(graph, PARAM_VIEW_DISCIPLINE),
            display_mode: rf.i64_field("m_modelDisplayMode"),
            phase_id: find_param_elem_id(graph, PARAM_VIEW_PHASE),
            phase_filter_id: find_param_elem_id(graph, PARAM_VIEW_PHASE_FILTER),
            parts_visibility: rf.i64_field("m_partsVisibility"),
            hidden_element_ids,
            excluded_category_ids,
            use_true_north: rf.bool_field("m_bUseTrueNorth"),
            sheet,
        },
    );
}

fn handle_schedule(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    handle_view(elem, graph, views);
    if let Some(sched) = schedules::parse_schedule(graph) {
        views.schedules.insert(elem.id, sched);
    }
}

fn handle_viewer(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let bounded_space = rf
        .get("m_boundedSpace")
        .and_then(FieldValue::as_obj)
        .and_then(bounded_space_from_obj);
    let crop_on = rf
        .bool_field("m_bIsCropOn")
        .or_else(|| {
            let v = rf.get("m_viewerFlags")?;
            v.as_u64()
                .map(|fl| fl & 1 != 0)
                .or_else(|| v.as_i64().map(|fl| fl & 1 != 0))
        })
        .unwrap_or(false);
    let annotation_crop_active = rf.bool_field("m_bAnnotationCropActive").unwrap_or(false);
    let annotation_crop = graph
        .objects_of_class("AnnotationCropOffsets")
        .next()
        .and_then(|(_, obj)| obj.fields.array_field("m_leftRightTopBottomOffsets"))
        .and_then(|arr| {
            if arr.len() != 4 {
                return None;
            }
            Some(AnnotationCrop {
                left: arr[0].as_f64()?,
                right: arr[1].as_f64()?,
                top: arr[2].as_f64()?,
                bottom: arr[3].as_f64()?,
            })
        });
    views.viewers.insert(
        elem.id,
        ViewerRecord {
            parent_view_id: obj_pos_id(rf, "m_parentDBViewId"),
            model_clip_box_id: obj_pos_id(rf, "m_modelClipBoxId"),
            bounded_space,
            crop_on,
            annotation_crop_active,
            annotation_crop,
            reflected: rf.bool_field("m_bReflected"),
            target_pos_ft: rf.get("m_targetPos").and_then(vec3),
            proj_method: rf.i64_field("m_projMethodType"),
            proj_dist_ft: rf.f64_field("m_projDist").filter(|d| d.is_finite()),
        },
    );
}

fn handle_model_clip_box(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    if let Some(bs) = root
        .fields
        .get("m_boundedSpace")
        .and_then(FieldValue::as_obj)
        .and_then(bounded_space_from_obj)
    {
        views.model_clip_boxes.insert(elem.id, bs);
    }
}

fn handle_extent(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.extent_elems.insert(elem.id);
}

fn handle_db_drawing(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let vp_ids = root
        .fields
        .array_field("m_viewports")
        .map(|arr| arr.iter().filter_map(positive_elem_id).collect())
        .unwrap_or_default();
    views.db_drawings.insert(elem.id, vp_ids);
}

fn handle_viewport(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    views.viewports.insert(
        elem.id,
        ViewportRecord {
            id: elem.id,
            sheet_id: obj_pos_id(rf, "m_ownerDBViewId"),
            view_id: obj_pos_id(rf, "m_dbViewId"),
            attr_id: obj_pos_id(rf, "m_attrId"),
            detail_number: nonempty_text(rf, "m_detailNumber"),
            offset_ft: rf.get("m_offset").and_then(vec3),
            scale: rf
                .f64_field("m_scale")
                .filter(|s| s.is_finite() && *s > 0.0),
            orientation: rf.i64_field("m_viewportOrientation"),
        },
    );
}

fn handle_viewport_style(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    views.viewport_styles.insert(
        elem.id,
        ViewportStyle {
            show_label: rf.i64_field("m_showLabel"),
            show_extension_line: rf.bool_field("m_showExtensionLine"),
        },
    );
}

fn handle_revision(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    views.revisions.insert(
        elem.id,
        RevisionRecord {
            number: nonempty_text(rf, "m_numberStr"),
        },
    );
}

fn handle_all_revisions(_elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if let Some(root) = graph.root() {
        if let Some(arr) = root.fields.array_field("m_revisionIds") {
            views.revision_sequence = arr.iter().filter_map(positive_elem_id).collect();
        }
    }
}

fn handle_guide_grid(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.guide_grids.insert(elem.id);
}

fn handle_schedule_instance(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.schedule_instances.insert(elem.id);
}

fn handle_grid(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let name = nonempty_text(rf, "m_text").unwrap_or_default();
    let geometry = parse_grid_line(graph).or_else(|| parse_grid_arc(graph));
    views.grids.insert(
        elem.id,
        GridRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            name,
            geometry,
        },
    );
}

fn parse_grid_line(graph: &ObjectGraph) -> Option<GridGeometry> {
    let (_, plane) = graph.objects_of_class("Plane").next()?;
    let pf = &plane.fields;
    let origin = pf.get("m_origin").and_then(vec3)?;
    let x_vec = pf.get("m_xVec").and_then(vec3)?;
    let y_vec = pf.get("m_yVec").and_then(vec3)?;
    let corners = pf.get("m_Envelope")?.get("m_corners")?.as_array()?;
    if corners.len() != 2 {
        return None;
    }
    let c0 = super::helpers::vec2(&corners[0])?;
    let c1 = super::helpers::vec2(&corners[1])?;
    let axes = [x_vec, y_vec];
    let is_unit = |x, y| Vector3::new(x, y, 0.0).is_unit_within(AXIS_TOLERANCE);
    let level_idx = axes
        .iter()
        .position(|a| a[2].abs() <= AXIS_TOLERANCE && is_unit(a[0], a[1]))?;
    let up_idx = 1 - level_idx;
    if libm::hypot(axes[up_idx][0], axes[up_idx][1]) > AXIS_TOLERANCE
        || !is_unit(axes[up_idx][2], 0.0)
    {
        return None;
    }
    if (c1[level_idx] - c0[level_idx]).abs() < SHORTEST_GRID_FEET {
        return None;
    }
    let start_ft = [
        origin[0] + c0[level_idx] * axes[level_idx][0],
        origin[1] + c0[level_idx] * axes[level_idx][1],
    ];
    let end_ft = [
        origin[0] + c1[level_idx] * axes[level_idx][0],
        origin[1] + c1[level_idx] * axes[level_idx][1],
    ];
    let z0 = origin[2] + c0[up_idx] * axes[up_idx][2];
    let z1 = origin[2] + c1[up_idx] * axes[up_idx][2];
    let reach_z_ft = if z0 <= z1 { [z0, z1] } else { [z1, z0] };
    Some(GridGeometry::Line {
        start_ft,
        end_ft,
        reach_z_ft,
    })
}

fn parse_grid_arc(graph: &ObjectGraph) -> Option<GridGeometry> {
    let (_, cyl) = graph.objects_of_class("CylSurf").next()?;
    let cf = &cyl.fields;
    let center = cf.get("m_center").and_then(vec3)?;
    let radius_ft = cf.f64_field("m_radius")?;
    let x_vec = cf.get("m_xVec").and_then(vec3)?;
    let y_vec = cf.get("m_yVec").and_then(vec3)?;
    let z_vec = cf.get("m_zVec").and_then(vec3)?;
    let corners = cf.get("m_Envelope")?.get("m_corners")?.as_array()?;
    if corners.len() != 2 {
        return None;
    }
    let low = super::helpers::vec2(&corners[0])?;
    let high = super::helpers::vec2(&corners[1])?;
    let is_level = |a: [f64; 3]| {
        a[2].abs() <= AXIS_TOLERANCE && Vector3::new(a[0], a[1], 0.0).is_unit_within(AXIS_TOLERANCE)
    };
    let sweep = high[0] - low[0];
    if !is_level(x_vec)
        || !is_level(y_vec)
        || (x_vec[0] * y_vec[0] + x_vec[1] * y_vec[1]).abs() > AXIS_TOLERANCE
        || libm::hypot(z_vec[0], z_vec[1]) > AXIS_TOLERANCE
        || z_vec[2] < 0.0
        || !Vector3::new(0.0, 0.0, z_vec[2]).is_unit_within(AXIS_TOLERANCE)
        || sweep <= 0.0
        || covers_full_turn(sweep, 0.0)
        || !radius_ft.is_finite()
        || radius_ft * sweep < SHORTEST_GRID_FEET
    {
        return None;
    }
    let pt_at = |angle: f64| {
        let s = libm::sin(angle);
        let c = libm::cos(angle);
        [
            center[0] + radius_ft * (c * x_vec[0] + s * y_vec[0]),
            center[1] + radius_ft * (c * x_vec[1] + s * y_vec[1]),
        ]
    };
    let z0 = center[2] + low[1];
    let z1 = center[2] + high[1];
    Some(GridGeometry::Arc {
        center_ft: [center[0], center[1]],
        radius_ft,
        start_ft: pt_at(low[0]),
        middle_ft: pt_at(0.5 * (low[0] + high[0])),
        end_ft: pt_at(high[0]),
        anticlockwise: x_vec[0] * y_vec[1] > x_vec[1] * y_vec[0],
        reach_z_ft: if z0 <= z1 { [z0, z1] } else { [z1, z0] },
    })
}

fn handle_grid_chain(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.grid_chains.insert(elem.id);
}

fn handle_scope_box(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.scope_boxes.insert(elem.id);
}

fn handle_curve_elem(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let has_user_data = rf
        .get("m_data")
        .and_then(|d| d.get("m_oUserData"))
        .and_then(FieldValue::as_ptr)
        .is_some_and(|p| !p.is_null());
    let kind = if rf.bool_field("m_detail") == Some(true) {
        CurveElemKind::DetailLine
    } else if rf.bool_field("m_isAreaMeasurementScheme") == Some(true)
        || rf.bool_field("m_areaSeparation") == Some(true)
    {
        CurveElemKind::AreaBoundary
    } else if rf.bool_field("m_bMEPSpaceSeparation") == Some(true) {
        CurveElemKind::SpaceSeparation
    } else if graph
        .objects_of_class("RoomBoundaryCurveData")
        .next()
        .is_some()
    {
        CurveElemKind::RoomSeparation
    } else if has_user_data {
        CurveElemKind::HostSketch
    } else {
        CurveElemKind::ModelLine
    };
    let curve = graph
        .objects_of_class("CurveElemDriver")
        .next()
        .and_then(|(didx, dobj)| {
            let ptr = dobj.fields.ptr_field("m_pCrv")?;
            let cidx = graph.follow(didx, ptr)?;
            curve_from_geom_obj(&graph.objects[cidx])
        });
    views.curves.insert(
        elem.id,
        CurveLineRecord {
            kind,
            owner_view_id: obj_pos_id(rf, "m_ownerDBViewId"),
            curve,
        },
    );
}

fn handle_filled_region(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.filled_regions.insert(elem.id);
}

fn handle_filled_region_style(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.filled_region_styles.insert(elem.id);
}

fn handle_revision_cloud(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.revision_clouds.insert(elem.id);
}

fn handle_matchline(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.matchlines.insert(elem.id);
}

fn handle_legend_component(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.legend_components.insert(elem.id);
}

fn handle_dimension(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let kind = match elem.class_name.as_str() {
        "AngularDim" => DimKind::Angular,
        "RadialDim" => DimKind::Radial,
        "ArcLengthDim" => DimKind::ArcLength,
        "SpotElevation" => {
            if graph
                .objects_of_class("SpotCoordinateState")
                .next()
                .is_some()
            {
                DimKind::SpotCoordinate
            } else if graph.objects_of_class("SpotSlopeState").next().is_some() {
                DimKind::SpotSlope
            } else {
                DimKind::SpotElevation
            }
        }
        _ => DimKind::Linear,
    };

    let mut segments = Vec::new();
    if let Some(arr) = rf.array_field("m_ArrSegInfo") {
        for seg_val in arr {
            let Some(seg) = seg_val.as_obj() else {
                continue;
            };
            let mut value = seg.f64_field("m_lockedValue").filter(|v| v.is_finite());
            let mut prefix = None;
            let mut suffix = None;
            let mut above = None;
            let mut below = None;
            let mut value_override = None;
            if let Some(vals) = seg.array_field("m_values") {
                if let Some(first) = vals.first().and_then(FieldValue::as_obj) {
                    if value.is_none() {
                        value = first
                            .f64_field("m_value")
                            .filter(|v| v.is_finite() && *v >= 0.0);
                    }
                    if let Some(ptr) = first.ptr_field("m_oTextFields") {
                        if let Some(tidx) = graph.follow(0, ptr) {
                            let tf = &graph.objects[tidx].fields;
                            prefix = nonempty_text(tf, "m_prefix");
                            suffix = nonempty_text(tf, "m_suffix");
                            above = nonempty_text(tf, "m_above");
                            below = nonempty_text(tf, "m_below");
                            value_override = nonempty_text(tf, "m_valueOverride");
                        }
                    }
                }
            }
            segments.push(DimSegment {
                value,
                prefix,
                suffix,
                above,
                below,
                value_override,
            });
        }
    }

    let mut ref_elem_ids = Vec::new();
    for obj in &graph.objects {
        if let Some(gref) = obj.fields.get("m_geomRef").and_then(FieldValue::as_obj) {
            if let Some(eid) = gref.get("m_elemId").and_then(positive_elem_id) {
                if !ref_elem_ids.contains(&eid) {
                    ref_elem_ids.push(eid);
                }
            }
        }
    }

    let origin_ft = rf
        .get("m_origin")
        .or_else(|| rf.get("m_oldOrigin"))
        .and_then(vec3);

    views.dimensions.insert(
        elem.id,
        DimensionRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            class_name: elem.class_name.clone(),
            kind,
            owner_view_id: obj_pos_id(rf, "m_ownerDBViewId"),
            style_id: obj_pos_id(rf, "m_styleSymbolId"),
            origin_ft,
            segments,
            ref_elem_ids,
            display_elevation: rf.f64_field("m_displayElevation").filter(|v| v.is_finite()),
        },
    );
}

fn handle_tag(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let mut tagged_elem_ids = Vec::new();
    if let Some(id) = rf
        .get("m_taggedRoomElemId")
        .or_else(|| rf.get("m_taggedElementId"))
        .and_then(|v| v.get("m_linkInstOrHostId").or(Some(v)))
        .and_then(positive_elem_id)
    {
        tagged_elem_ids.push(id);
    }
    if let Some(id) = rf.get("m_taggedLocalElemId").and_then(positive_elem_id) {
        if !tagged_elem_ids.contains(&id) {
            tagged_elem_ids.push(id);
        }
    }
    if let Some(arr) = rf.array_field("m_taggedReferences") {
        for r in arr {
            if let Some(id) = r
                .get("m_elemId")
                .or_else(|| r.get("m_linkInstOrHostId"))
                .and_then(positive_elem_id)
            {
                if !tagged_elem_ids.contains(&id) {
                    tagged_elem_ids.push(id);
                }
            }
        }
    }
    let (head_pos_ft, rotation_rad) =
        graph
            .objects_of_class("TagOrientationCell")
            .next()
            .map_or((None, None), |(_, obj)| {
                (
                    obj.fields.get("m_headLocation").and_then(vec3),
                    obj.fields
                        .f64_field("m_rotationAngle")
                        .filter(|v| v.is_finite()),
                )
            });
    let head_pos_ft = head_pos_ft.or_else(|| rf.get("m_orig").and_then(vec3));

    let text = nonempty_text(rf, "m_keynoteText")
        .or_else(|| extract_text_fragments(rf))
        .or_else(|| {
            graph
                .objects_of_class("RtfData")
                .next()
                .and_then(|(_, obj)| bytes_field(&obj.fields, "m_arrRtfStream", MAX_RTF_BYTES))
                .and_then(|bytes| extract_rtf(&bytes).0)
        });

    views.tags.insert(
        elem.id,
        TagRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            class_name: elem.class_name.clone(),
            owner_view_id: obj_pos_id(rf, "m_ownerDBViewId"),
            symbol_id: obj_pos_id(rf, "m_symbolId").or_else(|| obj_pos_id(rf, "m_attrId")),
            tagged_elem_ids,
            head_pos_ft,
            rotation_rad,
            text,
            has_leader: rf.bool_field("m_bLeader").unwrap_or(false),
        },
    );
}

fn extract_text_fragments(rf: &crate::value::ObjData) -> Option<String> {
    let arr = rf.array_field("m_arrTextFragments")?;
    let mut joined = String::new();
    for item in arr {
        if let Some(t) = item.as_obj().and_then(|o| o.str_field("m_text")) {
            joined.push_str(t);
        }
    }
    (!joined.trim().is_empty()).then_some(joined)
}

fn handle_text_note(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let frag_text = extract_text_fragments(rf);
    let (rtf_text, rtf_font, rtf_font_size_pt) = graph
        .objects_of_class("RtfData")
        .next()
        .and_then(|(_, obj)| bytes_field(&obj.fields, "m_arrRtfStream", MAX_RTF_BYTES))
        .map_or((None, None, None), |bytes| extract_rtf(&bytes));

    let mut leaders = Vec::new();
    if let Some(arr) = rf.array_field("m_leaders") {
        for item in arr {
            let lo = item.as_obj().or_else(|| {
                let ptr = item.as_ptr()?;
                let idx = graph.follow(0, ptr)?;
                Some(&graph.objects[idx].fields)
            });
            if lo.is_some() {
                leaders.push(LeaderRecord {});
            }
        }
    }

    views.text_notes.insert(
        elem.id,
        TextNoteRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            owner_view_id: obj_pos_id(rf, "m_ownerDBViewId"),
            attr_id: obj_pos_id(rf, "m_attrId"),
            text: frag_text.or(rtf_text),
            font_name: rtf_font,
            rtf_font_size_pt,
            origin_ft: rf.get("m_orig").and_then(vec3),
            base_vec: rf.get("m_baseVec").and_then(vec3),
            height_ft: rf
                .f64_field("m_height")
                .filter(|v| v.is_finite() && *v > 0.0),
            width_ft: rf
                .f64_field("m_trueWidth")
                .or_else(|| rf.f64_field("m_maxWidth"))
                .filter(|v| v.is_finite() && *v > 0.0),
            line_width_ft: rf
                .f64_field("m_lineWidth")
                .filter(|v| v.is_finite() && *v > 0.0),
            no_wrapping: rf.bool_field("m_bNoWrapping").unwrap_or(false),
            leaders,
        },
    );
}

fn handle_text_style(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let font_id = graph
        .objects_of_class("LineAndTextAttr")
        .next()
        .and_then(|(_, obj)| obj_pos_id(&obj.fields, "m_fontId"))
        .or_else(|| {
            graph
                .root()
                .and_then(|r| r.fields.get("m_lineAndTextAttr"))
                .and_then(FieldValue::as_obj)
                .and_then(|o| obj_pos_id(o, "m_fontId"))
        });
    views
        .text_note_styles
        .insert(elem.id, TextStyleRecord { font_id });
}

fn handle_model_text(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let outline = rf.get("m_textOutline").and_then(FieldValue::as_obj);
    let text = outline
        .and_then(|o| nonempty_text(o, "m_strText"))
        .or_else(|| nonempty_text(rf, "m_text"))
        .or_else(|| elem.name.clone())
        .map(|s| s.replace("\r\n", "\n").trim_end_matches('\n').to_owned())
        .filter(|s| !s.is_empty());
    let font_name = outline.and_then(|o| nonempty_text(o, "m_strFontName"));
    let height_ft = outline.and_then(|o| {
        o.f64_field("m_dHeight")
            .filter(|v| v.is_finite() && *v > 0.0)
    });
    let bold = outline
        .and_then(|o| o.bool_field("m_bBold"))
        .unwrap_or(false);
    let italic = outline
        .and_then(|o| o.bool_field("m_bItalic"))
        .unwrap_or(false);
    let old_orig = rf
        .get("m_oldPlaneTrf")
        .and_then(FieldValue::as_obj)
        .and_then(|trf| trf.get("m_or").and_then(vec3));
    let origin_ft = outline
        .and_then(|o| o.get("m_point").and_then(vec3))
        .or(old_orig);
    views.model_texts.insert(
        elem.id,
        ModelTextRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            attr_id: obj_pos_id(rf, "m_attrId"),
            host_id: obj_pos_id(rf, "m_hostId"),
            extrusion_height_ft: rf
                .f64_field("m_dExtrusionHeight")
                .filter(|v| v.is_finite() && *v >= 0.0),
            text,
            font_name,
            height_ft,
            bold,
            italic,
            origin_ft,
        },
    );
}

fn handle_model_text_style(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    views.model_text_styles.insert(
        elem.id,
        ModelTextStyle {
            font_id: obj_pos_id(rf, "m_fontId"),
        },
    );
}

fn handle_font(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let font_obj = graph
        .objects_of_class("Font")
        .next()
        .map(|(_, o)| &o.fields);
    let Some(ff) = font_obj else {
        return;
    };
    views.fonts.insert(
        elem.id,
        FontRecord {
            name: nonempty_text(ff, "m_name"),
            size_ft: ff.f64_field("m_size").filter(|v| v.is_finite() && *v > 0.0),
        },
    );
}

fn handle_dim_style(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.dim_styles.insert(elem.id);
}

fn handle_import_instance(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let inst_info = graph
        .objects_of_class("InstanceInfo")
        .next()
        .map(|(_, o)| &o.fields);
    let file_data = graph
        .objects_of_class("ImportFileData")
        .next()
        .map(|(_, o)| &o.fields);
    views.imports.insert(
        elem.id,
        ImportRecord {
            id: elem.id,
            doc: elem.doc.unwrap_or(crate::ids::DocKey::Main),
            symbol_id: inst_info
                .and_then(|ii| obj_pos_id(ii, "m_symbolId"))
                .or_else(|| obj_pos_id(rf, "m_symbolId"))
                .or_else(|| file_data.and_then(|fd| obj_pos_id(fd, "m_symbolId"))),
            path: file_data.and_then(|fd| nonempty_text(fd, "m_fullName")),
            file_name: file_data.and_then(|fd| nonempty_text(fd, "m_fileNameOnly")),
        },
    );
}

fn handle_import_symbol(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let file_data = graph
        .objects_of_class("ImportFileData")
        .next()
        .map(|(_, o)| &o.fields);
    let master_symbol_id = rf
        .field_in("SlaveImportSymbol", "m_masterSymbolId")
        .and_then(positive_elem_id)
        .or_else(|| obj_pos_id(rf, "m_masterSymbolId"));
    views.import_symbols.insert(
        elem.id,
        ImportSymbolRecord {
            name: symbol_info_name(graph).or_else(|| nonempty_text(rf, "m_name")),
            master_symbol_id,
            path: file_data.and_then(|fd| nonempty_text(fd, "m_fullName")),
            file_name: file_data.and_then(|fd| nonempty_text(fd, "m_fileNameOnly")),
        },
    );
}

fn handle_image_instance(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.images.insert(elem.id);
}

fn handle_image_symbol(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let embedded_bytes = graph
        .objects_of_class("ARasterImage")
        .next()
        .and_then(|(_, obj)| bytes_field(&obj.fields, "m_compressedImage", usize::MAX));
    let path = nonempty_text(rf, "m_path")
        .or_else(|| nonempty_text(rf, "m_externalPath"))
        .or_else(|| extract_ext_resource_display_path(graph));
    views.image_symbols.insert(
        elem.id,
        ImageSymbolRecord {
            id: elem.id,
            name: symbol_info_name(graph).or_else(|| nonempty_text(rf, "m_name")),
            page_number: rf.i64_field("m_pageNumber"),
            image_holder_id: obj_pos_id(rf, "m_idImageHolder"),
            path,
            embedded_bytes,
        },
    );
}

fn handle_image_holder(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    let raster = graph
        .objects_of_class("ARasterImage")
        .next()
        .map(|(_, o)| &o.fields);
    let embedded_bytes = raster.and_then(|r| bytes_field(r, "m_compressedImage", usize::MAX));
    views
        .image_holders
        .insert(elem.id, ImageHolderRecord { embedded_bytes });
}

fn extract_ext_resource_display_path(graph: &ObjectGraph) -> Option<String> {
    let (_, cell) = graph
        .objects_of_class("ExternalResourceReferenceCell")
        .next()?;
    let refs = cell.fields.get("m_externalResourceReferences")?;
    for (_, val) in refs.map_entries()? {
        if let Some(p) = val.as_obj().and_then(|o| nonempty_text(o, "m_displayPath")) {
            return Some(p);
        }
    }
    None
}

fn handle_point_cloud(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.point_clouds.insert(elem.id);
}

fn handle_point_cloud_type(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let path = rf
        .get("m_oPCInfo")
        .and_then(FieldValue::as_obj)
        .and_then(|o| nonempty_text(o, "m_fullName").or_else(|| nonempty_text(o, "m_path")));
    views.point_cloud_types.insert(
        elem.id,
        PointCloudTypeRecord {
            id: elem.id,
            name: symbol_info_name(graph),
            path,
        },
    );
}

fn handle_decal(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    if graph.root().is_none() {
        return;
    }
    views.decals.insert(elem.id);
}

fn handle_decal_type(elem: &ElementSummary, graph: &ObjectGraph, views: &mut ViewsData) {
    let Some(root) = graph.root() else {
        return;
    };
    let rf = &root.fields;
    let path = rf.get("m_DSD").and_then(FieldValue::as_obj).and_then(|o| {
        nonempty_text(o, "m_sFileName")
            .or_else(|| nonempty_text(o, "m_path"))
            .or_else(|| nonempty_text(o, "m_imagePath"))
    });
    views.decal_types.insert(
        elem.id,
        DecalTypeRecord {
            id: elem.id,
            name: symbol_info_name(graph),
            path,
        },
    );
}
