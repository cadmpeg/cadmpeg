// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::UnitVector3;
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
    if features::value(feature, "cplaneType") == Some("CURVE_POINT") {
        staged.plane = helix_plane(feature, inputs, history).ok().flatten();
        return Ok(Operation::StoredGeometry);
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

/// The plane perpendicular to the curve of an earlier helix at its end vertex, which a sketch
/// on the plane stores. The stored sketch frame must contain the computed end point and
/// stand normal to the computed tangent, so the helix frame is proven before the plane is
/// stated.
fn helix_plane(
    feature: &Value,
    inputs: &topology::Inputs<'_>,
    history: &History,
) -> Reading<Option<OffsetPlane>> {
    let mut native: Option<String> = None;
    for query in features::queries(feature, "entities")? {
        for leaf in super::query::resolved_leaves(query)? {
            if leaf.get("entityType").and_then(Value::as_str) == Some("VERTEX")
                && leaf.get("dummyParameter").and_then(Value::as_f64) != Some(1.0)
            {
                return Ok(None);
            }
            let operations = leaf.get("operationId").and_then(Value::as_array);
            let Some([operation]) = operations.map(Vec::as_slice) else {
                return Ok(None);
            };
            let Some(helix) = operation
                .as_str()
                .and_then(|id| id.strip_suffix(".opHelix"))
            else {
                return Ok(None);
            };
            if native.get_or_insert_with(|| helix.to_owned()) != helix {
                return Ok(None);
            }
        }
    }
    let Some((ordinal, helix)) = native.and_then(|native| inputs.feature_record(&native)) else {
        return Ok(None);
    };
    let own = super::text(feature, "featureId")?;
    if super::suppression(helix)? || features::value(helix, "axisType").is_some() {
        return Ok(None);
    }
    for key in [
        "endRadToggle",
        "roundUpPitch",
        "roundUpTurns",
        "oppositeOrigin",
    ] {
        if features::enabled(helix, key)? {
            return Ok(None);
        }
    }
    let right = match features::value(helix, "handedness") {
        Some("CW") => true,
        Some("CCW") => false,
        _ => return Ok(None),
    };
    if features::value(helix, "helixType") != Some("TURNS") {
        return Ok(None);
    }
    if let Ok(angle) = features::parameter(helix, "startAngle") {
        if features::quantity(angle, true, history)? != 0.0 {
            return Ok(None);
        }
    }
    let turns = features::parameter(helix, "revolutions")?;
    let turns = turns
        .get("expression")
        .and_then(Value::as_str)
        .and_then(|text| {
            super::expression::evaluate(text, super::expression::Dimension::Scalar, history).ok()
        })
        .map(|evaluated| evaluated.value)
        .or_else(|| super::expression::stored(turns, super::expression::Dimension::Scalar))
        .ok_or("the helix revolutions have no value")?;
    let face = super::helix::on_face(
        helix,
        ordinal,
        inputs,
        features::enabled(helix, "oppositeDirection")?,
    )?;
    let (end, tangent) = face.end(turns, right)?;
    let Some(stored) = inputs.plane_sketch_attachment(own)? else {
        return Ok(None);
    };
    let frame = sketch::SketchFrame::from_json(&sketch::stored_attachment(&stored)?)?;
    let square_at_end = point_normal(frame.origin, frame.normal)
        .zip(point_normal(end, tangent))
        .and_then(|(plane, end)| parallel::planes(plane, end, HELIX_TANGENT_SINE))
        .is_some_and(|(_, apart)| apart.abs() <= HELIX_PLANE_TOLERANCE_MM);
    if !square_at_end {
        return Ok(None);
    }
    Ok(Some(OffsetPlane {
        support: frame,
        distance: Length::new(0.0).ok_or("the plane distance is not finite")?,
        axis_assumed: true,
    }))
}

/// The stored curve of a helix is a fitted spline, so its end tangent differs from the
/// analytic tangent by the fitting error. This is the sine of the angle whose cosine is
/// `1 - 1e-6`.
const HELIX_TANGENT_SINE: f64 = 1.414_213_208_819_660_2e-3;
const HELIX_PLANE_TOLERANCE_MM: f64 = 1e-3;
/// The sine of the angle whose cosine is `1 - 1e-9`.
const SUPPORT_NORMAL_SINE: f64 = 4.472_135_953_881_546e-5;
const SUPPORT_OFFSET_TOLERANCE_MM: f64 = 1e-6;

/// The plane through `origin` square to `normal`, or `None` where the normal has no length.
fn point_normal(origin: [f64; 3], normal: [f64; 3]) -> Option<(Point3, UnitVector3)> {
    Some((origin.into(), UnitVector3::normalized(normal.into())?))
}

/// The support frame of an offset plane on a planar face. The stored normal of a sketch on
/// the offset plane is the support normal when the plane lies at the signed offset along it
/// from the face. The sketch's stored x axis can be rotated in the plane, so it is only the
/// assumed in-plane axis of the support.
fn face_support(support: &Value, stored: &Value, distance: f64) -> Reading<Value> {
    let frame = sketch::stored_attachment(stored)?;
    let read = |row: &Value, key: &str| {
        topology::vector(row.get(key).ok_or("an attachment datum is missing")?, 1.0)
    };
    let (origin, normal) = (read(&frame, "origin")?, read(&frame, "normal")?);
    let (face_origin, face_normal) = (read(support, "origin")?, read(support, "normal")?);
    let on_face = point_normal(origin, normal)
        .zip(point_normal(face_origin, face_normal))
        .and_then(|(plane, face)| parallel::planes(plane, face, SUPPORT_NORMAL_SINE))
        .is_some_and(|(_, face_at)| (face_at + distance).abs() <= SUPPORT_OFFSET_TOLERANCE_MM);
    if !on_face {
        return Err(Refusal::form(FACE_ORIENTATION_UNPROVEN));
    }
    Ok(json!({
        "origin": topology::point(face_origin),
        "normal": topology::point(normal),
        "u_axis": frame.get("u_axis").ok_or("the stored sketch x axis is missing")?,
    }))
}

/// The assumption a face-supported offset plane states about its in-plane axis.
pub(super) const HELIX_END_AXIS_ASSUMED: &str = "the in-plane axis of a plane at a helix end is taken from the stored x axis of a sketch on the plane (ONSHAPE-009)";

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
