// SPDX-License-Identifier: Apache-2.0
//! Every assembly operation type and every shared pattern layout type,
//! written, read back strictly, and written again; the stated wire forms; and
//! the schema of each type.

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cadmpeg_core::json;

use super::*;
use crate::design::construction::FrameAxis;
use crate::design::names::NameKind;
use crate::design::ops::shared::tests::fixtures::{
    angle, bound as parameter, id, length, lit as literal, nonnegative_real as non_negative_real,
    real, text, unread,
};
use crate::design::ops::shared::tests::generated::{
    face_selection as selection, frame_construction, path_axis_controls, path_roll_controls,
    plane_construction, point_construction,
};
use crate::design::ops::shared::{
    Alignment, AxisLimits, Bounds, Coupling, DriveAxis, DriveMode, JointConnector, JointDrive,
    JointKind, JointMotion, JointOffset, PathPosition, SlotPosition, TangentContact, WidthMode,
};
use crate::design::options::NativeOption;
use crate::design::selection::{PathStep, StepRef};
use crate::design::tests::unit_variants::{self, assert_units_refuse_value, Reader};
use crate::scalar::{Angle, Length, NonZeroReal};
use crate::test_support::round_trip::{refuses, to_value};

fn occurrence(key: u32) -> OccurrenceId {
    id("occurrence", key)
}

fn options() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("f3d:joint_mode"),
        NativeOption::Text(literal(text("as_built"))),
    )])
}

fn settings() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("f3d:item_kind"),
        NativeOption::Text(literal(text("insert"))),
    )])
}

fn joint_offsets() -> Vec<JointOffset> {
    vec![
        JointOffset {
            x: Some(literal(length(1.0))),
            y: Some(parameter(2)),
            z: Some(literal(length(-3.0))),
            angle: Some(literal(angle(0.5))),
        },
        JointOffset {
            x: None,
            y: None,
            z: None,
            angle: None,
        },
    ]
}

fn length_bounds() -> Vec<Bounds<Length>> {
    vec![
        Bounds {
            min: Some(literal(length(-5.0))),
            max: Some(literal(length(5.0))),
        },
        Bounds {
            min: None,
            max: Some(parameter(3)),
        },
    ]
}

fn angle_bounds() -> Vec<Bounds<Angle>> {
    vec![
        Bounds {
            min: Some(literal(angle(-1.0))),
            max: None,
        },
        Bounds {
            min: Some(parameter(4)),
            max: Some(literal(angle(1.0))),
        },
    ]
}

fn axis_limits() -> Vec<AxisLimits> {
    vec![
        AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits: angle_bounds().pop(),
            rest: Some(literal(angle(0.1))),
        },
        AxisLimits::Rotation {
            axis: FrameAxis::X,
            limits: None,
            rest: Some(parameter(5)),
        },
        AxisLimits::Translation {
            axis: FrameAxis::Y,
            limits: length_bounds().pop(),
            rest: Some(literal(length(2.0))),
        },
        AxisLimits::Translation {
            axis: FrameAxis::Z,
            limits: length_bounds().pop(),
            rest: None,
        },
    ]
}

fn joint_drives() -> Vec<JointDrive> {
    vec![
        JointDrive {
            axis: DriveAxis::Rotation { axis: FrameAxis::Z },
            mode: DriveMode::Force,
            target_position: Some(real(0.5)),
            target_velocity: Some(real(-1.5)),
            stiffness: Some(non_negative_real(100.0)),
            damping: Some(non_negative_real(0.0)),
            max_force: Some(non_negative_real(0.0)),
        },
        JointDrive {
            axis: DriveAxis::Translation { axis: FrameAxis::Y },
            mode: DriveMode::Acceleration,
            target_position: None,
            target_velocity: None,
            stiffness: None,
            damping: None,
            max_force: None,
        },
    ]
}

fn couplings() -> Vec<Coupling> {
    vec![
        Coupling::Gear {
            ratio: Some(literal(real(2.0))),
            radii: [Some(literal(length(10.0))), Some(parameter(9))],
        },
        Coupling::Belt {
            ratio: None,
            radii: [None, Some(literal(length(4.0)))],
        },
        Coupling::RackPinion {
            ratio: Some(literal(real(0.1))),
            pitch_radius: Some(literal(length(8.0))),
        },
        Coupling::RackPinion {
            ratio: None,
            pitch_radius: None,
        },
        Coupling::Screw {
            pitch: Some(literal(length(1.25))),
        },
        Coupling::Screw { pitch: None },
        Coupling::Native(text("usd:coupled_hinge")),
    ]
}

fn joint_kinds() -> Vec<JointKind> {
    vec![
        JointKind::Motion {
            motion: JointMotion::Revolute { axis: FrameAxis::Z },
            axes: Some(Box::new(frame_construction(NameKind::Face))),
            offset: joint_offsets().remove(0),
            limits: axis_limits(),
            drives: joint_drives(),
        },
        JointKind::Motion {
            motion: JointMotion::Rigid,
            axes: None,
            offset: joint_offsets().remove(1),
            limits: Vec::new(),
            drives: Vec::new(),
        },
        JointKind::Coincident {
            offset: Some(literal(length(0.5))),
        },
        JointKind::Coincident { offset: None },
        JointKind::Concentric,
        JointKind::Insert {
            offset: Some(parameter(10)),
        },
        JointKind::Insert { offset: None },
        JointKind::Distance {
            distance: Some(literal(length(3.0))),
            limits: length_bounds().pop(),
        },
        JointKind::Distance {
            distance: None,
            limits: None,
        },
        JointKind::Angle {
            angle: Some(literal(angle(0.75))),
            limits: angle_bounds().pop(),
        },
        JointKind::Angle {
            angle: None,
            limits: None,
        },
        JointKind::Parallel,
        JointKind::Perpendicular,
        JointKind::Tangent {
            contact: Some(TangentContact::Inside),
        },
        JointKind::Tangent { contact: None },
        JointKind::PointOnAxis {
            distance: Some(literal(length(2.0))),
        },
        JointKind::PointOnAxis { distance: None },
        JointKind::Symmetric {
            plane: plane_construction(NameKind::Face),
        },
        JointKind::Width {
            pair: Box::new([
                JointConnector::Plane(plane_construction(NameKind::Face)),
                JointConnector::Entity(selection(11)),
            ]),
            mode: Some(WidthMode::Free),
        },
        JointKind::Width {
            pair: Box::new([
                JointConnector::Entity(selection(12)),
                JointConnector::Entity(selection(13)),
            ]),
            mode: None,
        },
        JointKind::Slot {
            position: Some(SlotPosition::Centered),
            lock_rotation: Some(literal(true)),
        },
        JointKind::Slot {
            position: None,
            lock_rotation: None,
        },
        JointKind::Path {
            position: Some(PathPosition::Free),
            pitch_yaw: path_axis_controls().pop(),
            roll: path_roll_controls().pop(),
        },
        JointKind::Path {
            position: None,
            pitch_yaw: None,
            roll: None,
        },
        JointKind::Coupling {
            coupling: Coupling::Screw { pitch: None },
            joints: Some(selection(14)),
        },
        JointKind::Coupling {
            coupling: couplings().remove(0),
            joints: None,
        },
        JointKind::Native(text("creo:1450")),
    ]
}

fn joints() -> Vec<Joint> {
    vec![
        Joint {
            connectors: [
                JointConnector::Frame(frame_construction(NameKind::Face)),
                JointConnector::Frame(frame_construction(NameKind::Face)),
            ],
            kind: joint_kinds().remove(0),
            alignment: Some(Alignment::Opposed),
            native_options: options(),
            source_settings: settings(),
        },
        Joint {
            connectors: [
                JointConnector::Entity(unread()),
                JointConnector::Point(point_construction(NameKind::Face)),
            ],
            kind: JointKind::Concentric,
            alignment: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    ]
}

fn places() -> Vec<Place> {
    vec![
        Place {
            occurrence: occurrence(1),
            placement: Some(frame_construction(NameKind::Face)),
            scale: Some(ScaleFactors::Uniform(parameter(9))),
            base: Some(PlacementBase::OwnOccurrence),
            constraints: joints(),
            packaged: Some(false),
            native_options: options(),
            source_settings: settings(),
        },
        Place {
            occurrence: occurrence(2),
            placement: None,
            scale: None,
            base: None,
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
        Place {
            occurrence: occurrence(5),
            placement: Some(frame_construction(NameKind::Face)),
            scale: Some(ScaleFactors::PerAxis {
                factors: [2.0, -1.0, 0.5]
                    .map(|factor| Some(literal(NonZeroReal::new(factor).unwrap()))),
                frame: None,
            }),
            base: Some(PlacementBase::Parent),
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    ]
}

/// §6.7: `Place.scale` is written after `placement`, a per-axis one with no
/// frame is its factors alone, and `null` is refused.
#[test]
fn a_place_states_the_scale_composed_with_its_placement() {
    let place = places().remove(2);
    let value = to_value(&place);
    let text = json::to_string(&place).unwrap();
    let at = |key: &str| text.find(&format!("\"{key}\":")).unwrap();
    assert!(at("placement") < at("scale") && at("scale") < at("base"));
    assert_eq!(
        value["scale"],
        json!({"kind": "per_axis", "value": {"factors": [
            {"kind": "literal", "value": 2.0},
            {"kind": "literal", "value": -1.0},
            {"kind": "literal", "value": 0.5},
        ]}})
    );
    assert!(to_value(&places().remove(1)).get("scale").is_none());
    let mut text = value.clone();
    text["scale"] = serde_json::Value::Null;
    assert!(refuses::<Place>(&text.to_string()).contains("scale"));
}

fn occurrence_path(keys: &[u32]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|&key| PathStep {
                occurrence: StepRef::Occurrence(occurrence(key)),
                configuration: None,
            })
            .collect(),
    )
}

fn rigid_groups() -> Vec<RigidGroup> {
    vec![
        RigidGroup {
            members: BTreeSet::from([
                occurrence_path(&[]),
                occurrence_path(&[5]),
                occurrence_path(&[5, 6]),
            ]),
            native_options: options(),
            source_settings: settings(),
        },
        RigidGroup {
            members: BTreeSet::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    ]
}

/// §2.5: each value has one spelling, so a unit variant of an adjacently
/// tagged enum is its `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 1] =
        [("ContextEffect", unit_variants::reads::<ContextEffect>)];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/assembly.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}

#[test]
fn rigid_group_members_are_a_sorted_set_that_refuses_repeats() {
    let group = rigid_groups().remove(0);
    let mut wire = to_value(&group);
    let members = wire["members"].as_array().unwrap().clone();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0], json!([]));
    wire["members"] = json!([members[1], members[1]]);
    assert!(refuses::<RigidGroup>(&wire.to_string()).contains("twice"));
}
