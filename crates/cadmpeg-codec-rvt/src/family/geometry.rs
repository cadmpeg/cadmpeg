// SPDX-License-Identifier: Apache-2.0
//! Family solid/void form parsing, visibility flags, Boolean combinations,
//! MEP connectors, arrays, and exact analytical volume/bounds calculation for
//! certain form definitions (extrusion, full/partial revolution, straight sweep).

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use crate::family::sketch::{
    assemble_profile_loops, cross3, dot3, norm3, sub3, Curve2, Curve3, PlaneFrame,
    ProfileRefPlaneRecord, SketchCurveRecord, SketchPlaneRecord, Vec3,
};

const SPAN_TOL_FT: f64 = 1.0e-12;
const AREA_TOL_FT2: f64 = 1.0e-12;
const VOLUME_TOL_FT3: f64 = 1.0e-12;
const ANGLE_TOL_RAD: f64 = 1.0e-9;
const AXIS_LEN_TOL_FT: f64 = 1.0e-9;
const AXIS_CROSS_TOL_FT: f64 = 1.0e-6;
const OFFSET_TOL_FT: f64 = 1.0e-9;
use crate::family::types::{
    BUILTIN_BLEND_FIRST_OFFSET, BUILTIN_BLEND_SECOND_OFFSET, BUILTIN_EXTRUSION_END,
    BUILTIN_EXTRUSION_START, BUILTIN_REVOLUTION_END_ANGLE, BUILTIN_REVOLUTION_START_ANGLE,
    BUILTIN_VISIBLE_PARAM,
};
use crate::reader::ObjectGraph;
use crate::space;
use crate::value::FieldValue;

/// Decoded form visibility flags (`m_famElemVisibility.m_flags`).
///
/// Bits `13..=15` (`0x2000`, `0x4000`, `0x8000`) encode the three detail levels;
/// bits `1..=5` (`0x0002..=0x0020`) encode view-direction visibility flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct FormVisibility {
    pub(crate) raw_flags: Option<u32>,
    pub(crate) detail_coarse: bool,
    pub(crate) detail_medium: bool,
    pub(crate) detail_fine: bool,
    pub(crate) view_mask: u8,
    pub(crate) stored_visible: Option<bool>,
    pub(crate) visible_param_id: Option<i64>,
}

impl FormVisibility {
    pub(crate) fn from_flags_and_graph(raw_flags: Option<u32>, graph: &ObjectGraph) -> Self {
        let (detail_coarse, detail_medium, detail_fine, view_mask) = match raw_flags {
            Some(bits) => (
                (bits & 0x2000) != 0,
                (bits & 0x4000) != 0,
                (bits & 0x8000) != 0,
                u8::try_from((bits >> 1) & 0x1f).unwrap_or(0),
            ),
            None => (true, true, true, 0x1f),
        };
        let stored_visible = read_int_param(graph, BUILTIN_VISIBLE_PARAM).map(|v| v != 0);
        let visible_param_id = read_bound_param(graph, BUILTIN_VISIBLE_PARAM);
        Self {
            raw_flags,
            detail_coarse,
            detail_medium,
            detail_fine,
            view_mask,
            stored_visible,
            visible_param_id,
        }
    }

    #[cfg(test)]
    pub(super) fn from_raw_flags(raw_flags: Option<u32>) -> Self {
        let (detail_coarse, detail_medium, detail_fine, view_mask) = match raw_flags {
            Some(bits) => (
                (bits & 0x2000) != 0,
                (bits & 0x4000) != 0,
                (bits & 0x8000) != 0,
                u8::try_from((bits >> 1) & 0x1f).unwrap_or(0),
            ),
            None => (true, true, true, 0x1f),
        };
        Self {
            raw_flags,
            detail_coarse,
            detail_medium,
            detail_fine,
            view_mask,
            stored_visible: None,
            visible_param_id: None,
        }
    }
}

/// Property-to-family-parameter binding from `FamilyParametrizedElemParamsCell`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParamBinding {
    pub(crate) elem_prop_id: i64,
    pub(crate) family_param_id: i64,
}

/// Parsed family form element.
#[derive(Debug, Clone)]
pub(crate) enum FamilyForm {
    Extrusion(ExtrusionForm),
    Revolution(RevolutionForm),
    Blend(BlendForm),
    Sweep(SweepForm),
    SweptBlend(SweptBlendForm),
    FreeForm {
        id: u64,
        cutting: bool,
        material_id: Option<i64>,
        visibility: FormVisibility,
        bindings: Vec<ParamBinding>,
    },
    Text3d {
        id: u64,
        cutting: bool,
        material_id: Option<i64>,
        text: Option<String>,
        depth_ft: Option<f64>,
        visibility: FormVisibility,
        bindings: Vec<ParamBinding>,
    },
}

impl FamilyForm {
    pub(crate) fn id(&self) -> u64 {
        match self {
            Self::Extrusion(f) => f.id,
            Self::Revolution(f) => f.id,
            Self::Blend(f) => f.id,
            Self::Sweep(f) => f.id,
            Self::SweptBlend(f) => f.id,
            Self::FreeForm { id, .. } | Self::Text3d { id, .. } => *id,
        }
    }

    pub(crate) fn is_cutting(&self) -> bool {
        match self {
            Self::Extrusion(f) => f.cutting,
            Self::Revolution(f) => f.cutting,
            Self::Blend(f) => f.cutting,
            Self::Sweep(f) => f.cutting,
            Self::SweptBlend(f) => f.cutting,
            Self::FreeForm { cutting, .. } | Self::Text3d { cutting, .. } => *cutting,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ExtrusionForm {
    pub(crate) id: u64,
    pub(crate) sketch_id: Option<u64>,
    pub(crate) start_ft: Option<f64>,
    pub(crate) end_ft: Option<f64>,
    pub(crate) cutting: bool,
    pub(crate) always_ref_plane_norm: bool,
    pub(crate) material_id: Option<i64>,
    pub(crate) visibility: FormVisibility,
    pub(crate) bindings: Vec<ParamBinding>,
}

#[derive(Debug, Clone)]
pub(crate) struct RevolutionForm {
    pub(crate) id: u64,
    pub(crate) sketch_id: Option<u64>,
    pub(crate) start_angle_rad: Option<f64>,
    pub(crate) end_angle_rad: Option<f64>,
    pub(crate) cutting: bool,
    pub(crate) material_id: Option<i64>,
    pub(crate) visibility: FormVisibility,
    pub(crate) bindings: Vec<ParamBinding>,
}

#[derive(Debug, Clone)]
pub(crate) struct BlendForm {
    pub(crate) id: u64,
    pub(crate) sketch_ids: Vec<u64>,
    pub(crate) first_offset_ft: Option<f64>,
    pub(crate) second_offset_ft: Option<f64>,
    pub(crate) vertex_pairs: Vec<(i64, i64)>,
    pub(crate) cutting: bool,
    pub(crate) material_id: Option<i64>,
    pub(crate) visibility: FormVisibility,
    pub(crate) bindings: Vec<ParamBinding>,
}

#[derive(Debug, Clone)]
pub(crate) struct SweepProfileSpec {
    pub(crate) sketch_id: Option<u64>,
    pub(crate) family_symbol_id: Option<u64>,
    pub(crate) profile_ref_plane_id: Option<u64>,
    pub(crate) angle_rad: f64,
    pub(crate) x_offset_ft: f64,
    pub(crate) y_offset_ft: f64,
    pub(crate) flipped_x: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SweepForm {
    pub(crate) id: u64,
    pub(crate) path_sketch_id: Option<u64>,
    pub(crate) path_3d_id: Option<u64>,
    pub(crate) profile: Option<SweepProfileSpec>,
    pub(crate) is_segmented: bool,
    pub(crate) cutting: bool,
    pub(crate) material_id: Option<i64>,
    pub(crate) visibility: FormVisibility,
    pub(crate) bindings: Vec<ParamBinding>,
}

#[derive(Debug, Clone)]
pub(crate) struct SweptBlendForm {
    pub(crate) id: u64,
    pub(crate) path_sketch_id: Option<u64>,
    pub(crate) profiles: Vec<SweepProfileSpec>,
    pub(crate) vertex_pairs: Vec<(i64, i64)>,
    pub(crate) cutting: bool,
    pub(crate) material_id: Option<i64>,
    pub(crate) visibility: FormVisibility,
    pub(crate) bindings: Vec<ParamBinding>,
}

/// Solid-void cut mapping from `FamilyGeomCombination` or `GeomCombination`.
#[derive(Debug, Clone)]
pub(crate) struct GeomCombinationRecord {
    pub(crate) id: u64,
    pub(crate) solid_to_voids: Vec<(u64, Vec<u64>)>,
    pub(crate) always_visible_voids: Vec<u64>,
}

/// MEP connector element (`ConnectorElem`).
#[derive(Debug, Clone)]
pub(crate) struct ConnectorRecord {
    pub(crate) id: u64,
    pub(crate) domain: String,
    pub(crate) is_primary: bool,
    pub(crate) width_ft: Option<f64>,
    pub(crate) height_ft: Option<f64>,
    pub(crate) diameter_ft: Option<f64>,
    pub(crate) angle_rad: Option<f64>,
    pub(crate) system_type: Option<i64>,
    pub(crate) profile_type: Option<i64>,
    pub(crate) flow_config: Option<i64>,
    pub(crate) flow_direction: Option<i64>,
    pub(crate) description: Option<String>,
    pub(crate) bindings: Vec<ParamBinding>,
}

/// Linear or radial array record.
#[derive(Debug, Clone)]
pub(crate) struct ArrayRecord {
    pub(crate) id: u64,
    pub(crate) is_radial: bool,
    pub(crate) count: Option<i64>,
    pub(crate) count_param_id: Option<i64>,
    pub(crate) member_ids: Vec<u64>,
}

/// Exact analytical volume and axis-aligned bounding box of a rebuilt form.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AnalyticalSolid {
    pub(crate) volume_mm3: f64,
    pub(crate) bbox_min_ft: Vec3,
    pub(crate) bbox_max_ft: Vec3,
    pub(crate) reversed_normal: bool,
}

impl AnalyticalSolid {
    /// Checks agreement against a saved bounding box (in feet) within `tol_ft`.
    pub(crate) fn bbox_agrees_ft(&self, saved_min: Vec3, saved_max: Vec3, tol_ft: f64) -> bool {
        (0..3).all(|i| {
            (self.bbox_min_ft[i] - saved_min[i]).abs() <= tol_ft
                && (self.bbox_max_ft[i] - saved_max[i]).abs() <= tol_ft
        })
    }
}

/// Parses any recognized form class record into [`FamilyForm`].
pub(super) fn parse_form(id: u64, class_name: &str, graph: &ObjectGraph) -> Option<FamilyForm> {
    let root = graph.root()?;
    let cutting = root.fields.bool_field("m_cutting").unwrap_or(false);
    let material_id = root.fields.elem_id("m_materialId").filter(|&m| m != -1);
    let raw_vis = root
        .field("m_famElemVisibility")
        .and_then(|v| v.get("m_flags"))
        .and_then(FieldValue::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    let visibility = FormVisibility::from_flags_and_graph(raw_vis, graph);
    let bindings = read_all_bound_params(graph);

    match class_name {
        "ExtrusionElem" => {
            let helper = graph
                .objects_of_class("ExtrusionElemExtrusionHelper")
                .next()
                .map(|(_, o)| o);
            let sketch_id = helper
                .and_then(|h| h.fields.elem_id("m_sketchId"))
                .and_then(positive_u64)
                .or_else(|| root.fields.elem_id("m_sketchId").and_then(positive_u64));
            Some(FamilyForm::Extrusion(ExtrusionForm {
                id,
                sketch_id,
                start_ft: read_double_param(graph, BUILTIN_EXTRUSION_START),
                end_ft: read_double_param(graph, BUILTIN_EXTRUSION_END),
                cutting,
                always_ref_plane_norm: root
                    .fields
                    .bool_field("m_alwaysRefPlaneNorm")
                    .unwrap_or(false),
                material_id,
                visibility,
                bindings,
            }))
        }
        "RevolutionElem" => {
            let sketch_id = root.fields.elem_id("m_sketchId").and_then(positive_u64);
            Some(FamilyForm::Revolution(RevolutionForm {
                id,
                sketch_id,
                start_angle_rad: read_double_param(graph, BUILTIN_REVOLUTION_START_ANGLE),
                end_angle_rad: read_double_param(graph, BUILTIN_REVOLUTION_END_ANGLE),
                cutting,
                material_id,
                visibility,
                bindings,
            }))
        }
        "BlendElem" => {
            let sketch_ids = root
                .fields
                .array_field("m_sketchIds")
                .map(|arr| {
                    arr.iter()
                        .filter_map(FieldValue::as_elem_id)
                        .filter_map(positive_u64)
                        .collect()
                })
                .unwrap_or_default();
            Some(FamilyForm::Blend(BlendForm {
                id,
                sketch_ids,
                first_offset_ft: read_double_param(graph, BUILTIN_BLEND_FIRST_OFFSET),
                second_offset_ft: read_double_param(graph, BUILTIN_BLEND_SECOND_OFFSET),
                vertex_pairs: read_vertex_pairs(graph),
                cutting,
                material_id,
                visibility,
                bindings,
            }))
        }
        "SweepElem" => {
            let path_sketch_id = root.fields.elem_id("m_pathSketchId").and_then(positive_u64);
            let path_3d_id = root.fields.elem_id("m_path3dId").and_then(positive_u64);
            let profile = root.field("m_profileData").and_then(parse_profile_spec);
            Some(FamilyForm::Sweep(SweepForm {
                id,
                path_sketch_id,
                path_3d_id,
                profile,
                is_segmented: root.fields.bool_field("m_isTrajSegmented").unwrap_or(false),
                cutting,
                material_id,
                visibility,
                bindings,
            }))
        }
        "SweptBlendElem" => {
            let path_sketch_id = root.fields.elem_id("m_pathSketchId").and_then(positive_u64);
            let profiles = root
                .fields
                .array_field("m_profileData")
                .map(|arr| arr.iter().filter_map(parse_profile_spec).collect())
                .unwrap_or_default();
            Some(FamilyForm::SweptBlend(SweptBlendForm {
                id,
                path_sketch_id,
                profiles,
                vertex_pairs: read_vertex_pairs(graph),
                cutting,
                material_id,
                visibility,
                bindings,
            }))
        }
        "FreeFormElement" => Some(FamilyForm::FreeForm {
            id,
            cutting,
            material_id,
            visibility,
            bindings,
        }),
        "Text3dElem" => {
            let text = root
                .fields
                .str_field("m_text")
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let depth_ft = read_double_param(graph, BUILTIN_EXTRUSION_END);
            Some(FamilyForm::Text3d {
                id,
                cutting,
                material_id,
                text,
                depth_ft,
                visibility,
                bindings,
            })
        }
        _ => None,
    }
}

/// Parses a `FamilyGeomCombination` or `GeomCombination` record.
pub(super) fn parse_geom_combination(
    id: u64,
    graph: &ObjectGraph,
) -> Option<GeomCombinationRecord> {
    let root = graph.root()?;
    let mut solid_to_voids = Vec::new();
    if let Some(entries) = root.fields.array_field("m_svMap") {
        for entry in entries {
            let Some(solid_id) = entry
                .get("first")
                .and_then(FieldValue::as_elem_id)
                .and_then(positive_u64)
            else {
                continue;
            };
            let voids = entry
                .get("second")
                .and_then(|s| s.get("m_set"))
                .and_then(FieldValue::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(FieldValue::as_elem_id)
                        .filter_map(positive_u64)
                        .collect()
                })
                .unwrap_or_default();
            solid_to_voids.push((solid_id, voids));
        }
    }
    let always_visible_voids = root
        .fields
        .array_field("m_alwaysVisibileVoids")
        .map(|arr| {
            arr.iter()
                .filter_map(FieldValue::as_elem_id)
                .filter_map(positive_u64)
                .collect()
        })
        .unwrap_or_default();
    Some(GeomCombinationRecord {
        id,
        solid_to_voids,
        always_visible_voids,
    })
}

/// Parses a `ConnectorElem` record and its domain-specific sub-object.
pub(super) fn parse_connector(id: u64, graph: &ObjectGraph) -> ConnectorRecord {
    let bindings = read_all_bound_params(graph);
    let dom = graph
        .objects
        .iter()
        .find(|o| o.class_name.starts_with("ConnectorElemDomain"));
    let (domain, f) = match dom {
        Some(obj) => (obj.class_name.as_ref().to_owned(), Some(&obj.fields)),
        None => ("ConnectorElemDomainUnknown".to_owned(), None),
    };
    ConnectorRecord {
        id,
        domain,
        is_primary: f
            .and_then(|m| m.bool_field("m_bIsConnPrimary"))
            .unwrap_or(false),
        width_ft: f
            .and_then(|m| m.f64_field("m_dConnWidth"))
            .filter(|v| v.is_finite() && *v >= 0.0),
        height_ft: f
            .and_then(|m| m.f64_field("m_dConnHeight"))
            .filter(|v| v.is_finite() && *v >= 0.0),
        diameter_ft: f
            .and_then(|m| m.f64_field("m_dConnDiameter"))
            .filter(|v| v.is_finite() && *v >= 0.0),
        angle_rad: f
            .and_then(|m| m.f64_field("m_dConnAngle"))
            .filter(|v| v.is_finite()),
        system_type: f.and_then(|m| {
            m.i64_field("m_eDuctSysType")
                .or_else(|| m.i64_field("m_ePipeSysType"))
                .or_else(|| m.i64_field("m_eElecSysType"))
        }),
        profile_type: f.and_then(|m| m.i64_field("m_eConnProfType")),
        flow_config: f.and_then(|m| m.i64_field("m_eFlowConfig")),
        flow_direction: f.and_then(|m| m.i64_field("m_eFlowDirection")),
        description: f
            .and_then(|m| m.str_field("m_sConnDesc"))
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        bindings,
    }
}

/// Parses a `LinearArray` or `RadialArray` record.
pub(super) fn parse_array(id: u64, is_radial: bool, graph: &ObjectGraph) -> Option<ArrayRecord> {
    let root = graph.root()?;
    let mut member_ids = Vec::new();
    for field in ["m_origIds", "m_copyIdArrs", "m_origGroupIds", "m_groupIds"] {
        if let Some(arr) = root.fields.array_field(field) {
            member_ids.extend(
                arr.iter()
                    .filter_map(FieldValue::as_elem_id)
                    .filter_map(positive_u64),
            );
        }
    }
    let count = root
        .fields
        .i64_field("m_numMembers")
        .or_else(|| root.fields.i64_field("m_count"))
        .or_else(|| {
            (!member_ids.is_empty())
                .then(|| i64::try_from(member_ids.len()).ok())
                .flatten()
        });
    let count_param_id = root
        .fields
        .elem_id("m_labelId")
        .filter(|&v| v > 0)
        .or_else(|| {
            read_all_bound_params(graph)
                .into_iter()
                .find(|b| b.family_param_id > 0)
                .map(|b| b.family_param_id)
        });
    Some(ArrayRecord {
        id,
        is_radial,
        count,
        count_param_id,
        member_ids,
    })
}

/// Computes the exact analytical volume and bounding box of an extrusion.
pub(super) fn analyze_extrusion(
    ext: &ExtrusionForm,
    curves: &[&SketchCurveRecord],
    planes: &BTreeMap<u64, SketchPlaneRecord>,
) -> Result<AnalyticalSolid, String> {
    let start_ft = ext.start_ft.ok_or("missing extrusion start offset")?;
    let end_ft = ext.end_ft.ok_or("missing extrusion end offset")?;
    if !start_ft.is_finite() || !end_ft.is_finite() || (end_ft - start_ft).abs() < SPAN_TOL_FT {
        return Err("degenerate extrusion span".to_owned());
    }
    let plane_id = single_plane_id(curves)?;
    let plane = planes
        .get(&plane_id)
        .ok_or("missing extrusion sketch plane")?;
    let (frame, reversed_normal) = if plane.frame.is_down_facing() && !ext.always_ref_plane_norm {
        (plane.frame.with_reversed_normal(), true)
    } else {
        (plane.frame, false)
    };
    let planar: Vec<Curve2> = curves
        .iter()
        .map(|c| c.curve.to_plane(&frame))
        .collect::<Result<_, _>>()?;
    let loops = assemble_profile_loops(&planar)?;
    let net_area_ft2: f64 = loops
        .iter()
        .map(|lp| {
            let sign = if lp.depth % 2 == 0 { 1.0 } else { -1.0 };
            sign * lp.signed_area.abs()
        })
        .sum();
    if !net_area_ft2.is_finite() || net_area_ft2 <= AREA_TOL_FT2 {
        return Err("degenerate extrusion profile area".to_owned());
    }
    let height_ft = (end_ft - start_ft).abs();
    let volume_ft3 = net_area_ft2 * height_ft;
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for lp in &loops {
        for cv in &lp.curves {
            let steps = if matches!(cv, Curve2::Line { .. }) {
                1
            } else {
                64
            };
            for k in 0..=steps {
                let uv = cv.point_at(f64::from(k) / f64::from(steps));
                for w in [start_ft, end_ft] {
                    expand_bbox(&mut lo, &mut hi, frame.world_point(uv, w));
                }
            }
        }
    }
    Ok(AnalyticalSolid {
        volume_mm3: volume_ft3 * space::FEET_TO_MM * space::FEET_TO_MM * space::FEET_TO_MM,
        bbox_min_ft: lo,
        bbox_max_ft: hi,
        reversed_normal,
    })
}

/// Computes the exact analytical volume (Pappus via Green's theorem `0.5 * ∮ r² dz`)
/// and bounding box of a full or partial revolution whose profile is one closed
/// loop of lines and arcs clear of the axis.
pub(super) fn analyze_revolution(
    rev: &RevolutionForm,
    curves: &[&SketchCurveRecord],
) -> Result<(AnalyticalSolid, bool), String> {
    let start = rev
        .start_angle_rad
        .ok_or("missing revolution start angle")?;
    let end = rev.end_angle_rad.ok_or("missing revolution end angle")?;
    let sweep = end - start;
    if !start.is_finite()
        || !end.is_finite()
        || sweep <= ANGLE_TOL_RAD
        || sweep > TAU + ANGLE_TOL_RAD
    {
        return Err("unsupported revolution angular range".to_owned());
    }
    let mut axis = None;
    let mut is_old_axis = false;
    let mut profile_curves = Vec::new();
    for c in curves {
        if c.is_axis {
            let Curve3::Line { from, to } = c.curve else {
                return Err("revolution axis is not a line".to_owned());
            };
            if axis.replace((from, to)).is_some() {
                return Err("revolution has multiple axes".to_owned());
            }
            is_old_axis = c.is_old_axis;
        } else {
            profile_curves.push(&c.curve);
        }
    }
    let (axis_origin, axis_end) = axis.ok_or("revolution missing axis line")?;
    let axis_vec = sub3(axis_end, axis_origin);
    let axis_len = norm3(axis_vec);
    if !axis_len.is_finite() || axis_len < AXIS_LEN_TOL_FT {
        return Err("degenerate revolution axis".to_owned());
    }
    let axis_dir = [
        axis_vec[0] / axis_len,
        axis_vec[1] / axis_len,
        axis_vec[2] / axis_len,
    ];
    let first_pt = profile_curves
        .first()
        .and_then(|c| c.point_at(0.0))
        .ok_or("revolution profile is empty")?;
    let rel = sub3(first_pt, axis_origin);
    let h = dot3(rel, axis_dir);
    let rad_vec = [
        rel[0] - h * axis_dir[0],
        rel[1] - h * axis_dir[1],
        rel[2] - h * axis_dir[2],
    ];
    let rad_len = norm3(rad_vec);
    if !rad_len.is_finite() || rad_len < AXIS_LEN_TOL_FT {
        return Err("revolution profile starts on axis".to_owned());
    }
    let radial_dir = [
        rad_vec[0] / rad_len,
        rad_vec[1] / rad_len,
        rad_vec[2] / rad_len,
    ];
    let side = if is_old_axis {
        cross3(radial_dir, axis_dir)
    } else {
        cross3(axis_dir, radial_dir)
    };
    let frame = PlaneFrame {
        origin: axis_origin,
        x_axis: radial_dir,
        y_axis: axis_dir,
        z_axis: cross3(radial_dir, axis_dir),
        raw_z: cross3(radial_dir, axis_dir),
        flip_z: false,
    };
    let planar: Vec<Curve2> = profile_curves
        .iter()
        .map(|c| c.to_plane(&frame))
        .collect::<Result<_, _>>()?;
    let loops = assemble_profile_loops(&planar)?;
    if loops.len() != 1 {
        return Err("revolution analytical builder requires one closed loop".to_owned());
    }
    let lp = &loops[0];
    let mut r2_dz = 0.0_f64;
    for cv in &lp.curves {
        match cv {
            Curve2::Line { from, to } => {
                if from[0] < -AXIS_CROSS_TOL_FT || to[0] < -AXIS_CROSS_TOL_FT {
                    return Err("revolution profile crosses axis".to_owned());
                }
                let dz = to[1] - from[1];
                r2_dz += dz * (from[0] * from[0] + from[0] * to[0] + to[0] * to[0]) / 3.0;
            }
            Curve2::Arc {
                center,
                x_axis,
                y_axis,
                radius,
                start: ts,
                end: te,
                ..
            } => {
                // Simpson's rule over 128 subintervals gives machine-precision `∮ r² dz`.
                let steps = 128_u32;
                let dt = (te - ts) / f64::from(steps);
                let mut sum = 0.0_f64;
                for step in 0..=steps {
                    let angle = ts + f64::from(step) * dt;
                    let (sin, cos) = (libm::sin(angle), libm::cos(angle));
                    let radius_val = center[0] + radius * (cos * x_axis[0] + sin * y_axis[0]);
                    if radius_val < -AXIS_CROSS_TOL_FT {
                        return Err("revolution arc crosses axis".to_owned());
                    }
                    let dz_dt = radius * (-sin * x_axis[1] + cos * y_axis[1]);
                    let weight = if step == 0 || step == steps {
                        1.0
                    } else if step % 2 == 1 {
                        4.0
                    } else {
                        2.0
                    };
                    sum += weight * radius_val * radius_val * dz_dt;
                }
                r2_dz += sum * dt / 3.0;
            }
            Curve2::Ellipse { .. } => {
                return Err("revolution ellipse analytical volume unsupported".to_owned());
            }
        }
    }
    let volume_ft3 = 0.5 * sweep * r2_dz.abs();
    if !volume_ft3.is_finite() || volume_ft3 <= VOLUME_TOL_FT3 {
        return Err("degenerate revolution volume".to_owned());
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for cv in &lp.curves {
        let psteps = if matches!(cv, Curve2::Line { .. }) {
            1
        } else {
            32
        };
        for k in 0..=psteps {
            let rz = cv.point_at(f64::from(k) / f64::from(psteps));
            for j in 0..=64 {
                let ang = start + sweep * f64::from(j) / 64.0;
                let (sin, cos) = (libm::sin(ang), libm::cos(ang));
                let pt = [
                    axis_origin[0]
                        + rz[1] * axis_dir[0]
                        + rz[0] * (cos * radial_dir[0] + sin * side[0]),
                    axis_origin[1]
                        + rz[1] * axis_dir[1]
                        + rz[0] * (cos * radial_dir[1] + sin * side[1]),
                    axis_origin[2]
                        + rz[1] * axis_dir[2]
                        + rz[0] * (cos * radial_dir[2] + sin * side[2]),
                ];
                expand_bbox(&mut lo, &mut hi, pt);
            }
        }
    }
    Ok((
        AnalyticalSolid {
            volume_mm3: volume_ft3 * space::FEET_TO_MM * space::FEET_TO_MM * space::FEET_TO_MM,
            bbox_min_ft: lo,
            bbox_max_ft: hi,
            reversed_normal: is_old_axis,
        },
        is_old_axis,
    ))
}

/// Computes the exact analytical volume (`area * length`) and bounding box of a
/// straight single-line sweep whose profile is perpendicular to the path.
pub(super) fn analyze_straight_sweep(
    path: &[Curve3],
    profile_curves: &[Curve3],
    profile_spec: Option<&SweepProfileSpec>,
    profile_ref_planes: &BTreeMap<u64, ProfileRefPlaneRecord>,
) -> Result<AnalyticalSolid, String> {
    if let Some(spec) = profile_spec {
        if spec.flipped_x
            || spec.angle_rad.abs() > ANGLE_TOL_RAD
            || spec.x_offset_ft.abs() > OFFSET_TOL_FT
        {
            return Err("sweep profile has unsupported transform or flip".to_owned());
        }
    }
    let [Curve3::Line { from, to }] = path else {
        return Err("analytical sweep builder handles single straight line paths only".to_owned());
    };
    let delta = sub3(*to, *from);
    let len = norm3(delta);
    if !len.is_finite() || len < AXIS_LEN_TOL_FT {
        return Err("degenerate straight sweep path".to_owned());
    }
    let tangent = [delta[0] / len, delta[1] / len, delta[2] / len];
    let (origin, x_axis, y_axis) = if let Some(ref_plane) = profile_spec
        .and_then(|s| s.profile_ref_plane_id)
        .and_then(|id| profile_ref_planes.get(&id))
    {
        (
            ref_plane.attachment_point,
            ref_plane.x_axis,
            ref_plane.y_axis,
        )
    } else {
        let seed = if tangent[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let x = cross3(seed, tangent);
        let xn = norm3(x);
        if xn < AXIS_LEN_TOL_FT {
            return Err("cannot construct sweep section basis".to_owned());
        }
        let x = [x[0] / xn, x[1] / xn, x[2] / xn];
        let y = cross3(tangent, x);
        (*from, x, y)
    };
    let frame = PlaneFrame {
        origin,
        x_axis,
        y_axis,
        z_axis: tangent,
        raw_z: tangent,
        flip_z: false,
    };
    let placed: Vec<Curve3> = if profile_spec.is_some_and(|s| s.family_symbol_id.is_some()) {
        let y_off = profile_spec.map_or(0.0, |s| s.y_offset_ft);
        let off_origin = [
            frame.origin[0] + y_off * frame.y_axis[0],
            frame.origin[1] + y_off * frame.y_axis[1],
            frame.origin[2] + y_off * frame.y_axis[2],
        ];
        let shifted = PlaneFrame {
            origin: off_origin,
            ..frame
        };
        profile_curves
            .iter()
            .map(|c| c.place_flat(&shifted))
            .collect::<Result<_, _>>()?
    } else {
        profile_curves.to_vec()
    };
    let planar: Vec<Curve2> = placed
        .iter()
        .map(|c| c.to_plane(&frame))
        .collect::<Result<_, _>>()?;
    let loops = assemble_profile_loops(&planar)?;
    let net_area_ft2: f64 = loops
        .iter()
        .map(|lp| {
            let sign = if lp.depth % 2 == 0 { 1.0 } else { -1.0 };
            sign * lp.signed_area.abs()
        })
        .sum();
    if !net_area_ft2.is_finite() || net_area_ft2 <= AREA_TOL_FT2 {
        return Err("degenerate sweep profile area".to_owned());
    }
    let volume_ft3 = net_area_ft2 * len;
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let w_from = dot3(sub3(*from, origin), tangent);
    let w_to = dot3(sub3(*to, origin), tangent);
    for lp in &loops {
        for cv in &lp.curves {
            let steps = if matches!(cv, Curve2::Line { .. }) {
                1
            } else {
                64
            };
            for k in 0..=steps {
                let uv = cv.point_at(f64::from(k) / f64::from(steps));
                expand_bbox(&mut lo, &mut hi, frame.world_point(uv, w_from));
                expand_bbox(&mut lo, &mut hi, frame.world_point(uv, w_to));
            }
        }
    }
    Ok(AnalyticalSolid {
        volume_mm3: volume_ft3 * space::FEET_TO_MM * space::FEET_TO_MM * space::FEET_TO_MM,
        bbox_min_ft: lo,
        bbox_max_ft: hi,
        reversed_normal: false,
    })
}

fn parse_profile_spec(val: &FieldValue) -> Option<SweepProfileSpec> {
    let obj = val.as_obj()?;
    Some(SweepProfileSpec {
        sketch_id: obj.elem_id("m_profileSketchId").and_then(positive_u64),
        family_symbol_id: obj.elem_id("m_profileFamSymId").and_then(positive_u64),
        profile_ref_plane_id: obj.elem_id("m_profileRefPlaneId").and_then(positive_u64),
        angle_rad: obj.f64_field("m_angle").unwrap_or(0.0),
        x_offset_ft: obj.f64_field("m_xOffset").unwrap_or(0.0),
        y_offset_ft: obj.f64_field("m_yOffset").unwrap_or(0.0),
        flipped_x: obj.bool_field("m_flippedX").unwrap_or(false),
    })
}

fn read_vertex_pairs(graph: &ObjectGraph) -> Vec<(i64, i64)> {
    graph
        .objects_of_class("VtxConnections")
        .next()
        .and_then(|(_, o)| o.fields.array_field("m_vtxPairSet"))
        .map(|arr| {
            arr.iter()
                .filter_map(|item| Some((item.get("m_pp")?.as_i64()?, item.get("m_qq")?.as_i64()?)))
                .collect()
        })
        .unwrap_or_default()
}

fn read_double_param(graph: &ObjectGraph, target_id: i64) -> Option<f64> {
    for (_, obj) in graph.objects_of_class("ParamValueSetDouble") {
        let Some(entries) = obj.fields.array_field("m_paramSet") else {
            continue;
        };
        for entry in entries {
            if entry.get("m_paramId").and_then(FieldValue::as_elem_id) == Some(target_id) {
                if let Some(val) = entry.get("m_value").and_then(FieldValue::as_f64) {
                    if val.is_finite() {
                        return Some(val);
                    }
                }
            }
        }
    }
    None
}

fn read_int_param(graph: &ObjectGraph, target_id: i64) -> Option<i64> {
    for (_, obj) in graph.objects_of_class("ParamValueSetInt") {
        let Some(entries) = obj.fields.array_field("m_paramSet") else {
            continue;
        };
        for entry in entries {
            if entry.get("m_paramId").and_then(FieldValue::as_elem_id) == Some(target_id) {
                if let Some(val) = entry.get("m_value").and_then(FieldValue::as_i64) {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn read_bound_param(graph: &ObjectGraph, elem_prop_id: i64) -> Option<i64> {
    read_all_bound_params(graph)
        .into_iter()
        .find(|b| b.elem_prop_id == elem_prop_id)
        .map(|b| b.family_param_id)
}

fn read_all_bound_params(graph: &ObjectGraph) -> Vec<ParamBinding> {
    let mut out = Vec::new();
    for (_, obj) in graph.objects_of_class("FamilyParametrizedElemParamsCell") {
        let Some(arr) = obj.fields.array_field("m_paramDrivenData") else {
            continue;
        };
        for entry in arr {
            if let (Some(prop), Some(param)) = (
                entry.get("m_elemPropId").and_then(FieldValue::as_elem_id),
                entry.get("m_famParamId").and_then(FieldValue::as_elem_id),
            ) {
                out.push(ParamBinding {
                    elem_prop_id: prop,
                    family_param_id: param,
                });
            }
        }
    }
    out
}

fn single_plane_id(curves: &[&SketchCurveRecord]) -> Result<u64, String> {
    let mut plane_id = None;
    for c in curves {
        let pid = c.plane_id.ok_or("curve missing sketch plane id")?;
        match plane_id {
            None => plane_id = Some(pid),
            Some(prev) if prev == pid => {}
            Some(_) => return Err("sketch curves lie on multiple planes".to_owned()),
        }
    }
    plane_id.ok_or_else(|| "sketch has no curves".to_owned())
}

fn positive_u64(v: i64) -> Option<u64> {
    (v > 0).then(|| u64::try_from(v).ok()).flatten()
}

fn expand_bbox(lo: &mut Vec3, hi: &mut Vec3, p: Vec3) {
    for i in 0..3 {
        if p[i] < lo[i] {
            lo[i] = p[i];
        }
        if p[i] > hi[i] {
            hi[i] = p[i];
        }
    }
}
