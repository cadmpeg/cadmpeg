// SPDX-License-Identifier: Apache-2.0
//! ISO 23952 `<ViewSet>` saved view parsing and neutral CADIR `SavedView`
//! lowering.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::xml::parse_xml_bool;
use std::collections::BTreeSet;
use std::f64::consts::PI;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};
use cadmpeg_ir::CadIr;
use roxmltree::Node;

use crate::ids;
use crate::xml_util::{parse_finite_f64, parse_vec3, resolve_angular_rad_per_unit, trimmed_text};

// resource-cap: MAX_SAVED_VIEWS = 4
const MAX_SAVED_VIEWS: usize = 4_096;

const CAMERA_EPS: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QifProjectionKind {
    Orthographic,
    Perspective,
}

/// Raw parsed QIF `<SavedView>` or `<View>` entry.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifSavedView {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) home: bool,
    pub(crate) eye: Option<[f64; 3]>,
    pub(crate) target: Option<[f64; 3]>,
    pub(crate) direction: Option<[f64; 3]>,
    pub(crate) up: Option<[f64; 3]>,
    pub(crate) scale: Option<f64>,
    pub(crate) fov: Option<f64>,
    pub(crate) fov_unit: Option<String>,
    pub(crate) projection: Option<QifProjectionKind>,
}

/// Parses a `<ViewSet>` element containing `<SavedView>` and/or `<View>` children.
pub(crate) fn parse_view_set(node: Node<'_, '_>, out: &mut Vec<QifSavedView>, capped: &mut bool) {
    let mut fallback_id: u64 = 0;
    for child in node.children().filter(Node::is_element) {
        if !matches!(child.tag_name().name(), "SavedView" | "View") {
            continue;
        }
        if out.len() >= MAX_SAVED_VIEWS {
            *capped = true;
            break;
        }
        if let Some(next) = fallback_id.checked_add(1) {
            fallback_id = next;
        }
        let id = child
            .attribute("id")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(fallback_id);
        let mut view = QifSavedView {
            id,
            ..QifSavedView::default()
        };
        if let Some(home_attr) = child.attribute("home").and_then(parse_xml_bool) {
            view.home = home_attr;
        }
        parse_view_fields(child, &mut view);
        out.push(view);
    }
}

fn parse_view_fields(node: Node<'_, '_>, view: &mut QifSavedView) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Name" => {
                if let Some(name) = trimmed_text(child) {
                    view.name = Some(name);
                }
            }
            "Home" | "IsHome" => {
                if let Some(val) = trimmed_text(child).and_then(|s| parse_xml_bool(&s)) {
                    view.home = val;
                }
            }
            "Camera" => parse_camera_fields(child, view),
            _ => apply_camera_field(child, view),
        }
    }
}

fn parse_camera_fields(node: Node<'_, '_>, view: &mut QifSavedView) {
    if let Some(kind) = node
        .attribute("projection")
        .or_else(|| node.attribute("type"))
        .and_then(parse_projection_kind)
    {
        view.projection = Some(kind);
    }
    for child in node.children().filter(Node::is_element) {
        apply_camera_field(child, view);
    }
}

fn apply_camera_field(child: Node<'_, '_>, view: &mut QifSavedView) {
    match child.tag_name().name() {
        "Eye" | "Location" | "Position" | "CameraPosition" => {
            view.eye = parse_vec3_or_xyz(child);
        }
        "Target" | "LookAt" | "Center" => {
            view.target = parse_vec3_or_xyz(child);
        }
        "Direction" | "ViewDirection" | "SightDirection" => {
            view.direction = parse_vec3_or_xyz(child);
        }
        "Up" | "UpDirection" | "UpVector" => {
            view.up = parse_vec3_or_xyz(child);
        }
        "Scale" | "Height" | "OrthoHeight" | "ParallelScale" => {
            if let Some(val) = trimmed_text(child)
                .and_then(|s| parse_finite_f64(&s))
                .filter(|&v| v > 0.0)
            {
                view.scale = Some(val);
            }
        }
        "Fov" | "FieldOfView" | "FOV" => {
            if let Some(val) = trimmed_text(child)
                .and_then(|s| parse_finite_f64(&s))
                .filter(|&v| v > 0.0)
            {
                view.fov = Some(val);
                view.fov_unit = child
                    .attribute("unit")
                    .or_else(|| child.attribute("angularUnit"))
                    .map(|s| s.trim().to_owned());
            }
        }
        "Projection" | "ProjectionType" => {
            if let Some(kind) = trimmed_text(child).and_then(|s| parse_projection_kind(&s)) {
                view.projection = Some(kind);
            } else if let Some(nested) = child
                .children()
                .filter(Node::is_element)
                .find_map(|c| parse_projection_kind(c.tag_name().name()))
            {
                view.projection = Some(nested);
            }
        }
        "Orthographic" => {
            view.projection = Some(QifProjectionKind::Orthographic);
            if let Some(val) = trimmed_text(child)
                .and_then(|s| parse_finite_f64(&s))
                .filter(|&v| v > 0.0)
            {
                view.scale = Some(val);
            }
        }
        "Perspective" => {
            view.projection = Some(QifProjectionKind::Perspective);
            if let Some(val) = trimmed_text(child)
                .and_then(|s| parse_finite_f64(&s))
                .filter(|&v| v > 0.0)
            {
                view.fov = Some(val);
            }
        }
        _ => {}
    }
}

fn parse_projection_kind(raw: &str) -> Option<QifProjectionKind> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("ortho") || lower.contains("parallel") {
        Some(QifProjectionKind::Orthographic)
    } else if lower.contains("persp") {
        Some(QifProjectionKind::Perspective)
    } else {
        None
    }
}

fn parse_vec3_or_xyz(node: Node<'_, '_>) -> Option<[f64; 3]> {
    if let Some(xyz) = node
        .children()
        .filter(Node::is_element)
        .find(|c| c.tag_name().name() == "XYZ")
    {
        return parse_vec3(xyz.text().unwrap_or(""));
    }
    parse_vec3(node.text().unwrap_or(""))
}

/// Lowers parsed `<ViewSet>` entries into neutral CADIR `SavedView` records.
pub(crate) fn lower_saved_views(
    views: &[QifSavedView],
    mm_per_unit: f64,
    angular_rad_per_unit: Option<f64>,
    ir: &mut CadIr,
) {
    if views.is_empty() {
        return;
    }

    let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
    let mut emitted_home = false;

    for raw in views {
        let Some(id_key) = allocate_unique_id(raw.id, &mut seen_ids) else {
            continue;
        };
        let camera = build_camera(raw, mm_per_unit, angular_rad_per_unit);
        if camera.is_none() && raw.name.is_none() {
            continue;
        }
        let home = if raw.home && !emitted_home {
            emitted_home = true;
            true
        } else {
            false
        };
        let saved = SavedView {
            name: raw.name.clone(),
            camera,
            ..SavedView::new(ids::saved_view(id_key), home)
        };
        ir.model.saved_views.push(saved);
    }
}

fn allocate_unique_id(preferred: u64, seen: &mut BTreeSet<u64>) -> Option<u64> {
    if seen.insert(preferred) {
        return Some(preferred);
    }
    let mut candidate = preferred.checked_add(1)?;
    for _ in 0..MAX_SAVED_VIEWS {
        if seen.insert(candidate) {
            return Some(candidate);
        }
        candidate = candidate.checked_add(1)?;
    }
    None
}

fn build_camera(
    raw: &QifSavedView,
    mm_per_unit: f64,
    angular_rad_per_unit: Option<f64>,
) -> Option<ViewCamera> {
    let eye_raw = raw.eye?;
    let up_raw = raw.up?;

    let target_raw = if let Some(t) = raw.target {
        t
    } else {
        let d = raw.direction?;
        let len = vec3_norm(d);
        if !len.is_finite() || len <= CAMERA_EPS {
            return None;
        }
        let dist = raw.scale.unwrap_or(1.0);
        [
            eye_raw[0] + (d[0] / len) * dist,
            eye_raw[1] + (d[1] / len) * dist,
            eye_raw[2] + (d[2] / len) * dist,
        ]
    };

    let eye = FinitePoint3::new(Point3::new(
        eye_raw[0] * mm_per_unit,
        eye_raw[1] * mm_per_unit,
        eye_raw[2] * mm_per_unit,
    ))?;
    let target = FinitePoint3::new(Point3::new(
        target_raw[0] * mm_per_unit,
        target_raw[1] * mm_per_unit,
        target_raw[2] * mm_per_unit,
    ))?;

    let sight = [
        target.get().x - eye.get().x,
        target.get().y - eye.get().y,
        target.get().z - eye.get().z,
    ];
    let sight_len = vec3_norm(sight);
    if !sight_len.is_finite() || sight_len <= CAMERA_EPS {
        return None;
    }
    let sight_unit = [
        sight[0] / sight_len,
        sight[1] / sight_len,
        sight[2] / sight_len,
    ];

    // Project `up` orthogonal to line of sight so `cadmpeg-check`'s camera
    // orthogonality rule passes cleanly even for slightly skewed source inputs.
    let dot = up_raw[0] * sight_unit[0] + up_raw[1] * sight_unit[1] + up_raw[2] * sight_unit[2];
    let ortho_up = [
        up_raw[0] - sight_unit[0] * dot,
        up_raw[1] - sight_unit[1] * dot,
        up_raw[2] - sight_unit[2] * dot,
    ];
    let up_len = vec3_norm(ortho_up);
    if !up_len.is_finite() || up_len <= CAMERA_EPS {
        return None;
    }
    let up = UnitVector3::new(Vector3::new(
        ortho_up[0] / up_len,
        ortho_up[1] / up_len,
        ortho_up[2] / up_len,
    ))?;

    let proj_kind = raw.projection.unwrap_or_else(|| {
        if raw.fov.is_some() {
            QifProjectionKind::Perspective
        } else {
            QifProjectionKind::Orthographic
        }
    });

    let projection = match proj_kind {
        QifProjectionKind::Perspective => {
            let fov_raw = raw.fov?;
            let rad_per_unit = raw
                .fov_unit
                .as_deref()
                .and_then(|u| resolve_angular_rad_per_unit(None, Some(u), None))
                .or(angular_rad_per_unit)
                .unwrap_or(1.0);
            let fov_rad = fov_raw * rad_per_unit;
            if !(fov_rad.is_finite() && fov_rad > 0.0 && fov_rad < PI) {
                return None;
            }
            ViewProjection::Perspective {
                field_of_view: InteriorAngle::new(fov_rad)?,
            }
        }
        QifProjectionKind::Orthographic => {
            let height_raw = raw.scale?;
            let height_mm = height_raw * mm_per_unit;
            ViewProjection::Orthographic {
                height: PositiveLength::new(height_mm)?,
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

fn vec3_norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
