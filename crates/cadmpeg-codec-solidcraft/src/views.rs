// SPDX-License-Identifier: Apache-2.0
//! Named views, the home view, and saved sections.
//!
//! A named view is a turntable: it looks at `target` from `distance` away,
//! turned by `yaw` about the up axis and raised by `pitch`, and then rolled
//! about its line of sight. A neutral camera states the same place as an eye,
//! a target, and an up direction.

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, IdentityKey, ProductDefinitionId, SavedViewId};
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength};
use cadmpeg_ir::views::{SavedView, SectionPlane, ViewCamera, ViewProjection, ViewSection};
use serde_json::{Map, Value};

use crate::loss::SolidcraftLossCode;
use crate::section::SectionOutcome;

type V3 = [f64; 3];

/// The height of the image plane of a parallel view at a distance of 1.
const PARALLEL_HEIGHT: f64 = 0.8;
const LENGTH_EPSILON: f64 = 1.0e-9;

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scaled(vector: V3, by: f64) -> V3 {
    vector.map(|component| component * by)
}

fn sum(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn unit(vector: V3) -> Option<V3> {
    let length = dot(vector, vector).sqrt();
    (length.is_finite() && length > LENGTH_EPSILON).then(|| scaled(vector, 1.0 / length))
}

fn numbers(value: Option<&Value>) -> Option<V3> {
    cadmpeg_core::serde_erase::json::from_value(value?.clone()).ok()
}

fn point(value: V3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(value[0], value[1], value[2]))
}

fn direction(value: V3) -> Option<UnitVector3> {
    UnitVector3::normalized(Vector3::new(value[0], value[1], value[2]))
}

/// The axes that a view turns about: right, away from the front, and up.
fn axes(record: &Value) -> Option<[V3; 3]> {
    if let Some(frame) = record.get("frame").filter(|frame| !frame.is_null()) {
        let front = unit(numbers(frame.get("front"))?)?;
        let top = unit(numbers(frame.get("top"))?)?;
        let right = unit(cross(top, front))?;
        return Some([right, scaled(front, -1.0), top]);
    }
    match record.get("up").and_then(Value::as_str) {
        None | Some("z") => Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
        Some("y") => Some([[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]]),
        Some(_) => None,
    }
}

fn camera(record: &Value) -> Option<ViewCamera> {
    let number = |key: &str| record.get(key).and_then(Value::as_f64);
    let axes = axes(record)?;
    let placed = |[x, y, z]: V3| {
        sum(
            sum(scaled(axes[0], x), scaled(axes[1], y)),
            scaled(axes[2], z),
        )
    };
    let (yaw, pitch, distance) = (number("yaw")?, number("pitch")?, number("distance")?);
    let target = numbers(record.get("target"))?;
    let (sin, cos) = yaw.sin_cos();
    let back = placed([-sin * pitch.cos(), -cos * pitch.cos(), pitch.sin()]);
    let right = placed([cos, -sin, 0.0]);
    let level = cross(back, right);
    let (sin, cos) = number("roll").unwrap_or(0.0).sin_cos();
    let up = sum(scaled(level, cos), scaled(right, -sin));
    let distance = PositiveLength::new(distance)?.get();
    let projection = match number("fov").unwrap_or(0.0) {
        0.0 => ViewProjection::Orthographic {
            height: PositiveLength::new(PARALLEL_HEIGHT * distance)?,
        },
        angle => ViewProjection::Perspective {
            field_of_view: InteriorAngle::new(angle)?,
        },
    };
    Some(ViewCamera {
        eye: point(sum(target, scaled(back, distance)))?,
        target: point(target)?,
        up: direction(up)?,
        projection,
    })
}

const VIEW_FIELDS: &[&str] = &[
    "name", "target", "yaw", "pitch", "distance", "fov", "roll", "up", "frame",
];

fn plane(record: &Value) -> Option<SectionPlane> {
    let known = ["id", "origin", "normal", "hidden", "slice"];
    if record
        .as_object()?
        .iter()
        .any(|(key, value)| !value.is_null() && !known.contains(&key.as_str()))
    {
        return None;
    }
    let mut plane = SectionPlane::new(
        point(numbers(record.get("origin"))?)?,
        direction(numbers(record.get("normal"))?)?,
        record.get("hidden").and_then(Value::as_bool) != Some(true),
    );
    if let Some(slice) = record.get("slice").filter(|slice| !slice.is_null()) {
        plane.thickness = Some(PositiveLength::new(slice.as_f64()?)?);
    }
    Some(plane)
}

/// Reads the views of the section `name` of `document`.
pub(crate) fn views(
    ctx: &DecodeContext<'_>,
    document: &Map<String, Value>,
    name: &'static str,
    ir: &mut CadIr,
) -> Result<SectionOutcome, CodecError> {
    let home = name == "home_view";
    let (mut outcome, listed) = SectionOutcome::of(document, name);
    let records = if home {
        outcome.unread = false;
        document
            .get(name)
            .filter(|view| !view.is_null())
            .map_or(&[][..], std::slice::from_ref)
    } else {
        listed
    };
    ctx.charge_entities(u64_from_index(records.len()), "decode saved views")?;
    let definition = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "product"),
        IdentityKey::encode_segment("0"),
    );
    let section = Identity::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "native", "section"),
        IdentityKey::encode_segment(name),
    );
    for (index, record) in records.iter().enumerate() {
        let id = SavedViewId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "design", "view"),
            IdentityKey::encode_segment(&format!("{name}:{index}")),
        );
        let mut view = SavedView::new(id, home);
        view.definition = Some(definition.clone());
        view.name = record
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        view.native_ref = Some(section.clone());
        let read = if name == "saved_sections" {
            outcome.expect_fields(record, &["name", "planes", "hatch"]);
            let mut planes = record
                .get("planes")
                .and_then(Value::as_array)
                .map(|items| items.iter().map(plane).collect::<Option<Vec<_>>>());
            view.section = planes.take().flatten().map(|planes| ViewSection {
                planes,
                ..ViewSection::new(record.get("hatch").and_then(Value::as_bool) != Some(false))
            });
            view.section.is_some()
        } else {
            outcome.expect_fields(record, VIEW_FIELDS);
            view.camera = camera(record);
            view.camera.is_some()
        };
        if read {
            ir.model.saved_views.push(view);
        } else {
            outcome.unread = true;
            outcome
                .losses
                .push(SolidcraftLossCode::ViewUndecoded.note(format!(
                    "record {index} of {name} states no camera or section that reads, so it \
                     stays in the retained section"
                )));
        }
    }
    Ok(outcome)
}

/// The document record of `camera`: a turntable about the z axis.
fn turntable(camera: &ViewCamera) -> Value {
    let (eye, target) = (camera.eye.get(), camera.target.get());
    let target = [target.x, target.y, target.z];
    let away = [eye.x - target[0], eye.y - target[1], eye.z - target[2]];
    let reach = dot(away, away).sqrt();
    let back = scaled(away, 1.0 / reach);
    let up = Vector3::from(camera.up);
    let up = [up.x, up.y, up.z];
    let flat = back[0].hypot(back[1]);
    // Seen along the z axis, the up direction alone says how the view is turned.
    let yaw = if flat > LENGTH_EPSILON {
        (-back[0]).atan2(-back[1])
    } else {
        let sense = back[2].signum();
        (up[0] * sense).atan2(up[1] * sense)
    };
    let pitch = back[2].atan2(flat);
    let right = [yaw.cos(), -yaw.sin(), 0.0];
    let level = cross(back, right);
    let roll = (-dot(up, right)).atan2(dot(up, level));
    let (distance, fov) = match camera.projection {
        ViewProjection::Perspective { field_of_view } => (reach, field_of_view.get()),
        ViewProjection::Orthographic { height } => (height.get() / PARALLEL_HEIGHT, 0.0),
    };
    json!({
        "target": target, "yaw": yaw, "pitch": pitch, "distance": distance, "fov": fov,
        "roll": if roll.abs() < LENGTH_EPSILON { 0.0 } else { roll }, "up": "z",
    })
}

/// The most planes that a saved section holds.
const MOST_PLANES: usize = 6;

/// Writes the saved views of `ir` into `document`. The result names each view
/// that no record holds.
pub(crate) fn write(ir: &CadIr, document: &mut Value) -> Vec<String> {
    let mut unwritten = Vec::new();
    let (mut views, mut sections) = (Vec::new(), Vec::new());
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .map(|definition| &definition.id);
    for view in &ir.model.saved_views {
        let name = view.name.as_deref().unwrap_or("View");
        if view.definition.is_some() && view.definition.as_ref() != root {
            unwritten.push(format!("{} of a component", view.id));
            continue;
        }
        if view.camera.is_none() && view.section.is_none() {
            unwritten.push(format!("{} without a camera or a section", view.id));
        }
        if let Some(camera) = &view.camera {
            let mut record = turntable(camera);
            record["name"] = json!(name);
            if view.home && document.get("home_view").is_none() {
                document["home_view"] = record;
            } else {
                views.push(record);
            }
        }
        match &view.section {
            Some(section) if section.planes.len() <= MOST_PLANES => {
                let planes: Vec<Value> = section
                    .planes
                    .iter()
                    .zip(1..)
                    .map(|(plane, id)| {
                        let (origin, normal) = (plane.origin.get(), Vector3::from(plane.normal));
                        let mut record = json!({
                            "id": id, "origin": [origin.x, origin.y, origin.z],
                            "normal": [normal.x, normal.y, normal.z], "hidden": !plane.active,
                        });
                        if let Some(thickness) = plane.thickness {
                            record["slice"] = json!(thickness.get());
                        }
                        record
                    })
                    .collect();
                sections.push(json!({"name": name, "planes": planes, "hatch": section.hatched}));
            }
            Some(_) => unwritten.push(format!("{} with more than {MOST_PLANES} planes", view.id)),
            None => {}
        }
    }
    for (key, records) in [("named_views", views), ("saved_sections", sections)] {
        if !records.is_empty() {
            document[key] = json!(records);
        }
    }
    unwritten
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::json;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::views::ViewProjection;
    use serde_json::Value;

    use super::{camera, turntable};

    fn close(a: &Value, b: &Value) -> bool {
        (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 1.0e-9
    }

    #[test]
    fn a_view_from_the_front_looks_along_y() {
        let view = camera(&json!({
            "target": [1.0, 2.0, 3.0], "yaw": 0.0, "pitch": 0.0, "distance": 10.0,
            "fov": 0.0, "roll": 0.0, "up": "z",
        }))
        .unwrap();
        let (eye, up) = (view.eye.get(), Vector3::from(view.up));
        assert!((eye.x - 1.0).abs() < 1e-12 && (eye.y + 8.0).abs() < 1e-12);
        assert!((eye.z - 3.0).abs() < 1e-12 && (up.z - 1.0).abs() < 1e-12);
        let ViewProjection::Orthographic { height } = view.projection else {
            panic!("a parallel view")
        };
        assert!((height.get() - 8.0).abs() < 1e-12);
    }

    #[test]
    fn a_camera_is_written_as_the_turntable_it_was_read_from() {
        use std::f64::consts::FRAC_PI_2;

        for (yaw, pitch, roll) in [
            (0.0, 0.0, 0.0),
            (0.7, 0.4, 0.0),
            (-2.0, -1.1, 0.3),
            (1.2, FRAC_PI_2, 0.0),
            (1.2, -FRAC_PI_2, 0.0),
        ] {
            let stated = json!({
                "target": [1.0, -2.0, 3.0], "yaw": yaw, "pitch": pitch, "distance": 40.0,
                "fov": 0.6, "roll": roll, "up": "z",
            });
            let written = turntable(&camera(&stated).unwrap());
            for key in ["yaw", "pitch", "distance", "fov", "roll"] {
                assert!(
                    close(&written[key], &stated[key]),
                    "{key}: {written} {stated}"
                );
            }
        }
    }

    #[test]
    fn a_view_with_y_up_is_written_with_z_up_to_the_same_camera() {
        let stated = json!({
            "target": [0.0, 0.0, 0.0], "yaw": 0.3, "pitch": 0.2, "distance": 5.0, "fov": 0.5,
            "roll": 0.0, "up": "y",
        });
        let first = camera(&stated).unwrap();
        let again = camera(&turntable(&first)).unwrap();
        let (a, b) = (Vector3::from(first.up), Vector3::from(again.up));
        assert!((a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 1e-9);
        assert!((first.eye.get().z - again.eye.get().z).abs() < 1e-9);
        assert!(a.y > 0.9);
    }
}
