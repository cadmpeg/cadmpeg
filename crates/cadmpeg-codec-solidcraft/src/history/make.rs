// SPDX-License-Identifier: Apache-2.0
//! Neutral design values: identities, coordinates, constructions,
//! selections, and native options.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, ConstructionKind, FrameValue,
    InputReference, InputRole, PlaneValue, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{
    ContainerId, FeatureId, ParameterId, SketchConstraintId, SketchEntityId, SketchId,
};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput, Targets,
};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};
use serde_json::Value;

use super::sketch::{Frame, V3};

macro_rules! minter {
    ($name:ident, $ty:ty, $kind:literal) => {
        pub(super) fn $name(key: &str) -> $ty {
            <$ty>::compose(
                &cadmpeg_ir::identity_namespace!("solidcraft", "design", $kind),
                IdentityKey::encode_segment(key),
            )
        }
    };
}

minter!(feature_id, FeatureId, "feature");
minter!(sketch_id, SketchId, "sketch");
minter!(entity_id, SketchEntityId, "sketch-entity");
minter!(constraint_id, SketchConstraintId, "sketch-constraint");
minter!(parameter_id, ParameterId, "parameter");
minter!(product_id, ProductDefinitionId, "product");
minter!(occurrence_id, OccurrenceId, "occurrence");

pub(super) fn container_id(key: &str) -> Option<ContainerId> {
    ContainerId::mint(format!("solidcraft:design:container#{key}")).ok()
}

pub(super) fn text(value: &str) -> Option<NonBlankString> {
    NonBlankString::new(value)
}

pub(super) fn codec_name(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("solidcraft"), name)
}

pub(super) fn native_name(value: &str) -> Option<NativeName> {
    Some(NativeName {
        codec: cadmpeg_ir::codec_id!("solidcraft"),
        value: NativeNameValue::Text(text(value)?),
    })
}

pub(super) fn point3(value: V3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(value[0], value[1], value[2]))
}

pub(super) fn unit3(value: V3) -> Option<UnitVector3> {
    UnitVector3::normalized(Vector3::new(value[0], value[1], value[2]))
}

pub(super) fn point2([u, v]: [f64; 2]) -> Option<FinitePoint2> {
    FinitePoint2::new(Point2 { u, v })
}

pub(super) fn length(value: f64) -> Option<Dimension<Length>> {
    Length::new(value).map(Dimension::Literal)
}

pub(super) fn positive(value: f64) -> Option<Dimension<PositiveLength>> {
    PositiveLength::new(value).map(Dimension::Literal)
}

pub(super) fn non_negative(value: f64) -> Option<Dimension<NonNegativeLength>> {
    NonNegativeLength::new(value).map(Dimension::Literal)
}

pub(super) fn angle(value: f64) -> Option<Dimension<Angle>> {
    Angle::new(value).map(Dimension::Literal)
}

/// A construction that states nothing; a builder fills what it knows.
pub(super) fn empty<K: ConstructionKind>() -> Construction<K> {
    Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: std::collections::BTreeMap::new(),
    }
}

/// The right-handed frame of a sketch plane.
pub(super) fn frame_value(frame: &Frame) -> Option<FrameValue> {
    Some(FrameValue {
        origin: point3(frame.origin)?,
        x_axis: unit3(frame.x)?,
        y_axis: unit3(frame.y)?,
        z_axis: unit3(frame.normal())?,
    })
}

/// The frame at `origin` with x axis `x` and z axis `z`.
pub(super) fn frame_of(origin: V3, x: V3, z: V3) -> Option<FrameValue> {
    Some(FrameValue {
        origin: point3(origin)?,
        x_axis: unit3(x)?,
        y_axis: unit3(cross(z, x))?,
        z_axis: unit3(z)?,
    })
}

/// Whether `frame` is the model frame.
pub(super) fn is_identity(frame: &FrameValue) -> bool {
    let origin = frame.origin.get();
    let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis].map(Vector3::from);
    [origin.x, origin.y, origin.z] == [0.0; 3]
        && x == Vector3::new(1.0, 0.0, 0.0)
        && y == Vector3::new(0.0, 1.0, 0.0)
        && z == Vector3::new(0.0, 0.0, 1.0)
}

pub(super) fn frame(value: FrameValue) -> Construction<kinds::Frame> {
    Construction {
        resolved: Some(value),
        ..empty()
    }
}

pub(super) fn point(position: V3) -> Option<Construction<kinds::Point>> {
    Some(Construction {
        resolved: Some(point3(position)?),
        ..empty()
    })
}

pub(super) fn direction(value: V3) -> Option<Construction<kinds::Direction>> {
    Some(Construction {
        resolved: Some(unit3(value)?),
        ..empty()
    })
}

pub(super) fn axis(origin: V3, direction: V3) -> Option<Construction<kinds::Axis>> {
    Some(Construction {
        resolved: Some(AxisValue {
            origin: point3(origin)?,
            direction: unit3(direction)?,
        }),
        ..empty()
    })
}

pub(super) fn plane_value(plane: &Frame) -> Option<PlaneValue> {
    Some(PlaneValue {
        origin: point3(plane.origin)?,
        normal: unit3(plane.normal())?,
        x_axis: unit3(plane.x)?,
    })
}

pub(super) fn plane(value: &Frame) -> Option<Construction<kinds::Plane>> {
    Some(Construction {
        resolved: Some(plane_value(value)?),
        ..empty()
    })
}

/// A construction input that coincides with the picks of `reference`.
pub(super) fn coincident(
    reference: Selection<cadmpeg_ir::design::selection::Ordered>,
) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(reference)),
        value: None,
        reversed: None,
    }
}

pub(super) fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// A selection of `picks` at the state entering the feature; `None` for a
/// list that names one target twice.
pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Option<Selection<O>> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

pub(super) fn named<O: MemberOrder>(targets: Vec<PickTarget>) -> Option<Selection<O>> {
    selection(targets.into_iter().map(picked).collect())
}

/// A selection the decoder does not resolve, kept as the source's own text.
pub(super) fn unread<O: MemberOrder>(source: String) -> Option<Selection<O>> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: Some(vec![source].try_into().ok()?),
    })
}

/// The boolean of a record's `operation`.
pub(super) fn boolean_op(record: &Value) -> Option<BooleanOp> {
    match record.get("operation").and_then(Value::as_str) {
        Some("join") => Some(BooleanOp::Join),
        Some("cut") => Some(BooleanOp::Cut),
        Some("intersect") => Some(BooleanOp::Intersect),
        _ => None,
    }
}

/// The output of a solid operation: a new body, or the record's boolean.
///
/// A join, cut, or intersect names its bodies in `targets`, or in
/// `participants` when `targets` is empty. Each name is the feature that
/// created that body. A star, a blank, or a name with no creator leaves the
/// whole list unread.
pub(super) fn output(
    record: &Value,
    bodies: &std::collections::BTreeMap<String, u64>,
) -> SolidOutput {
    let solid_extrude = record["type"] == "extrude"
        && matches!(
            record["operation"].as_str(),
            Some("new_body" | "join" | "cut" | "intersect")
        )
        && matches!(
            record["profiles"]["type"].as_str(),
            Some("all" | "curves" | "sided_curves")
        )
        && record["thin"].is_null()
        && record["extent"]["taper"].is_null()
        && record["extent"]["taper2"].is_null();
    SolidOutput {
        body: solid_extrude.then_some(BodyForm::Solid),
        boolean: Some(
            boolean_op(record).map_or(Boolean::NewBody, |op| Boolean::Apply {
                op,
                targets: Some(body_targets(record, bodies)),
            }),
        ),
    }
}

fn body_targets(record: &Value, bodies: &std::collections::BTreeMap<String, u64>) -> Targets {
    let listed = record
        .get("targets")
        .filter(|names| names.as_array().is_some_and(|names| !names.is_empty()))
        .or_else(|| record.get("participants"));
    let Some(names) = listed
        .and_then(Value::as_array)
        .filter(|names| !names.is_empty())
    else {
        return Targets::unread(Anchor::Input);
    };
    let mut picks = Vec::new();
    for name in names {
        let Some(name) = name
            .as_str()
            .filter(|name| !name.is_empty() && *name != "*")
        else {
            return Targets::unread(Anchor::Input);
        };
        let Some(id) = bodies.get(name) else {
            return Targets::unread(Anchor::Input);
        };
        picks.push(picked(PickTarget::FeatureResult(feature_id(
            &id.to_string(),
        ))));
    }
    selection(picks).map_or_else(|| Targets::unread(Anchor::Input), Targets::Selected)
}

/// The scalar as a native option; a blank text has none.
pub(super) fn option(value: &Value) -> Option<NativeOption> {
    Some(match value {
        Value::Bool(value) => NativeOption::Bool(Dimension::Literal(*value)),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => NativeOption::Integer(Dimension::Literal(integer)),
            None => NativeOption::Real(Dimension::Literal(FiniteReal::new(number.as_f64()?)?)),
        },
        Value::String(value) => NativeOption::Text(Dimension::Literal(text(value)?)),
        Value::Null | Value::Array(_) | Value::Object(_) => return None,
    })
}

/// The longest list or record that a native operation keeps as text.
const NATIVE_TEXT_LIMIT: usize = 1024;

/// The fields of `record` not in `skip`, as native options. A list or a
/// record is kept as its text when it is short.
pub(super) fn options(record: &Value, skip: &[&str]) -> NativeOptions {
    let mut options = NativeOptions::new();
    let Some(object) = record.as_object() else {
        return options;
    };
    for (key, value) in object {
        if skip.contains(&key.as_str()) {
            continue;
        }
        let value = match value {
            Value::Array(_) | Value::Object(_) => {
                let source = value.to_string();
                if source.len() > NATIVE_TEXT_LIMIT {
                    continue;
                }
                option(&Value::String(source))
            }
            _ => option(value),
        };
        if let (Some(name), Some(value)) = (codec_name(key), value) {
            options.insert(name, value);
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_core::json;
    use cadmpeg_ir::design::options::BodyForm;

    use super::output;

    #[test]
    fn solid_extrudes_require_a_known_operation_and_profile() {
        let bodies = BTreeMap::new();
        let record = json!({
            "type":"extrude", "operation":"new_body", "profiles":{"type":"all"},
            "extent":{"direction":"positive", "distance":"Depth"}
        });
        assert_eq!(output(&record, &bodies).body, Some(BodyForm::Solid));
        for (key, value) in [
            ("type", json!("revolve")),
            ("operation", json!(null)),
            ("operation", json!("other")),
            ("profiles", json!({"type":"other"})),
            ("thin", json!({"thickness":"1 mm"})),
            ("extent", json!({"distance":"Depth", "taper":"1 deg"})),
        ] {
            let mut ambiguous = record.clone();
            ambiguous[key] = value;
            assert_eq!(output(&ambiguous, &bodies).body, None, "{ambiguous}");
        }
    }
}
