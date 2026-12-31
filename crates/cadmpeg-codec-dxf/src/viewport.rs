// SPDX-License-Identifier: Apache-2.0
//! Camera construction and lowering for DXF `VIEWPORT` entities into neutral
//! `cadmpeg-ir` [`SavedView`] records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::ids::{ProductDefinitionId, SavedViewId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};

use crate::space;

/// Structured geometry and flags of a DXF `VIEWPORT` entity.
#[derive(Debug, Clone)]
pub(crate) struct ViewportData {
    pub(crate) viewport_id: i64,
    pub(crate) center: [f64; 3],
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) view_center: [f64; 2],
    pub(crate) view_dir: [f64; 3],
    pub(crate) view_target: [f64; 3],
    pub(crate) lens_length: f64,
    pub(crate) view_height: f64,
    pub(crate) view_twist_deg: f64,
    pub(crate) status_flags: i64,
    pub(crate) frozen_layers: Vec<String>,
}

/// Builds a [`SavedView`] for a model-view DXF `VIEWPORT` (`id != 1`).
///
/// Paper-space overall viewports (`id == 1`) return `None` cleanly without
/// emitting an error or unsupported-entity loss.
pub(crate) fn build_saved_view(
    id: SavedViewId,
    def_id: &ProductDefinitionId,
    vp: &ViewportData,
    mm_per_unit: f64,
) -> Option<SavedView> {
    if vp.viewport_id == 1 {
        return None;
    }
    if !vp.center[0].is_finite()
        || !vp.center[1].is_finite()
        || !vp.center[2].is_finite()
        || !vp.width.is_finite()
        || !vp.height.is_finite()
        || !vp.view_height.is_finite()
        || vp.view_height <= 0.0
    {
        return None;
    }
    let camera = build_camera(vp, mm_per_unit)?;
    let mut sv = SavedView::new(id, false);
    sv.definition = Some(def_id.clone());
    sv.name = Some(format!("VIEWPORT_{}", vp.viewport_id));
    sv.camera = Some(camera);
    Some(sv)
}

fn build_camera(vp: &ViewportData, mm_per_unit: f64) -> Option<ViewCamera> {
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return None;
    }
    let twist_rad = if vp.view_twist_deg.is_finite() {
        vp.view_twist_deg.to_radians()
    } else {
        0.0
    };
    let (z, x, up) = camera_basis(vp.view_dir, twist_rad)?;
    let up_unit = UnitVector3::normalized(Vector3::new(up[0], up[1], up[2]))?;
    let height_mm = vp.view_height * mm_per_unit;
    let height = PositiveLength::new(height_mm)?;
    let cx = if vp.view_center[0].is_finite() {
        vp.view_center[0]
    } else {
        0.0
    };
    let cy = if vp.view_center[1].is_finite() {
        vp.view_center[1]
    } else {
        0.0
    };
    let target = FinitePoint3::new(Point3::new(
        (vp.view_target[0] + cx * x[0] + cy * up[0]) * mm_per_unit,
        (vp.view_target[1] + cx * x[1] + cy * up[1]) * mm_per_unit,
        (vp.view_target[2] + cx * x[2] + cy * up[2]) * mm_per_unit,
    ))?;
    let perspective = (vp.status_flags & 0x01) != 0;
    let has_lens = vp.lens_length.is_finite() && vp.lens_length > 0.0;
    let dist = if perspective && has_lens {
        (height_mm * vp.lens_length / 24.0).max(height_mm)
    } else {
        height_mm.max(1.0)
    };
    let eye = FinitePoint3::new(Point3::new(
        target.get().x + z[0] * dist,
        target.get().y + z[1] * dist,
        target.get().z + z[2] * dist,
    ))?;
    let projection = if perspective && has_lens {
        let fov = 2.0 * (12.0 / vp.lens_length).portable_atan();
        InteriorAngle::new(fov).map_or(ViewProjection::Orthographic { height }, |field_of_view| {
            ViewProjection::Perspective { field_of_view }
        })
    } else {
        ViewProjection::Orthographic { height }
    };
    Some(ViewCamera {
        eye,
        target,
        up: up_unit,
        projection,
    })
}

/// Horizontal component threshold below which a view direction is treated as vertical.
const VERTICAL_VIEW_DIR_TOL: f64 = 1.0e-6;

/// Returns orthonormal camera axes `(z_to_eye, x_right, y_up)` with twist angle
/// applied counterclockwise around `z_to_eye`.
fn camera_basis(view_dir: [f64; 3], twist_rad: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let axis_z = space::normalize(view_dir)?;
    let world_up =
        if axis_z[0].abs() < VERTICAL_VIEW_DIR_TOL && axis_z[1].abs() < VERTICAL_VIEW_DIR_TOL {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
    let right0 = space::normalize(space::cross(world_up, axis_z))?;
    let up0 = space::normalize(space::cross(axis_z, right0))?;
    let (sin_t, cos_t) = twist_rad.portable_sin_cos();
    let axis_x = space::normalize([
        cos_t * right0[0] + sin_t * up0[0],
        cos_t * right0[1] + sin_t * up0[1],
        cos_t * right0[2] + sin_t * up0[2],
    ])?;
    let axis_y = space::normalize([
        -sin_t * right0[0] + cos_t * up0[0],
        -sin_t * right0[1] + cos_t * up0[1],
        -sin_t * right0[2] + cos_t * up0[2],
    ])?;
    Some((axis_z, axis_x, axis_y))
}
