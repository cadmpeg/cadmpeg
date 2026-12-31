// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX `Camera` `NodeAttribute` lowering into neutral CADIR `SavedView`
//! records with composed world transforms and orthonormalized camera basis.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{ProductDefinitionId, SavedViewId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};
use cadmpeg_ir::CadIr;

use crate::ast::{FbxNode, FbxProperty};
use crate::loss::FbxLossCode;
use crate::xform::mul4;

/// Maximum number of cameras lowered into CADIR `SavedView` records.
// resource-cap: MAX_FBX_CAMERAS = 2
pub(crate) const MAX_FBX_CAMERAS: usize = 1_024;

/// Maximum depth walked when composing parent model world transforms for a camera.
// resource-cap: MAX_CAMERA_PARENT_DEPTH = 2
const MAX_CAMERA_PARENT_DEPTH: usize = 256;

/// Millimeters per inch for `FilmWidth` / `FilmHeight` conversion.
const INCH_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;

/// Default full-frame vertical sensor height (mm) when `FocalLength` is specified alone.
const DEFAULT_SENSOR_HEIGHT_MM: f64 = 24.0;

/// Default vertical perspective field of view (degrees) when unspecified.
const DEFAULT_PERSPECTIVE_FOV_DEG: f64 = 45.0;

/// Parsed FBX `Camera` `NodeAttribute`.
#[derive(Debug, Clone)]
pub(crate) struct FbxCameraAttr {
    pub(crate) fbx_id: i64,
    pub(crate) name: String,
    pub(crate) position: [f64; 3],
    pub(crate) up_vector: [f64; 3],
    pub(crate) interest_position: [f64; 3],
    /// `0` = Perspective, `1` = Orthographic.
    pub(crate) projection_type: i32,
    /// `0` = Vertical, `1` = Horizontal, `2` = `FocalLength`, `3` = `HorizAndVert`.
    pub(crate) aperture_mode: i32,
    pub(crate) field_of_view: Option<f64>,
    pub(crate) field_of_view_x: Option<f64>,
    pub(crate) field_of_view_y: Option<f64>,
    pub(crate) focal_length_mm: Option<f64>,
    pub(crate) film_aspect_ratio: Option<f64>,
    pub(crate) film_width_in: Option<f64>,
    pub(crate) film_height_in: Option<f64>,
    pub(crate) ortho_zoom: Option<f64>,
}

/// Extracts an [`FbxCameraAttr`] from a `NodeAttribute` node with subclass `Camera`.
pub(crate) fn extract_camera_attr(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
    find_prop: impl for<'a> Fn(&'a FbxNode, &str) -> Option<&'a [FbxProperty]>,
) -> FbxCameraAttr {
    let vec3 = |prop: &str| {
        find_prop(node, prop)
            .and_then(|vals| {
                if vals.len() >= 3 {
                    Some([vals[0].as_f64()?, vals[1].as_f64()?, vals[2].as_f64()?])
                } else {
                    None
                }
            })
            .or_else(|| {
                let c = node.child(prop)?;
                if c.properties.len() >= 3 {
                    Some([
                        c.properties[0].as_f64()?,
                        c.properties[1].as_f64()?,
                        c.properties[2].as_f64()?,
                    ])
                } else {
                    None
                }
            })
    };
    let scalar = |prop: &str| {
        find_prop(node, prop)
            .and_then(|vals| vals.first())
            .and_then(FbxProperty::as_f64)
            .or_else(|| {
                node.child(prop)
                    .and_then(|n| n.properties.first())
                    .and_then(FbxProperty::as_f64)
            })
    };
    let int_prop = |prop: &str| {
        find_prop(node, prop)
            .and_then(|vals| vals.first())
            .and_then(FbxProperty::as_i64)
            .and_then(|v| i32::try_from(v).ok())
            .or_else(|| {
                node.child(prop)
                    .and_then(|n| n.properties.first())
                    .and_then(FbxProperty::as_i64)
                    .and_then(|v| i32::try_from(v).ok())
            })
    };

    let aspect_w = scalar("AspectWidth");
    let aspect_h = scalar("AspectHeight");
    let derived_aspect = match (aspect_w, aspect_h) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => Some(w / h),
        _ => None,
    };

    FbxCameraAttr {
        fbx_id,
        name,
        position: vec3("Position").unwrap_or([0.0, 0.0, 0.0]),
        up_vector: vec3("UpVector").unwrap_or([0.0, 1.0, 0.0]),
        interest_position: vec3("InterestPosition").unwrap_or([0.0, 0.0, -1.0]),
        projection_type: int_prop("CameraProjectionType").unwrap_or(0),
        aperture_mode: int_prop("ApertureMode").unwrap_or(0),
        field_of_view: scalar("FieldOfView"),
        field_of_view_x: scalar("FieldOfViewX"),
        field_of_view_y: scalar("FieldOfViewY"),
        focal_length_mm: scalar("FocalLength"),
        film_aspect_ratio: scalar("FilmAspectRatio").or(derived_aspect),
        film_width_in: scalar("FilmWidth"),
        film_height_in: scalar("FilmHeight"),
        ortho_zoom: scalar("OrthoZoom"),
    }
}

/// Inputs for lowering FBX cameras into CADIR `SavedView` records.
pub(crate) struct CameraScene<'a> {
    pub(crate) cameras: &'a [FbxCameraAttr],
    pub(crate) model_world_rows: &'a BTreeMap<i64, [[f64; 4]; 3]>,
    pub(crate) model_names: &'a BTreeMap<i64, String>,
    pub(crate) attr_to_model: &'a BTreeMap<i64, i64>,
    pub(crate) camera_look_at_target: &'a BTreeMap<i64, i64>,
    pub(crate) scale_to_mm: f64,
    pub(crate) root_def_id: &'a ProductDefinitionId,
}

fn identity4() -> [[f64; 4]; 3] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

fn apply_point(m: &[[f64; 4]; 3], p: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3],
        m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3],
        m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3],
    ]
}

fn apply_vec(m: &[[f64; 4]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Composes world transforms for every model in `local_rows` using `parent_of`
/// with explicit cycle and depth guards.
pub(crate) fn compose_world_transforms(
    local_rows: &BTreeMap<i64, [[f64; 4]; 3]>,
    parent_of: &BTreeMap<i64, i64>,
) -> BTreeMap<i64, [[f64; 4]; 3]> {
    let mut world = BTreeMap::new();
    for &id in local_rows.keys() {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let mut cur = id;
        while cur != 0 && seen.insert(cur) && chain.len() < MAX_CAMERA_PARENT_DEPTH {
            chain.push(cur);
            match parent_of.get(&cur) {
                Some(&p) if p != 0 => cur = p,
                _ => break,
            }
        }
        let mut acc = identity4();
        for node_id in chain.into_iter().rev() {
            if let Some(m) = local_rows.get(&node_id) {
                acc = mul4(&acc, m);
            }
        }
        world.insert(id, acc);
    }
    world
}

fn compute_perspective_fov_rad(cam: &FbxCameraAttr) -> Option<InteriorAngle> {
    let aspect = cam
        .film_aspect_ratio
        .filter(|&a| a.is_finite() && a > 0.0)
        .or_else(|| match (cam.film_width_in, cam.film_height_in) {
            (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
                Some(w / h)
            }
            _ => None,
        })
        .unwrap_or(1.0);

    let fov_rad = if let Some(fov_y_deg) = cam.field_of_view_y.filter(|&v| v.is_finite() && v > 0.0)
    {
        fov_y_deg.to_radians()
    } else if cam.aperture_mode == 1 {
        let fov_x_deg = cam
            .field_of_view_x
            .or(cam.field_of_view)
            .filter(|&v| v.is_finite() && v > 0.0 && v < 180.0)?;
        2.0 * ((0.5 * fov_x_deg.to_radians()).tan() / aspect).atan()
    } else if let Some(fov_deg) = cam.field_of_view.filter(|&v| v.is_finite() && v > 0.0) {
        fov_deg.to_radians()
    } else if let Some(fov_x_deg) = cam
        .field_of_view_x
        .filter(|&v| v.is_finite() && v > 0.0 && v < 180.0)
    {
        2.0 * ((0.5 * fov_x_deg.to_radians()).tan() / aspect).atan()
    } else if let Some(focal_mm) = cam.focal_length_mm.filter(|&f| f.is_finite() && f > 0.0) {
        let sensor_h_mm = cam
            .film_height_in
            .filter(|&h| h.is_finite() && h > 0.0)
            .map(|h| h * INCH_TO_MM)
            .or_else(|| {
                cam.film_width_in
                    .filter(|&w| w.is_finite() && w > 0.0)
                    .map(|w| w * INCH_TO_MM / aspect)
            })
            .unwrap_or(DEFAULT_SENSOR_HEIGHT_MM);
        2.0 * (sensor_h_mm / (2.0 * focal_mm)).atan()
    } else {
        DEFAULT_PERSPECTIVE_FOV_DEG.to_radians()
    };

    InteriorAngle::new(fov_rad)
}

fn orthonormal_up(sight_dir: [f64; 3], raw_up: [f64; 3]) -> Option<UnitVector3> {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let norm_vec = |v: [f64; 3]| -> Option<[f64; 3]> {
        let len_sq = dot(v, v);
        if !len_sq.is_finite() || len_sq <= 1e-24 {
            return None;
        }
        let inv = 1.0 / len_sq.sqrt();
        Some([v[0] * inv, v[1] * inv, v[2] * inv])
    };

    let candidate = norm_vec(raw_up).unwrap_or([0.0, 1.0, 0.0]);
    let proj = dot(candidate, sight_dir);
    let perp = [
        candidate[0] - proj * sight_dir[0],
        candidate[1] - proj * sight_dir[1],
        candidate[2] - proj * sight_dir[2],
    ];
    let unit = norm_vec(perp).or_else(|| {
        let fallback = if sight_dir[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let fp = dot(fallback, sight_dir);
        norm_vec([
            fallback[0] - fp * sight_dir[0],
            fallback[1] - fp * sight_dir[1],
            fallback[2] - fp * sight_dir[2],
        ])
    })?;
    UnitVector3::new(Vector3::new(unit[0], unit[1], unit[2]))
}

/// Lowers parsed FBX `Camera` attributes into neutral CADIR [`SavedView`] records.
///
/// Returns the number of cameras successfully lowered.
pub(crate) fn lower_cameras(
    ctx: &DecodeContext<'_>,
    scene: &CameraScene<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    let mut emitted = 0_usize;
    for (cam_idx, cam) in scene.cameras.iter().enumerate() {
        let model_id = scene.attr_to_model.get(&cam.fbx_id).copied();
        let world = model_id
            .and_then(|mid| scene.model_world_rows.get(&mid))
            .copied()
            .unwrap_or_else(identity4);

        let local_eye = [
            cam.position[0] * scene.scale_to_mm,
            cam.position[1] * scene.scale_to_mm,
            cam.position[2] * scene.scale_to_mm,
        ];
        let eye_raw = apply_point(&world, local_eye);

        let look_at_target = model_id
            .and_then(|mid| scene.camera_look_at_target.get(&mid))
            .and_then(|tid| scene.model_world_rows.get(tid))
            .map(|m| [m[0][3], m[1][3], m[2][3]]);

        let target_raw = if let Some(tgt) = look_at_target {
            tgt
        } else {
            let local_interest = [
                cam.interest_position[0] * scene.scale_to_mm,
                cam.interest_position[1] * scene.scale_to_mm,
                cam.interest_position[2] * scene.scale_to_mm,
            ];
            apply_point(&world, local_interest)
        };

        let (Some(eye), Some(target)) = (
            FinitePoint3::new(Point3::new(eye_raw[0], eye_raw[1], eye_raw[2])),
            FinitePoint3::new(Point3::new(target_raw[0], target_raw[1], target_raw[2])),
        ) else {
            losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
                "FBX Camera `{}` (id {}) produced non-finite eye or target coordinates",
                cam.name, cam.fbx_id
            )));
            continue;
        };

        let sight = [
            target_raw[0] - eye_raw[0],
            target_raw[1] - eye_raw[1],
            target_raw[2] - eye_raw[2],
        ];
        let sight_len_sq = sight[0] * sight[0] + sight[1] * sight[1] + sight[2] * sight[2];
        if !sight_len_sq.is_finite() || sight_len_sq <= 1e-18 {
            losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
                "FBX Camera `{}` (id {}) eye and target coincide",
                cam.name, cam.fbx_id
            )));
            continue;
        }
        let inv_sight = 1.0 / sight_len_sq.sqrt();
        let sight_dir = [
            sight[0] * inv_sight,
            sight[1] * inv_sight,
            sight[2] * inv_sight,
        ];

        let raw_up = apply_vec(&world, cam.up_vector);
        let Some(up) = orthonormal_up(sight_dir, raw_up) else {
            losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
                "FBX Camera `{}` (id {}) up direction could not be orthonormalized",
                cam.name, cam.fbx_id
            )));
            continue;
        };

        let projection = match cam.projection_type {
            0 => {
                let Some(field_of_view) = compute_perspective_fov_rad(cam) else {
                    losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
                        "FBX Camera `{}` (id {}) has invalid perspective FOV parameters",
                        cam.name, cam.fbx_id
                    )));
                    continue;
                };
                ViewProjection::Perspective { field_of_view }
            }
            1 => {
                let Some(height) = cam
                    .ortho_zoom
                    .map(|z| z * scene.scale_to_mm)
                    .and_then(PositiveLength::new)
                else {
                    losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
                        "FBX Camera `{}` (id {}) has invalid orthographic OrthoZoom",
                        cam.name, cam.fbx_id
                    )));
                    continue;
                };
                ViewProjection::Orthographic { height }
            }
            other => {
                losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
                    "FBX Camera `{}` (id {}) uses unsupported CameraProjectionType {other}",
                    cam.name, cam.fbx_id
                )));
                continue;
            }
        };

        let view_id = SavedViewId::mint(format!("fbx:model:saved-view#cam-{cam_idx}"))
            .map_err(|err| CodecError::malformed(format_args!("fbx saved view id: {err}")))?;
        let display_name = model_id
            .and_then(|mid| scene.model_names.get(&mid))
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .or_else(|| (!cam.name.trim().is_empty()).then_some(cam.name.clone()));

        let mut view = SavedView::new(view_id, emitted == 0);
        view.definition = Some(scene.root_def_id.clone());
        view.name = display_name;
        view.camera = Some(ViewCamera {
            eye,
            target,
            up,
            projection,
        });

        ctx.charge_entities(1, "FBX camera saved view")?;
        ir.model.saved_views.push(view);
        emitted = emitted
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("FBX camera count overflowed"))?;
    }
    Ok(emitted)
}
