// SPDX-License-Identifier: Apache-2.0
//! Neutral design values: identities, coordinates, constructions,
//! selections, and native options.

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{
    CableRouteId, ConfigurationRulesId, ContactSetId, ContainerId, FeatureId, MotionStudyId,
    MotionTraceId, ParameterId, SketchConstraintId, SketchEntityId, SketchId, WeldId,
};
use cadmpeg_ir::design::names::{CodecName, NativeName};
use cadmpeg_ir::design::options::{
    state_option, BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::ids::{AttributeId, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector3};
use cadmpeg_ir::transform::Transform;
use serde_json::{Map, Value};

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
minter!(attribute_id, AttributeId, "attribute");
minter!(weld_id, WeldId, "weld");
minter!(route_id, CableRouteId, "cable-route");
minter!(study_id, MotionStudyId, "motion-study");
minter!(trace_id, MotionTraceId, "motion-trace");
minter!(contact_id, ContactSetId, "contact-set");
minter!(rules_id, ConfigurationRulesId, "configuration-rules");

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
    Some(NativeName::text(
        cadmpeg_ir::codec_id!("solidcraft"),
        text(value)?,
    ))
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

const AFFINE_EPSILON: f64 = 1.0e-9;

/// The rows of a stored 4 by 4 matrix, or its columns.
pub(crate) fn matrix(value: &Value) -> Option<[[f64; 4]; 4]> {
    cadmpeg_core::serde_erase::json::from_value(value.clone()).ok()
}

/// The affine map of the rows of a matrix. `None` where the last row is not
/// that of an affine map.
pub(crate) fn affine([x, y, z, last]: [[f64; 4]; 4]) -> Option<Transform> {
    last.iter()
        .zip([0.0, 0.0, 0.0, 1.0])
        .all(|(value, affine)| (value - affine).abs() <= AFFINE_EPSILON)
        .then(|| Transform::affine([x, y, z]))?
}

pub(super) fn frame_value(frame: &Frame) -> Option<FrameValue> {
    Some(FrameValue {
        origin: point3(frame.origin)?,
        x_axis: unit3(frame.x)?,
        y_axis: unit3(frame.y)?,
        z_axis: unit3(frame.normal())?,
    })
}

pub(super) fn frame(value: FrameValue) -> Construction<kinds::Frame> {
    Construction {
        resolved: Some(value),
        ..Construction::default()
    }
}

pub(super) fn point(position: V3) -> Option<Construction<kinds::Point>> {
    Some(Construction {
        resolved: Some(point3(position)?),
        ..Construction::default()
    })
}

pub(super) fn direction(value: V3) -> Option<Construction<kinds::Direction>> {
    Some(Construction {
        resolved: Some(unit3(value)?),
        ..Construction::default()
    })
}

pub(super) fn axis(origin: V3, direction: V3) -> Option<Construction<kinds::Axis>> {
    Some(Construction {
        resolved: Some(AxisValue {
            origin: point3(origin)?,
            direction: unit3(direction)?,
        }),
        ..Construction::default()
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
        ..Construction::default()
    })
}

pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Option<Selection<O>> {
    Selection::named(Anchor::Input, picks).ok()
}

pub(super) fn named<O: MemberOrder>(targets: Vec<PickTarget>) -> Option<Selection<O>> {
    selection(targets.into_iter().map(Picked::new).collect())
}

pub(super) fn unread<O: MemberOrder>(source: String) -> Option<Selection<O>> {
    Some(Selection {
        native: Some(vec![source].try_into().ok()?),
        ..Selection::new(Anchor::Input, Picks::Unread)
    })
}

pub(super) fn boolean_op(record: &Value) -> Option<BooleanOp> {
    let name = record.get("operation")?.as_str()?;
    let mut operations = super::BOOLEAN_OPS.into_iter();
    operations
        .find(|(stated, _)| *stated == name)
        .map(|(_, op)| op)
}

pub(super) fn unknown_operation(record: &Value) -> bool {
    match record.get("operation") {
        None | Some(Value::Null) => false,
        Some(Value::String(name)) if name == "new_body" => false,
        Some(_) => boolean_op(record).is_none(),
    }
}

pub(super) fn output(record: &Value, bodies: &super::bind::BodyNames) -> SolidOutput {
    let solid_extrude = record["type"] == "extrude"
        && (record["operation"] == "new_body" || boolean_op(record).is_some())
        && matches!(
            record["profiles"]["type"].as_str(),
            Some("all" | "curves" | "sided_curves")
        )
        && record["thin"].is_null();
    let boolean = if unknown_operation(record) {
        None
    } else {
        Some(
            boolean_op(record).map_or(Boolean::NewBody, |op| Boolean::Apply {
                op,
                targets: Some(body_targets(record, bodies)),
            }),
        )
    };
    SolidOutput {
        body: solid_extrude.then_some(BodyForm::Solid),
        boolean,
        ..SolidOutput::new()
    }
}

pub(super) fn body_targets(record: &Value, bodies: &super::bind::BodyNames) -> Targets {
    let listed = record
        .get("targets")
        .filter(|names| !names.is_null() && names.as_array().is_none_or(|names| !names.is_empty()))
        .or_else(|| record.get("participants"));
    let Some(listed) = listed.filter(|value| !value.is_null()) else {
        return Targets::unread(Anchor::Input);
    };
    let Some(names) = listed.as_array() else {
        bodies.note_unread();
        return unread(listed.to_string())
            .map_or_else(|| Targets::unread(Anchor::Input), Targets::Selected);
    };
    if names.is_empty() || names[..] == [json!("*")] {
        return Targets::unread(Anchor::Input);
    }
    bodies
        .selection(names)
        .map_or_else(|| Targets::unread(Anchor::Input), Targets::Selected)
}

pub(super) fn option(value: &Value) -> Option<NativeOption> {
    NativeOption::from_json_scalar(value)
}

const NATIVE_TEXT_LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct Stated {
    pub(super) options: NativeOptions,
    pub(super) omitted: Vec<String>,
}

pub(super) fn options(record: &Value, skip: &[&str]) -> Stated {
    let mut stated = Stated::default();
    for (key, value) in record.as_object().into_iter().flatten() {
        if skip.contains(&key.as_str()) || value.is_null() {
            continue;
        }
        let option = match value {
            Value::Array(_) | Value::Object(_) => {
                let source = value.to_string();
                (source.len() <= NATIVE_TEXT_LIMIT).then(|| NativeOption::text(source))
            }
            // A text that reads as an array or an object would be taken for
            // one when the writer states the record again.
            Value::String(text)
                if matches!(
                    serde_json::from_str(text),
                    Ok(Value::Array(_) | Value::Object(_))
                ) =>
            {
                None
            }
            _ => option(value),
        };
        match codec_name(key).zip(option) {
            Some((name, option)) => {
                if !state_option(&mut stated.options, name, option) {
                    stated.omitted.push(key.clone());
                }
            }
            None => stated.omitted.push(key.clone()),
        }
    }
    stated
}

/// The fields of a record that no neutral operation states and that a
/// `SolidCraft` writer states again, for each feature type that keeps them.
const SETTINGS: &[(&str, &[&str])] = &[
    (
        "fillet",
        &["body", "overflow", "turn", "edge_refs", "param_names"],
    ),
    (
        "chamfer",
        &[
            "body",
            "overflow",
            "measure",
            "corner",
            "edge_refs",
            "param_names",
        ],
    ),
    (
        "extrude",
        &["param_names", "name_kept_by", "requested_kept_names"],
    ),
];

/// The field of a blend that states whether it follows tangent chains.
pub(crate) const TANGENT_CHAIN: &str = "tangent_chain";

/// `operation` with the fields of [`SETTINGS`] that `record` states as its
/// source settings, and the fields that no option holds.
pub(super) fn with_settings(
    mut operation: FeatureOperation,
    record: &Value,
) -> (FeatureOperation, Vec<String>) {
    let (kind, settings) = match &mut operation {
        FeatureOperation::Fillet(fillet) => ("fillet", &mut fillet.source_settings),
        FeatureOperation::Chamfer(chamfer) => ("chamfer", &mut chamfer.source_settings),
        FeatureOperation::Extrude(extrude) => ("extrude", &mut extrude.source_settings),
        _ => return (operation, Vec::new()),
    };
    let kept = SETTINGS.iter().find(|(name, _)| *name == kind);
    let kept = kept.map_or(&[][..], |(_, fields)| *fields);
    let held: Map<String, Value> = (record.as_object().into_iter().flatten())
        .filter(|(key, _)| kept.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let Stated { options, omitted } = options(&Value::Object(held), &[]);
    settings.extend(options);
    // A blend that states no `tangent_chain` follows the tangent chain of
    // each picked edge, which the picks of the operation do not state.
    let chains = record.get(TANGENT_CHAIN).is_none_or(Value::is_null);
    if let (true, true, Some(name)) = (chains, kind != "extrude", codec_name(TANGENT_CHAIN)) {
        settings.insert(name, NativeOption::Bool(Dimension::Literal(true)));
    }
    (operation, omitted)
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::options::{BodyForm, NativeOption, Targets};

    use super::{body_targets, json, option, output};

    #[test]
    fn an_unsigned_above_i64_keeps_its_decimal() {
        assert_eq!(
            option(&json!(i64::MAX)),
            Some(NativeOption::Integer(
                cadmpeg_ir::design::dimension::Dimension::Literal(i64::MAX)
            ))
        );
        assert_eq!(
            option(&json!(u64::MAX)),
            Some(NativeOption::text("18446744073709551615"))
        );
    }

    #[test]
    fn solid_extrudes_require_a_known_operation_and_profile() {
        let bodies = super::super::bind::BodyNames::default();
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
        ] {
            let mut ambiguous = record.clone();
            ambiguous[key] = value;
            assert_eq!(output(&ambiguous, &bodies).body, None, "{ambiguous}");
        }
    }

    #[test]
    fn unread_body_targets_keep_the_stated_text() {
        let bodies = super::super::bind::BodyNames::default();
        assert_eq!(
            body_targets(&json!({"targets": ["*"]}), &bodies),
            Targets::unread(super::Anchor::Input)
        );
        assert_eq!(bodies.take_unread(), 0);
        for empty in [json!({"participants": []}), json!({"targets": []})] {
            assert_eq!(
                body_targets(&empty, &bodies),
                Targets::unread(super::Anchor::Input)
            );
            assert_eq!(bodies.take_unread(), 0);
        }
        let Targets::Selected(selection) = body_targets(&json!({"targets": 42}), &bodies) else {
            panic!("expected unread selected targets for non-array targets");
        };
        let native = selection.native.expect("native target text should be kept");
        assert_eq!(native.as_slice(), ["42"]);
        assert_eq!(bodies.take_unread(), 1);
    }
}
