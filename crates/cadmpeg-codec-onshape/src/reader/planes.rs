// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_ir::scalar::Length;
use serde_json::Value;

use super::history::{History, OffsetPlane, Staged};
use super::operation::Operation;
use super::refusal::{Cause, Reading, Refusal};
use super::{features, sketch, topology, Mapping};

const MATRIX_PERPENDICULAR_TOLERANCE: f64 = 64.0 * f64::EPSILON;
const MATRIX_ROTATION_TOLERANCE: f64 = 64.0 * f64::EPSILON;

pub(super) fn map(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
    staged: &mut Staged,
) -> Reading<Operation> {
    if let Some(reason) = unsupported(feature)? {
        return Err(Refusal::form(reason));
    }
    if features::value(feature, "cplaneType") != Some("OFFSET") {
        return Ok(Operation::StoredGeometry);
    }
    let source = json!({"parameters":[{
        "parameterId":"sketchPlane", "queries":features::queries(feature,"entities")?
    }]});
    let distance = features::quantity(features::parameter(feature, "offset")?, false, history)?;
    let distance = if features::enabled(feature, "oppositeDirection")? {
        -distance
    } else {
        distance
    };
    let native = super::text(feature, "featureId")?;
    let face_supported = std::cell::Cell::new(false);
    let frame = sketch::frame(
        &source,
        &|face| {
            let support = inputs.load(ordinal, feature)?.face_frame(face)?;
            let stored = inputs
                .plane_sketch_attachment(native)?
                .ok_or_else(|| Refusal::form(FACE_ORIENTATION_UNPROVEN))?;
            face_supported.set(true);
            face_support(&support, &stored, distance)
        },
        &|native| Ok(history.plane(native)?.json()),
    )?;
    let plane = OffsetPlane {
        support: sketch::SketchFrame::from_json(&frame)?,
        distance: Length::new(distance).ok_or("the plane offset is not finite")?,
        axis_assumed: face_supported.get(),
    };
    staged.plane = Some(plane);
    Ok(Operation::OffsetPlane)
}

const SUPPORT_NORMAL_TOLERANCE: f64 = 1e-9;
const SUPPORT_OFFSET_TOLERANCE_MM: f64 = 1e-6;

/// The support frame of an offset plane on a planar face. The stored normal of a sketch on
/// the offset plane is the support normal when the plane lies at the signed offset along it
/// from the face. The sketch's stored x axis can be rotated in the plane, so it is only the
/// assumed in-plane axis of the support.
fn face_support(support: &Value, stored: &Value, distance: f64) -> Reading<Value> {
    let unproven = || Refusal::form(FACE_ORIENTATION_UNPROVEN);
    let frame = sketch::stored_attachment(stored)?;
    let read = |row: &Value, key: &str| {
        topology::vector(row.get(key).ok_or("an attachment datum is missing")?, 1.0)
    };
    let (origin, normal) = (read(&frame, "origin")?, read(&frame, "normal")?);
    let (face_origin, face_normal) = (read(support, "origin")?, read(support, "normal")?);
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    if (dot(normal, face_normal).abs() - 1.0).abs() > SUPPORT_NORMAL_TOLERANCE {
        return Err(unproven());
    }
    let along = dot(topology::sub(origin, face_origin), normal);
    if (along - distance).abs() > SUPPORT_OFFSET_TOLERANCE_MM {
        return Err(unproven());
    }
    Ok(json!({
        "origin": topology::point(face_origin),
        "normal": topology::point(normal),
        "u_axis": frame.get("u_axis").ok_or("the stored sketch x axis is missing")?,
    }))
}

/// The assumption a face-supported offset plane states about its in-plane axis.
pub(super) const FACE_AXIS_ASSUMED: &str = "the in-plane axis of an offset plane on a planar face is taken from the stored x axis of a sketch on the plane (ONSHAPE-009)";

const FACE_ORIENTATION_UNPROVEN: &str = "the offset support face orientation and in-plane axis need a stored attachment proof (ONSHAPE-009)";

fn unsupported(feature: &Value) -> Reading<Option<String>> {
    if !matches!(
        features::value(feature, "cplaneType"),
        Some("OFFSET" | "PLANE_POINT" | "LINE_POINT" | "THREE_POINT" | "MID_PLANE" | "CURVE_POINT")
    ) {
        let kind = features::value(feature, "cplaneType").unwrap_or("<missing>");
        return Ok(Some(format!(
            "cplaneType {kind}: the definition inputs and oriented in-plane frame are unresolved"
        )));
    }
    for (key, reason) in [
        (
            "flipNormal",
            "flipNormal reverses the constructed normal (ONSHAPE-008)",
        ),
        (
            "flipAlignment",
            "flipAlignment changes the stored u_axis (ONSHAPE-008)",
        ),
    ] {
        if features::enabled(feature, key)? {
            return Ok(Some(reason.to_owned()));
        }
    }
    Ok(None)
}

pub(super) fn loss_code(feature: &Value, cause: &Cause) -> crate::loss::OnshapeLossCode {
    if unsupported(feature).ok().flatten().is_some() || *cause == Cause::Form {
        crate::loss::OnshapeLossCode::PlaneNotSupported
    } else {
        crate::loss::OnshapeLossCode::HistoryNotSupported
    }
}

pub(super) fn built_in(feature: &Value) -> bool {
    let Ok(queries) = features::queries(feature, "entities") else {
        return false;
    };
    sketch::built_in_frame(&json!({"parameters":[{"parameterId":"sketchPlane","queries":queries}]}))
}

pub(super) fn sketch_plane(row: &Value) -> Mapping<Value> {
    let [xx, yx, nx, ox, xy, yy, ny, oy, xz, yz, nz, oz, zx, zy, zz, one] =
        super::rows(row, "sketchMatrix")?
    else {
        return Err("the sketch attachment matrix needs sixteen entries".into());
    };
    let scalar = |value: &Value| {
        value
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or("the sketch attachment matrix needs finite numbers")
    };
    if [scalar(zx)?, scalar(zy)?, scalar(zz)?, scalar(one)?] != [0.0, 0.0, 0.0, 1.0] {
        return Err("the sketch attachment matrix has an invalid homogeneous row".into());
    }
    let x = [scalar(xx)?, scalar(xy)?, scalar(xz)?];
    let y = [scalar(yx)?, scalar(yy)?, scalar(yz)?];
    let normal = [scalar(nx)?, scalar(ny)?, scalar(nz)?];
    let expected_y = topology::cross(normal, x);
    if x.into_iter()
        .zip(normal)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        .abs()
        > MATRIX_PERPENDICULAR_TOLERANCE
        || y.into_iter()
            .zip(expected_y)
            .any(|(a, b)| (a - b).abs() > MATRIX_ROTATION_TOLERANCE)
        || [x, y, normal].into_iter().any(|axis| {
            (axis.into_iter().map(|n| n * n).sum::<f64>() - 1.0).abs() > MATRIX_ROTATION_TOLERANCE
        })
    {
        return Err("the sketch attachment matrix needs an orthonormal rotation".into());
    }
    Ok(
        json!({"origin":topology::point([scalar(ox)?,scalar(oy)?,scalar(oz)?]),
        "normal":topology::point(normal),"x":topology::point(x)}),
    )
}

#[cfg(test)]
mod tests;
