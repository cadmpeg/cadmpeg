// SPDX-License-Identifier: Apache-2.0
//! Clean-room parser and `CADIR` lowerer for `3DXML` `<DefaultView>` camera
//! viewpoints (`<Viewpoint>`, `<Camera>`, `<View>`) into [`SavedView`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{ProductDefinitionId, SavedViewId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};
use cadmpeg_ir::CadIr;
use roxmltree::Node;

use crate::xml_util;

// resource-cap: MAX_SAVED_VIEWS = 4
const MAX_SAVED_VIEWS: usize = 256;

const DEFAULT_FOV_DEG: f64 = 45.0;
const DEFAULT_TARGET_DISTANCE: f64 = 100.0;
const DEFAULT_ORTHO_HEIGHT: f64 = 100.0;
const MIN_DIR_LEN: f64 = 1e-12;
const MIN_UP_PERP_LEN: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewpointProjectionKind {
    Perspective,
    Orthographic,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ViewpointRecord {
    pub(crate) id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) eye: Option<[f64; 3]>,
    pub(crate) target: Option<[f64; 3]>,
    pub(crate) sight: Option<[f64; 3]>,
    pub(crate) up: Option<[f64; 3]>,
    pub(crate) fov_deg: Option<f64>,
    pub(crate) fov_rad: Option<f64>,
    pub(crate) ortho_height: Option<f64>,
    pub(crate) zoom: Option<f64>,
    pub(crate) target_distance: Option<f64>,
    pub(crate) projection: Option<ViewpointProjectionKind>,
}

pub(crate) fn is_viewpoint_tag(tag: &str) -> bool {
    matches!(tag, "Viewpoint" | "Camera" | "View")
}

pub(crate) fn parse_viewpoint_node(node: Node<'_, '_>) -> Option<ViewpointRecord> {
    let mut rec = ViewpointRecord {
        id: xml_util::attr_non_empty(node, "id"),
        name: xml_util::attr_non_empty(node, "name"),
        ..ViewpointRecord::default()
    };

    if let Some(xsi_type) = xml_util::attr_xsi_type(node) {
        let lower = xsi_type.to_ascii_lowercase();
        if lower.contains("parallel") || lower.contains("ortho") {
            rec.projection = Some(ViewpointProjectionKind::Orthographic);
        } else if lower.contains("perspective") {
            rec.projection = Some(ViewpointProjectionKind::Perspective);
        }
    }
    if rec.projection.is_none() {
        if let Some(proj) = xml_util::attr_non_empty(node, "projection") {
            let lower = proj.to_ascii_lowercase();
            if lower.contains("parallel") || lower.contains("ortho") {
                rec.projection = Some(ViewpointProjectionKind::Orthographic);
            } else if lower.contains("perspective") {
                rec.projection = Some(ViewpointProjectionKind::Perspective);
            }
        }
    }

    if let Some(raw) =
        xml_util::attr_non_empty(node, "position").or_else(|| xml_util::attr_non_empty(node, "eye"))
    {
        rec.eye = parse_vec3_text(&raw);
    }
    if let Some(raw) = xml_util::attr_non_empty(node, "target")
        .or_else(|| xml_util::attr_non_empty(node, "lookAt"))
    {
        rec.target = parse_vec3_text(&raw);
    }
    if let Some(raw) = xml_util::attr_non_empty(node, "sight")
        .or_else(|| xml_util::attr_non_empty(node, "direction"))
    {
        rec.sight = parse_vec3_text(&raw);
    }
    if let Some(raw) =
        xml_util::attr_non_empty(node, "up").or_else(|| xml_util::attr_non_empty(node, "upVector"))
    {
        rec.up = parse_vec3_text(&raw);
    }

    if let Some(val) = parse_attr_f64(node, "angle")
        .or_else(|| parse_attr_f64(node, "fieldOfView"))
        .or_else(|| parse_attr_f64(node, "fov"))
    {
        let is_rad = xml_util::attr_non_empty(node, "angleUnit")
            .is_some_and(|u| u.eq_ignore_ascii_case("rad") || u.eq_ignore_ascii_case("radians"));
        if is_rad {
            rec.fov_rad = Some(val);
        } else {
            rec.fov_deg = Some(val);
        }
    }
    if let Some(val) = parse_attr_f64(node, "fovRad").or_else(|| parse_attr_f64(node, "angleRad")) {
        rec.fov_rad = Some(val);
    }
    if let Some(val) =
        parse_attr_f64(node, "height").or_else(|| parse_attr_f64(node, "parallelHeight"))
    {
        rec.ortho_height = Some(val);
    }
    if let Some(val) = parse_attr_f64(node, "zoom") {
        rec.zoom = Some(val);
    }
    if let Some(val) = parse_attr_f64(node, "targetDistance") {
        rec.target_distance = Some(val);
    }

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Position" | "Eye" | "Origin" => {
                rec.eye = parse_vec3_node(child).or(rec.eye);
            }
            "Target" | "LookAt" | "Center" => {
                rec.target = parse_vec3_node(child).or(rec.target);
            }
            "Sight" | "Direction" | "ViewDirection" => {
                rec.sight = parse_vec3_node(child).or(rec.sight);
            }
            "Up" | "UpVector" => {
                rec.up = parse_vec3_node(child).or(rec.up);
            }
            "Angle" | "FieldOfView" | "FOV" => {
                if let Some(val) = parse_scalar_node(child) {
                    let is_rad = xml_util::attr_non_empty(child, "unit").is_some_and(|u| {
                        u.eq_ignore_ascii_case("rad") || u.eq_ignore_ascii_case("radians")
                    });
                    if is_rad {
                        rec.fov_rad = Some(val);
                    } else {
                        rec.fov_deg = Some(val);
                    }
                }
            }
            "Height" | "ViewHeight" | "ParallelHeight" => {
                rec.ortho_height = parse_scalar_node(child).or(rec.ortho_height);
            }
            "Zoom" => {
                rec.zoom = parse_scalar_node(child).or(rec.zoom);
            }
            "TargetDistance" => {
                rec.target_distance = parse_scalar_node(child).or(rec.target_distance);
            }
            _ => {}
        }
    }

    if rec.eye.is_none() && rec.target.is_none() && rec.sight.is_none() {
        return None;
    }
    Some(rec)
}

pub(crate) fn lower_viewpoints(
    ctx: &DecodeContext<'_>,
    viewpoints: &[ViewpointRecord],
    root_def_id: Option<&ProductDefinitionId>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let mut used_keys = BTreeSet::new();
    let mut emitted_any = false;

    for (ordinal, vp) in viewpoints.iter().enumerate() {
        if ir.model.saved_views.len() >= MAX_SAVED_VIEWS {
            break;
        }
        let Some(camera) = build_camera(vp) else {
            continue;
        };
        let raw_key = vp.id.as_deref().unwrap_or("");
        let sanitized: String = raw_key
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
            .take(64)
            .collect();
        let base = if sanitized.is_empty() {
            format!("vp{ordinal}")
        } else {
            sanitized
        };
        let key = if used_keys.insert(base.clone()) {
            base
        } else {
            let fallback = format!("{base}_{ordinal}");
            used_keys.insert(fallback.clone());
            fallback
        };
        let id = SavedViewId::mint(format!("3dxml:model:saved_view#{key}"))
            .map_err(|err| CodecError::malformed(format!("invalid saved view id: {err}")))?;
        let home = !emitted_any;
        let mut view = SavedView::new(id, home);
        view.definition = root_def_id.cloned();
        view.name.clone_from(&vp.name);
        view.camera = Some(camera);
        ctx.charge_entities(1, "3DXML SavedView")?;
        ir.model.saved_views.push(view);
        emitted_any = true;
    }

    Ok(())
}

fn build_camera(vp: &ViewpointRecord) -> Option<ViewCamera> {
    let eye_arr = vp.eye?;
    let [ex, ey, ez] = eye_arr;
    let eye = FinitePoint3::new(Point3::new(ex, ey, ez))?;

    let target_arr = match (vp.target, vp.sight) {
        (Some(tgt), _) => tgt,
        (None, Some(sight)) => {
            let slen = vec_len(sight);
            if !slen.is_finite() || slen <= MIN_DIR_LEN {
                return None;
            }
            let dist = vp
                .target_distance
                .filter(|d| d.is_finite() && *d > MIN_DIR_LEN)
                .unwrap_or(DEFAULT_TARGET_DISTANCE);
            let [sx, sy, sz] = sight;
            [
                ex + (sx / slen) * dist,
                ey + (sy / slen) * dist,
                ez + (sz / slen) * dist,
            ]
        }
        (None, None) => return None,
    };

    let [tx, ty, tz] = target_arr;
    let target = FinitePoint3::new(Point3::new(tx, ty, tz))?;
    let raw_sight = [tx - ex, ty - ey, tz - ez];
    let sight_len = vec_len(raw_sight);
    if !sight_len.is_finite() || sight_len <= MIN_DIR_LEN {
        return None;
    }
    let [rsx, rsy, rsz] = raw_sight;
    let sight_dir = [rsx / sight_len, rsy / sight_len, rsz / sight_len];

    let up_seed = match vp.up {
        Some(u) => u,
        None => {
            let z = [0.0, 0.0, 1.0];
            if dot(z, sight_dir).abs() < 0.9 {
                z
            } else {
                [0.0, 1.0, 0.0]
            }
        }
    };
    let proj_len = dot(up_seed, sight_dir);
    let [ux, uy, uz] = up_seed;
    let [sdx, sdy, sdz] = sight_dir;
    let up_ortho = [
        ux - proj_len * sdx,
        uy - proj_len * sdy,
        uz - proj_len * sdz,
    ];
    if vec_len(up_ortho) <= MIN_UP_PERP_LEN {
        return None;
    }
    let [ox, oy, oz] = up_ortho;
    let up = UnitVector3::normalized(Vector3::new(ox, oy, oz))?;

    let proj_kind = vp.projection.unwrap_or_else(|| {
        if vp.ortho_height.is_some()
            || (vp.zoom.is_some() && vp.fov_deg.is_none() && vp.fov_rad.is_none())
        {
            ViewpointProjectionKind::Orthographic
        } else {
            ViewpointProjectionKind::Perspective
        }
    });

    let projection = match proj_kind {
        ViewpointProjectionKind::Perspective => {
            let fov_rad = vp
                .fov_rad
                .or_else(|| vp.fov_deg.map(f64::to_radians))
                .unwrap_or_else(|| DEFAULT_FOV_DEG.to_radians());
            ViewProjection::Perspective {
                field_of_view: InteriorAngle::new(fov_rad)?,
            }
        }
        ViewpointProjectionKind::Orthographic => {
            let height_val = vp
                .ortho_height
                .filter(|h| h.is_finite() && *h > 0.0)
                .or_else(|| {
                    vp.zoom
                        .filter(|z| z.is_finite() && *z > 0.0)
                        .map(|z| DEFAULT_ORTHO_HEIGHT / z)
                })
                .unwrap_or(DEFAULT_ORTHO_HEIGHT);
            ViewProjection::Orthographic {
                height: PositiveLength::new(height_val)?,
            }
        }
    };

    Some(ViewCamera {
        eye,
        target,
        up,
        projection,
    })
}

fn parse_vec3_node(node: Node<'_, '_>) -> Option<[f64; 3]> {
    if let (Some(x), Some(y), Some(z)) = (
        parse_attr_f64(node, "x"),
        parse_attr_f64(node, "y"),
        parse_attr_f64(node, "z"),
    ) {
        return Some([x, y, z]);
    }
    let text = xml_util::trimmed_text(node)?;
    parse_vec3_text(&text)
}

fn parse_vec3_text(text: &str) -> Option<[f64; 3]> {
    let mut values = [0.0_f64; 3];
    let mut iter = text
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|tok| !tok.is_empty());
    for slot in &mut values {
        let token = iter.next()?;
        let val: f64 = token.parse().ok()?;
        if !val.is_finite() {
            return None;
        }
        *slot = val;
    }
    if iter.next().is_some() {
        return None;
    }
    Some(values)
}

fn parse_attr_f64(node: Node<'_, '_>, name: &str) -> Option<f64> {
    xml_util::attr_non_empty(node, name)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn parse_scalar_node(node: Node<'_, '_>) -> Option<f64> {
    xml_util::attr_non_empty(node, "value")
        .or_else(|| xml_util::trimmed_text(node))?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    ax * bx + ay * by + az * bz
}

fn vec_len(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}
