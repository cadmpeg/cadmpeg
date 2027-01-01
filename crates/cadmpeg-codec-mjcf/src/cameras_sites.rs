// SPDX-License-Identifier: Apache-2.0
//! Lowering for MJCF `<camera>` saved views, `<site>` datum frames,
//! `<tendon><fixed>` couplings, `<contact>` filters, and `<sensor>` metadata.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::MjcfLossCode;
use crate::math::{self, Pose};
use crate::parse::{MjcfCamera, MjcfCameraMode, MjcfInertial, MjcfModel, MjcfSite};

const MM_PER_M: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
/// Default eye-to-target distance (metres) for cameras without a target body.
const DEFAULT_CAMERA_TARGET_DIST_M: f64 = 1.0;
/// Minimum eye-to-target distance (metres) accepted as non-degenerate.
const MIN_CAMERA_DIST_M: f64 = 1e-9;
/// Minimum projected up-vector norm before choosing a fallback axis.
const MIN_UP_NORM: f64 = 1e-9;

/// Lower all `<camera>` elements into CADIR `SavedView` records.
///
/// Follows the `MuJoCo` camera convention: local `-Z` is the view direction,
/// `+Y` is up, and `+X` is right. At most one view is marked `home`.
pub(crate) fn lower_cameras(
    model: &MjcfModel,
    resolved_inertials: &[Option<MjcfInertial>],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let body_index: BTreeMap<&str, usize> = model
        .bodies
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| b.name.as_deref().map(|n| (n, idx)))
        .collect();

    let mut home_assigned = false;

    for (cam_idx, cam) in model.cameras.iter().enumerate() {
        let label = cam
            .name
            .clone()
            .unwrap_or_else(|| format!("camera_{cam_idx}"));
        let Some(view_camera) =
            build_view_camera(cam, model, resolved_inertials, &body_index, losses, &label)
        else {
            continue;
        };
        let home = !home_assigned;
        home_assigned = true;

        let mut sv = SavedView::new(ids::saved_view(cam_idx, &label), home);
        sv.name = Some(label);
        sv.camera = Some(view_camera);
        ir.model.saved_views.push(sv);
    }
}

fn build_view_camera(
    cam: &MjcfCamera,
    model: &MjcfModel,
    resolved_inertials: &[Option<MjcfInertial>],
    body_index: &BTreeMap<&str, usize>,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> Option<ViewCamera> {
    let eye_m = cam.world_pose.pos;
    let forward_local = math::quat_rotate(cam.world_pose.quat, [0.0, 0.0, -1.0]);
    let up_hint = math::quat_rotate(cam.world_pose.quat, [0.0, 1.0, 0.0]);

    let (target_m, sight_dir) = match (cam.mode, cam.target.as_deref()) {
        (MjcfCameraMode::TargetBody | MjcfCameraMode::TargetBodyCom, Some(target_name)) => {
            let Some(&b_idx) = body_index.get(target_name) else {
                losses.push(MjcfLossCode::InvalidAttribute.note(format!(
                    "camera \"{label}\" target body \"{target_name}\" not found"
                )));
                return None;
            };
            let body = model.bodies.get(b_idx)?;
            let target_pos = if cam.mode == MjcfCameraMode::TargetBodyCom {
                if let Some(Some(inertial)) = resolved_inertials.get(b_idx) {
                    body.world_pose
                        .then(&Pose {
                            pos: inertial.center.pos,
                            quat: [1.0, 0.0, 0.0, 0.0],
                        })
                        .pos
                } else {
                    body.world_pose.pos
                }
            } else {
                body.world_pose.pos
            };
            let delta = math::vec_sub(target_pos, eye_m);
            let dist = math::vec_norm(delta);
            if !dist.is_finite() || dist <= MIN_CAMERA_DIST_M {
                losses.push(MjcfLossCode::InvalidAttribute.note(format!(
                    "camera \"{label}\" eye coincides with target body \"{target_name}\""
                )));
                return None;
            }
            (target_pos, math::vec_scale(delta, 1.0 / dist))
        }
        _ => {
            let fwd = math::vec_normalize(forward_local)?;
            let target_pos =
                math::vec_add(eye_m, math::vec_scale(fwd, DEFAULT_CAMERA_TARGET_DIST_M));
            (target_pos, fwd)
        }
    };

    let up_vec = orthonormal_up(sight_dir, up_hint)?;
    let eye = FinitePoint3::new(Point3::new(
        eye_m[0] * MM_PER_M,
        eye_m[1] * MM_PER_M,
        eye_m[2] * MM_PER_M,
    ))?;
    let target = FinitePoint3::new(Point3::new(
        target_m[0] * MM_PER_M,
        target_m[1] * MM_PER_M,
        target_m[2] * MM_PER_M,
    ))?;
    let up = UnitVector3::new(cadmpeg_ir::math::Vector3::new(
        up_vec[0], up_vec[1], up_vec[2],
    ))?;

    let projection = if cam.orthographic {
        let height_mm = cam.fovy_deg * MM_PER_M;
        let Some(height) = PositiveLength::new(height_mm) else {
            losses.push(MjcfLossCode::InvalidAttribute.note(format!(
                "camera \"{label}\" orthographic height \"{}\" is not positive",
                cam.fovy_deg
            )));
            return None;
        };
        ViewProjection::Orthographic { height }
    } else {
        let fov_rad = cam.fovy_deg.to_radians();
        let Some(field_of_view) = InteriorAngle::new(fov_rad) else {
            losses.push(MjcfLossCode::InvalidAttribute.note(format!(
                "camera \"{label}\" fovy=\"{}\" is outside (0, 180) degrees",
                cam.fovy_deg
            )));
            return None;
        };
        ViewProjection::Perspective { field_of_view }
    };

    Some(ViewCamera {
        eye,
        target,
        up,
        projection,
    })
}

fn orthonormal_up(sight: [f64; 3], hint: [f64; 3]) -> Option<[f64; 3]> {
    let candidates = [hint, [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
    for cand in candidates {
        let proj = math::vec_dot(cand, sight);
        let orth = math::vec_sub(cand, math::vec_scale(sight, proj));
        let n = math::vec_norm(orth);
        if n.is_finite() && n > MIN_UP_NORM {
            return Some(math::vec_scale(orth, 1.0 / n));
        }
    }
    None
}

/// Lower all `<site>` elements into CADIR `DatumElement::Frame` features.
pub(crate) fn lower_sites(
    model: &MjcfModel,
    root_id: &cadmpeg_ir::ids::ProductDefinitionId,
    ir: &mut CadIr,
) {
    if model.sites.is_empty() {
        return;
    }
    let codec = cadmpeg_ir::codec_id!("mjcf");
    let mut features = Vec::with_capacity(model.sites.len());
    for (idx, site) in model.sites.iter().enumerate() {
        let label = site.name.clone().unwrap_or_else(|| format!("site_{idx}"));
        let Some(frame) = frame_value_mm(&site.world_pose) else {
            continue;
        };
        let mut native_options = NativeOptions::new();
        let mut source_settings = NativeOptions::new();
        populate_site_options(
            site,
            model,
            &codec,
            &mut native_options,
            &mut source_settings,
        );

        let datum = Datum {
            native_options,
            source_settings,
            ..Datum::new(DatumElement::Frame(Construction::new(
                Vec::new(),
                Some(frame),
            )))
        };
        let fid = ids::feature(&format!("site_{idx}_{label}"));
        let mut feature = Feature::new(
            fid,
            FeatureDefinition::new(FeatureOperation::Datum(Box::new(datum))),
        );
        feature.name = Some(label);
        features.push(feature);
    }
    if !features.is_empty() {
        ir.add_scope_group(root_id, ids::container("sites"), features);
    }
}

fn frame_value_mm(pose: &Pose) -> Option<FrameValue> {
    let r = math::mat3_rows_from_quat(pose.quat);
    let rows = [
        [r[0][0], r[0][1], r[0][2], pose.pos[0] * MM_PER_M],
        [r[1][0], r[1][1], r[1][2], pose.pos[1] * MM_PER_M],
        [r[2][0], r[2][1], r[2][2], pose.pos[2] * MM_PER_M],
    ];
    let xform = cadmpeg_ir::transform::Transform::affine(rows)?;
    FrameValue::from_transform(&xform)
}

fn populate_site_options(
    site: &MjcfSite,
    model: &MjcfModel,
    codec: &cadmpeg_ir::design::names::CodecId,
    native_options: &mut NativeOptions,
    source_settings: &mut NativeOptions,
) {
    if let (Some(key), Some(val)) = (
        CodecName::new(codec, "type"),
        NonBlankString::new(site.site_type.clone()),
    ) {
        source_settings.insert(key, NativeOption::Text(Dimension::Literal(val)));
    }
    if let Some(key) = CodecName::new(codec, "group") {
        source_settings.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(site.group))),
        );
    }
    if !site.size.is_empty() {
        let size_vals: Vec<NativeOption> = site
            .size
            .iter()
            .filter_map(|&v| {
                FiniteReal::new(v * MM_PER_M).map(|r| NativeOption::Real(Dimension::Literal(r)))
            })
            .collect();
        if !size_vals.is_empty() {
            if let Some(key) = CodecName::new(codec, "size_mm") {
                source_settings.insert(key, NativeOption::List(size_vals));
            }
        }
    }
    if let Some(owner_idx) = site.owner_body {
        if let Some(body_name) = model.bodies.get(owner_idx).and_then(|b| b.name.as_deref()) {
            if let (Some(key), Some(val)) = (
                CodecName::new(codec, "body"),
                NonBlankString::new(body_name.to_owned()),
            ) {
                native_options.insert(key, NativeOption::Text(Dimension::Literal(val)));
            }
        }
    }
    if let Some(rgba) = site.rgba {
        let vals: Vec<NativeOption> = rgba
            .into_iter()
            .filter_map(|c| FiniteReal::new(c).map(|r| NativeOption::Real(Dimension::Literal(r))))
            .collect();
        if vals.len() == 4 {
            if let Some(key) = CodecName::new(codec, "rgba") {
                source_settings.insert(key, NativeOption::List(vals));
            }
        }
    }
    if let Some(mat) = &site.material {
        if let (Some(key), Some(val)) = (
            CodecName::new(codec, "material"),
            NonBlankString::new(mat.clone()),
        ) {
            source_settings.insert(key, NativeOption::Text(Dimension::Literal(val)));
        }
    }
}

/// Lower `<tendon><fixed>`, `<contact><exclude>` / `<pair>`, and `<sensor>`
/// entries into structured `SourceAttribute` records on `AttributeTarget::Document`.
pub(crate) fn lower_structured_attributes(model: &MjcfModel, ir: &mut CadIr) {
    let mut push_attr = |tag: String, name: String, values: Vec<Option<AttributeValue>>| {
        let mut attr =
            SourceAttribute::new(ids::attribute(&tag), AttributeTarget::Document.into(), name);
        attr.values = values;
        ir.model.attributes.push(attr);
    };

    for (idx, tendon) in model.fixed_tendons.iter().enumerate() {
        let label = tendon
            .name
            .clone()
            .unwrap_or_else(|| format!("tendon_{idx}"));
        let mut values = Vec::new();
        values.push(Some(AttributeValue::String(label.clone())));
        for term in &tendon.joints {
            values.push(Some(AttributeValue::Reference(term.joint.clone())));
            values.push(AttributeValue::float(term.coef));
        }
        push_attr(
            format!("tendon_fixed_{idx}"),
            "mjcf:tendon:fixed".to_owned(),
            values,
        );
        if tendon.range.is_some() || tendon.stiffness.is_some() || tendon.damping.is_some() {
            let mut params = Vec::new();
            params.push(Some(AttributeValue::String(label)));
            if let Some([lo, hi]) = tendon.range {
                params.push(Some(AttributeValue::String("range".to_owned())));
                params.push(AttributeValue::float(lo));
                params.push(AttributeValue::float(hi));
            }
            if let Some(k) = tendon.stiffness {
                params.push(Some(AttributeValue::String("stiffness".to_owned())));
                params.push(AttributeValue::float(k));
            }
            if let Some(d) = tendon.damping {
                params.push(Some(AttributeValue::String("damping".to_owned())));
                params.push(AttributeValue::float(d));
            }
            push_attr(
                format!("tendon_fixed_params_{idx}"),
                "mjcf:tendon:fixed:params".to_owned(),
                params,
            );
        }
    }

    for (idx, ex) in model.contact_excludes.iter().enumerate() {
        let mut values = vec![
            Some(AttributeValue::Reference(ex.body1.clone())),
            Some(AttributeValue::Reference(ex.body2.clone())),
        ];
        if let Some(name) = &ex.name {
            values.push(Some(AttributeValue::String(name.clone())));
        }
        push_attr(
            format!("contact_exclude_{idx}"),
            "mjcf:contact:exclude".to_owned(),
            values,
        );
    }

    for (idx, pair) in model.contact_pairs.iter().enumerate() {
        let mut values = vec![
            Some(AttributeValue::Reference(pair.geom1.clone())),
            Some(AttributeValue::Reference(pair.geom2.clone())),
        ];
        for (k, v) in &pair.extras {
            values.push(Some(AttributeValue::String(k.clone())));
            values.push(Some(AttributeValue::String(v.clone())));
        }
        push_attr(
            format!("contact_pair_{idx}"),
            "mjcf:contact:pair".to_owned(),
            values,
        );
    }

    for (idx, sensor) in model.sensors.iter().enumerate() {
        let mut values = Vec::new();
        if let Some(name) = &sensor.name {
            values.push(Some(AttributeValue::String(name.clone())));
        }
        for (k, v) in &sensor.attrs {
            values.push(Some(AttributeValue::String(k.clone())));
            values.push(Some(AttributeValue::String(v.clone())));
        }
        push_attr(
            format!("sensor_{idx}"),
            format!("mjcf:sensor:{}", sensor.kind),
            values,
        );
    }
}
