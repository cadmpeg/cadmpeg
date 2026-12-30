// SPDX-License-Identifier: Apache-2.0
//! Channel-103 graphics tree traversal, level-of-detail filtering, visibility
//! rules, and helper exclusion.

use std::collections::{BTreeMap, HashSet};

use crate::reader::{GraphObject, ObjectGraph};
use crate::value::FieldValue;

// resource-cap: MAX_TRAVERSAL_DEPTH = 2
const MAX_TRAVERSAL_DEPTH: usize = 64;
// resource-cap: MAX_TRAVERSAL_VISITS = 2
const MAX_TRAVERSAL_VISITS: usize = 50_000;

/// Built-in category for wall layer reference planes (`OST_WallRefPlanes`).
const OST_WALL_REF_PLANES: i64 = -2_000_896;

/// Target detail level selected when evaluating `GConditionInt(m_param = 3)`.
const DETAIL_LEVEL_FINE: i64 = 3;

/// `GNode` flags mask for the four-bit visibility/role field (`bits 5..=8`).
const GINFO_VISIBILITY_MASK: i64 = 0x1e0;

/// `Geometry` `m_GInfo.m_flags` value marking hidden family geometry
/// (`0x20 | 0x40 | 0x80`).
const GINFO_GEOM_HIDDEN: i64 = 0xe0;

/// `GInstance.m_forbiddenTarget.m_targets` marker for view-excluded hidden
/// instances.
const FORBIDDEN_TARGET_HIDDEN: i64 = 53_246;

/// Items retained after filtering one element's channel-103 graphics tree at
/// Fine 3D model detail.
#[derive(Debug, Default)]
pub(crate) struct CollectedGeometry {
    pub(crate) solids: Vec<usize>,
    pub(crate) meshes: Vec<usize>,
    pub(crate) curves: Vec<usize>,
    pub(crate) points: Vec<usize>,
    pub(crate) instance_count: usize,
    pub(crate) skipped_cut_branches: usize,
    pub(crate) skipped_view_branches: usize,
    pub(crate) skipped_detail_branches: usize,
    pub(crate) skipped_helper_nodes: usize,
    pub(crate) skipped_forbidden_instances: usize,
    pub(crate) dropped_nodes: Vec<(usize, &'static str)>,
}

impl CollectedGeometry {
    /// Returns `true` when the element carries its own Fine 3D solid or mesh
    /// geometry (used to distinguish cut/joined family instances from uncut
    /// instances that share their symbol's bodies).
    #[inline]
    pub(crate) fn has_own_model_bodies(&self) -> bool {
        !self.solids.is_empty() || !self.meshes.is_empty()
    }
}

/// Returns `true` when an element class represents a host opening or void
/// whose saved `Geometry` must not be emitted as a visible model body.
pub(crate) fn is_opening_or_void_class(class_name: &str) -> bool {
    class_name == "SWallRectOpening"
        || class_name == "Opening"
        || class_name.ends_with("Opening")
        || class_name == "ShaftOpening"
        || class_name == "VoidElement"
        || class_name == "FilledRegion"
}

/// Returns `true` when an element class is a non-physical sketch, datum,
/// analytical, load, curtain-grid, or camera helper whose channel-103 graphics
/// must not be emitted as model bodies.
pub(crate) fn is_excluded_helper_class(class_name: &str) -> bool {
    class_name.starts_with("AnalyticalModel")
        || matches!(
            class_name,
            "VarSketch"
                | "Sketch"
                | "Path3d"
                | "SketchPlane"
                | "RefPlane"
                | "ProfileRefPlane"
                | "ReferencePoint"
                | "Hub"
                | "BasePoint"
                | "CoordinateSystemDisplayElem"
                | "AnalyticalMember"
                | "AnalyticalPanel"
                | "LineLoad"
                | "AreaLoad"
                | "PointLoad"
                | "BoundaryConditions"
                | "CurtainGridLine"
                | "SegmentCenterLine"
                | "PipeFittingCenterLine"
                | "Viewer3d"
        )
}

/// Returns `true` when a `CurveElem` channel-102 record represents a sketch,
/// path, rail, measurement, reference, separation, or project-view 2D detail
/// line rather than a user-drawn standalone model line or family symbolic line.
pub(crate) fn is_helper_curve_elem(graph: &ObjectGraph) -> bool {
    let Some(root) = graph.root() else {
        return false;
    };
    if matches!(
        root.field("m_areaSeparation").and_then(FieldValue::as_bool),
        Some(true)
    ) || matches!(
        root.field("m_bMEPSpaceSeparation")
            .and_then(FieldValue::as_bool),
        Some(true)
    ) || matches!(
        root.field("m_bMEPLoadAreaSeparation")
            .and_then(FieldValue::as_bool),
        Some(true)
    ) {
        return true;
    }
    for obj in graph.objects.iter().skip(1) {
        if matches!(
            obj.class_name.as_ref(),
            "SketchMembership"
                | "Path3dMembership"
                | "RailPathCurveData"
                | "RailCurveData"
                | "AreaMeasureCurveData"
                | "SkeletonCurveData"
                | "GeomRefCurveData"
                | "EdgeRefCurveData"
                | "CurveWallAssocProp"
        ) {
            return true;
        }
    }
    let is_detail = root
        .field("m_detail")
        .and_then(FieldValue::as_bool)
        .unwrap_or(false);
    let has_owner_view = root
        .field("m_ownerDBViewId")
        .and_then(FieldValue::as_elem_id)
        .is_some_and(|id| id != -1 && id != 0);
    let in_family = root
        .field("m_famId")
        .and_then(FieldValue::as_elem_id)
        .is_some_and(|id| id != -1 && id != 0);
    is_detail && has_owner_view && !in_family
}

/// Returns `true` when `obj` carries `m_GInfo.m_categoryId` resolving to
/// `OST_WallRefPlanes`.
fn is_wall_ref_plane_node(
    obj: &GraphObject,
    gstyle_categories: Option<&BTreeMap<u64, i64>>,
) -> bool {
    let Some(raw_cat) = obj
        .field("m_GInfo")
        .and_then(|gi| gi.get("m_categoryId"))
        .and_then(FieldValue::as_elem_id)
    else {
        return false;
    };
    let resolved = if raw_cat >= 0 {
        gstyle_categories
            .and_then(|map| {
                u64::try_from(raw_cat)
                    .ok()
                    .and_then(|id| map.get(&id).copied())
            })
            .unwrap_or(raw_cat)
    } else {
        raw_cat
    };
    resolved == OST_WALL_REF_PLANES
}

/// Returns `true` when `obj` is a `Geometry` node marked hidden by
/// `m_GInfo.m_flags & 0x1e0 == 0xe0`.
fn is_hidden_geometry_node(obj: &GraphObject) -> bool {
    obj.field("m_GInfo")
        .and_then(|gi| gi.get("m_flags"))
        .and_then(FieldValue::as_i64)
        .is_some_and(|flags| (flags & GINFO_VISIBILITY_MASK) == GINFO_GEOM_HIDDEN)
}

/// Returns `true` when `obj` is a helper, annotation control, or light-source
/// placeholder rather than model geometry.
fn is_helper_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "GBiFlipControl" | "GFlipControl" | "GText" | "GImposter" | "GPointCloud" | "GGTag"
    )
}

/// Returns `true` when `obj` is a free 3D curve leaf.
fn is_curve_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "GLine"
            | "GArc"
            | "GEllipse"
            | "GHermiteSpline"
            | "GNurbSpline"
            | "GCylindricalHelix"
            | "GOffsetCurve"
            | "GPolyLine"
            | "GPolyCurve"
    )
}

/// Collects Fine 3D model geometry nodes from a channel-103 `ObjectGraph`.
///
/// Cycles, excessive nesting depth, and oversized node graphs are bounded so
/// malformed records cannot loop or exhaust memory.
#[cfg(test)]
pub(crate) fn collect_model_items(graph: &ObjectGraph) -> CollectedGeometry {
    collect_model_items_with_categories(graph, None)
}

/// Collects Fine 3D model geometry nodes, using `gstyle_categories` (mapping
/// `GStyleElem` ids to built-in category ids) to skip wall layer reference
/// plane subtrees.
pub(crate) fn collect_model_items_with_categories(
    graph: &ObjectGraph,
    gstyle_categories: Option<&BTreeMap<u64, i64>>,
) -> CollectedGeometry {
    let mut out = CollectedGeometry::default();
    let Some(root_obj) = graph.root() else {
        return out;
    };
    if !matches!(
        root_obj.class_name.as_ref(),
        "GElement" | "GGroup" | "GFilter" | "Geometry" | "GPolyMesh"
    ) {
        return out;
    }
    let mut visited = HashSet::new();
    let mut visits = 0_usize;
    walk_node(
        graph,
        0,
        0,
        gstyle_categories,
        &mut visited,
        &mut visits,
        &mut out,
    );
    out
}

/// Extracts whether a `FamilyInstance`'s channel-103 graph carries its own
/// non-empty Fine 3D solid or mesh bodies, rather than solely referencing its
/// `FamilySymbol`.
#[cfg(test)]
pub(crate) fn has_own_model_geometry(graph: &ObjectGraph) -> bool {
    collect_model_items(graph).has_own_model_bodies()
}

fn walk_node(
    graph: &ObjectGraph,
    node_idx: usize,
    depth: usize,
    gstyle_categories: Option<&BTreeMap<u64, i64>>,
    visited: &mut HashSet<usize>,
    visits: &mut usize,
    out: &mut CollectedGeometry,
) {
    if depth >= MAX_TRAVERSAL_DEPTH {
        out.dropped_nodes
            .push((node_idx, "exceeded traversal depth limit"));
        return;
    }
    if *visits >= MAX_TRAVERSAL_VISITS {
        out.dropped_nodes
            .push((node_idx, "exceeded traversal visit limit"));
        return;
    }
    if !visited.insert(node_idx) {
        return;
    }
    *visits += 1;
    let Some(obj) = graph.objects.get(node_idx) else {
        return;
    };
    let cls = obj.class_name.as_ref();

    if is_helper_class(cls) {
        out.skipped_helper_nodes += 1;
        return;
    }

    match cls {
        "GElement" | "GGroup" => {
            if cls == "GGroup" && is_wall_ref_plane_node(obj, gstyle_categories) {
                out.skipped_helper_nodes += 1;
                return;
            }
            if let Some(sub) = obj.field("m_subNodes").and_then(FieldValue::as_array) {
                for item in sub {
                    let Some(ptr) = item.as_ptr() else {
                        out.dropped_nodes
                            .push((node_idx, "contains non-pointer m_subNodes entry"));
                        continue;
                    };
                    if ptr.is_null() {
                        continue;
                    }
                    if let Some(child) = graph.follow(node_idx, ptr) {
                        walk_node(
                            graph,
                            child,
                            depth + 1,
                            gstyle_categories,
                            visited,
                            visits,
                            out,
                        );
                    } else {
                        out.dropped_nodes
                            .push((node_idx, "has dangling m_subNodes pointer"));
                    }
                }
            }
        }
        "GFilter" => match evaluate_filter(graph, node_idx, obj) {
            FilterOutcome::Keep => {
                if let Some(sub) = obj.field("m_subNodes").and_then(FieldValue::as_array) {
                    for item in sub {
                        let Some(ptr) = item.as_ptr() else {
                            out.dropped_nodes
                                .push((node_idx, "contains non-pointer m_subNodes entry"));
                            continue;
                        };
                        if ptr.is_null() {
                            continue;
                        }
                        if let Some(child) = graph.follow(node_idx, ptr) {
                            walk_node(
                                graph,
                                child,
                                depth + 1,
                                gstyle_categories,
                                visited,
                                visits,
                                out,
                            );
                        } else {
                            out.dropped_nodes
                                .push((node_idx, "has dangling m_subNodes pointer"));
                        }
                    }
                }
            }
            FilterOutcome::SkipCut => out.skipped_cut_branches += 1,
            FilterOutcome::SkipView => out.skipped_view_branches += 1,
            FilterOutcome::SkipDetail => out.skipped_detail_branches += 1,
        },
        "Geometry" => {
            if is_wall_ref_plane_node(obj, gstyle_categories) || is_hidden_geometry_node(obj) {
                out.skipped_helper_nodes += 1;
                return;
            }
            // Skip empty placeholder Geometry nodes.
            let has_faces = obj
                .field("m_pFaces")
                .and_then(FieldValue::as_array)
                .is_some_and(|faces| !faces.is_empty());
            if has_faces {
                out.solids.push(node_idx);
            }
        }
        "GPolyMesh" => {
            out.meshes.push(node_idx);
        }
        "GInstance" => {
            if is_hidden_instance(graph, node_idx, obj) {
                out.skipped_forbidden_instances += 1;
            } else {
                out.instance_count += 1;
            }
        }
        "GPoint" => {
            out.points.push(node_idx);
        }
        other if is_curve_class(other) => {
            out.curves.push(node_idx);
        }
        _ => {}
    }
}

enum FilterOutcome {
    Keep,
    SkipCut,
    SkipView,
    SkipDetail,
}

fn evaluate_filter(graph: &ObjectGraph, filter_idx: usize, obj: &GraphObject) -> FilterOutcome {
    let Some(conds) = obj.field("m_oConditions").and_then(FieldValue::as_array) else {
        return FilterOutcome::Keep;
    };
    for cond_val in conds {
        let Some(ptr) = cond_val.as_ptr() else {
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        let Some(cond_idx) = graph.follow(filter_idx, ptr) else {
            continue;
        };
        let Some(cond) = graph.objects.get(cond_idx) else {
            continue;
        };
        match cond.class_name.as_ref() {
            "GConditionCut" => {
                // Keep uncut branch (negated cut condition); skip cut-view copies.
                let comp = cond
                    .field("m_comp")
                    .and_then(FieldValue::as_i64)
                    .unwrap_or(0);
                let neg = cond
                    .field("m_negateDirCondition")
                    .and_then(FieldValue::as_bool)
                    .unwrap_or(false);
                if matches!(comp, 6 | 7) && !neg {
                    return FilterOutcome::SkipCut;
                }
            }
            "GConditionDir" => {
                // Keep non-plan 3D branches (comp == 8, negated); skip 2D
                // plan/elevation/section symbol branches.
                let comp = cond
                    .field("m_comp")
                    .and_then(FieldValue::as_i64)
                    .unwrap_or(-1);
                let neg = cond
                    .field("m_negateDirCondition")
                    .and_then(FieldValue::as_bool)
                    .unwrap_or(false);
                let is_3d = comp == 8 && neg;
                if !is_3d {
                    return FilterOutcome::SkipView;
                }
            }
            "GConditionInt" | "GConditionViewDetailLevel" | "GConditionViewType" => {
                let param = cond
                    .field("m_param")
                    .and_then(FieldValue::as_i64)
                    .unwrap_or(0);
                let value = cond
                    .field("m_value")
                    .and_then(FieldValue::as_i64)
                    .unwrap_or(0);
                let comp = cond
                    .field("m_comp")
                    .and_then(FieldValue::as_i64)
                    .unwrap_or(-1);
                if param == 3 {
                    // Detail level: comp 0 is !=, comp 3 is ==. Keep Fine (3).
                    if (comp == 3 && value != DETAIL_LEVEL_FINE)
                        || (comp == 0 && value == DETAIL_LEVEL_FINE)
                    {
                        return FilterOutcome::SkipDetail;
                    }
                } else if param == 1 {
                    // View type: comp 0 is !=, comp 3 is ==. Skip branches
                    // requiring non-3D view types or excluding 3D (value 4).
                    if (comp == 3 && value != 4) || (comp == 0 && value == 4) {
                        return FilterOutcome::SkipView;
                    }
                }
            }
            "GConditionSelected" => {
                return FilterOutcome::SkipView;
            }
            _ => {}
        }
    }
    FilterOutcome::Keep
}

fn is_hidden_instance(graph: &ObjectGraph, node_idx: usize, obj: &GraphObject) -> bool {
    let direct = obj
        .field("m_forbiddenTarget")
        .and_then(|v| v.get("m_targets"))
        .and_then(FieldValue::as_i64);
    if direct == Some(FORBIDDEN_TARGET_HIDDEN) {
        return true;
    }
    graph
        .follow_field(node_idx, "m_forbiddenTarget")
        .and_then(|(_, o)| o.field("m_targets"))
        .and_then(FieldValue::as_i64)
        == Some(FORBIDDEN_TARGET_HIDDEN)
}
