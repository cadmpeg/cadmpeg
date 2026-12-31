// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use super::history::{History, OffsetPlane, Staged};
use super::intersection::ROUNDOFF;
use super::operation::Operation;
use super::refusal::{Cause, Reading, Refusal};
use super::{features, sketch, topology, Mapping};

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
        staged.plane = helix_plane(feature, ordinal, inputs, history)
            .ok()
            .flatten();
        return Ok(Operation::StoredGeometry);
    }
    if features::value(feature, "cplaneType") != Some("OFFSET") {
        return Ok(Operation::StoredGeometry);
    }
    let distance = features::quantity(features::parameter(feature, "offset")?, false, history)?;
    let distance = if features::enabled(feature, "oppositeDirection")? {
        -distance
    } else {
        distance
    };
    let native = super::text(feature, "featureId")?;
    let face_supported = std::cell::Cell::new(false);
    let support = sketch::plane_frame(
        features::queries(feature, "entities")?,
        &|face| {
            let support = inputs.load(ordinal, feature)?.face_frame(face)?;
            let stored = inputs
                .plane_sketch_attachment(native)?
                .ok_or_else(|| Refusal::form(FACE_ORIENTATION_UNPROVEN))?;
            face_supported.set(true);
            face_support(&support, &stored, distance)
        },
        &|native| Ok(history.plane(native)?),
    )?;
    let plane = OffsetPlane {
        support,
        distance: Length::new(distance).ok_or("the plane offset is not finite")?,
        axis_assumed: face_supported.get(),
    };
    staged.plane = Some(plane);
    Ok(Operation::OffsetPlane)
}

/// The end of a helix that a `CURVE_POINT` plane selects: the end vertex and the
/// curve, each in its own query.
pub(super) struct HelixEnd<'a> {
    pub(super) native: String,
    pub(super) vertex: String,
    pub(super) edge: String,
    pub(super) ordinal: usize,
    pub(super) record: &'a Value,
}

/// The helix end that `feature` selects, or `None` where it selects something else.
pub(super) fn helix_end<'a>(
    feature: &Value,
    ordinal: usize,
    inputs: &'a topology::Inputs<'_>,
) -> Reading<Option<HelixEnd<'a>>> {
    let (mut native, mut vertex, mut edge) = (None::<String>, None, None);
    for query in features::queries(feature, "entities")? {
        let leaves = super::query::resolved_leaves(query)?;
        let [leaf] = leaves.as_slice() else {
            return Ok(None);
        };
        let Some([operation]) = leaf
            .get("operationId")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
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
        let [id] = super::rows(query, "deterministicIds")? else {
            return Err("a helix selection needs one deterministic id".into());
        };
        let id = id.as_str().ok_or("a helix selection id is not a string")?;
        let slot = match leaf.get("entityType").and_then(Value::as_str) {
            Some("VERTEX") if leaf.get("dummyParameter").and_then(Value::as_f64) == Some(1.0) => {
                &mut vertex
            }
            Some("EDGE") => &mut edge,
            _ => return Ok(None),
        };
        if slot.replace(id.to_owned()).is_some() {
            return Ok(None);
        }
    }
    let (Some(native), Some(vertex), Some(edge)) = (native, vertex, edge) else {
        return Ok(None);
    };
    let (helix, record) = inputs
        .feature_record(&native)
        .filter(|(at, record)| {
            *at < ordinal
                && record.get("featureType").and_then(Value::as_str) == Some("helix")
                && super::suppression(record) == Ok(false)
        })
        .ok_or("the selected helix is not an earlier active feature")?;
    Ok(Some(HelixEnd {
        native,
        vertex,
        edge,
        ordinal: helix,
        record,
    }))
}

fn helix_plane(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
) -> Reading<Option<OffsetPlane>> {
    let Some(HelixEnd {
        ordinal, record, ..
    }) = helix_end(feature, ordinal, inputs)?
    else {
        return Ok(None);
    };
    let helix = super::helix::read(record, ordinal, inputs, &|key| {
        super::design::evaluated(record, key, history)
            .ok_or_else(|| format!("the helix {key} has no value").into())
    })?;
    let (end, tangent) = helix.end()?;
    let Some(stored) = inputs.plane_sketch_attachment(super::text(feature, "featureId")?)? else {
        return Ok(None);
    };
    let frame = sketch::SketchFrame::from_json(&sketch::stored_attachment(&stored)?)?;
    let square_at_end = sketch::point_normal(frame.origin, frame.normal)
        .zip(sketch::point_normal(end, tangent))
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

const HELIX_TANGENT_SINE: f64 = 1.414_213_208_819_660_2e-3;
const HELIX_PLANE_TOLERANCE_MM: f64 = 1e-3;

fn face_support(support: &Value, stored: &Value, distance: f64) -> Reading<sketch::SketchFrame> {
    let stored = sketch::stored_attachment(stored)?;
    if !sketch::on_support(&stored, support, distance)? {
        return Err(Refusal::form(FACE_ORIENTATION_UNPROVEN));
    }
    Ok(sketch::SketchFrame {
        origin: topology::vector(&support["origin"], 1.0)?,
        ..sketch::SketchFrame::from_json(&stored)?
    })
}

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
    features::queries(feature, "entities").is_ok_and(sketch::names_default_plane)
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
    let x = [scalar(xx)?, scalar(xy)?, scalar(xz)?];
    let y = [scalar(yx)?, scalar(yy)?, scalar(yz)?];
    let normal = [scalar(nx)?, scalar(ny)?, scalar(nz)?];
    let origin = [scalar(ox)?, scalar(oy)?, scalar(oz)?];
    let [first, second, third] =
        std::array::from_fn(|row| [x[row], y[row], normal[row], origin[row]]);
    let last = [scalar(zx)?, scalar(zy)?, scalar(zz)?, scalar(one)?];
    Transform::from_matrix([first, second, third, last])
        .ok_or("the sketch attachment matrix has an invalid homogeneous row")?
        .nearest_rigid(ROUNDOFF)
        .ok_or("the sketch attachment matrix needs an orthonormal rotation")?;
    Ok(json!({"origin":topology::point(origin),
        "normal":topology::point(normal),"x":topology::point(x)}))
}
