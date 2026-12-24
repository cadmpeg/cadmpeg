// SPDX-License-Identifier: Apache-2.0
//! Operands of compact features over synthetic named records (`catia.md`
//! §7.3.3).

use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::{codec::DecodeOptions, design::parameter::ParameterOwner};
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use crate::design_v11::tests::{container, decode, design_findings, entity, has_loss, member};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    escaped, named_part, named_stream, stream_with_catalog_values, NamedEntity, Property, Stored,
    ValuedEntity,
};
use crate::test_support::test_parameters::text;

pub(super) const PLANE: u8 = 4;
/// The feature under test.
pub(super) const USER: u8 = 5;
pub(super) const SKETCH: u8 = 8;
const PROFILE: u8 = 9;

/// A decode with no design finding.
pub(super) fn admit(stream: &[u8]) -> EditableDecodeResult {
    let result = decode(outer_container_catpart(stream).0, &DecodeOptions::default());
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert!(
        !result.ir().design.features.is_empty(),
        "{:?}",
        result.report().losses
    );
    result
}

/// A part whose body lists the feature `user` alone.
pub(super) fn user(user: NamedEntity, operands: Vec<NamedEntity>) -> EditableDecodeResult {
    let mut records = vec![user];
    records.extend(operands);
    admit(&named_part(&[USER], records))
}

pub(super) fn operation(ir: &CadIr, entity_id: u8) -> Value {
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == u32::from(entity_id))
        .expect("the stated feature");
    to_value(&feature.definition.operation).unwrap()["value"].clone()
}

/// The kind of a picked target, and the entity of a target that is no
/// native record.
fn target(pick: &Value) -> String {
    let target = &pick["target"];
    let kind = target["kind"].as_str().unwrap();
    let value = &target["value"];
    let id = [value, &value["feature"], &value["sketch"]]
        .into_iter()
        .find_map(Value::as_str);
    match id {
        Some(id) => format!("{kind} {}", entity(id)),
        None => kind.to_owned(),
    }
}

/// The anchor kind and the targets of a selection.
pub(super) fn picks(selection: &Value) -> (String, Vec<String>) {
    (
        selection["at"]["kind"].as_str().unwrap().to_owned(),
        selection["picks"]["value"]
            .as_array()
            .expect("named picks")
            .iter()
            .map(target)
            .collect(),
    )
}

/// The selection of a construction with one input.
pub(super) fn built(construction: &Value) -> (String, Vec<String>) {
    let inputs = construction["inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 1);
    picks(&inputs[0]["reference"]["value"])
}

pub(super) fn input(targets: &[&str]) -> (String, Vec<String>) {
    at("input", targets)
}

pub(super) fn at(anchor: &str, targets: &[&str]) -> (String, Vec<String>) {
    (
        anchor.to_owned(),
        targets.iter().map(|target| (*target).to_owned()).collect(),
    )
}

/// The stored expression of the parameter that a dimension names.
pub(super) fn stored(result: &EditableDecodeResult, dimension: &Value) -> String {
    assert_eq!(dimension["kind"], "parameter", "{dimension}");
    let parameter = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| dimension["value"] == parameter.id.as_str())
        .expect("a stated parameter");
    text(parameter)
}

pub(super) fn length(entity_id: u8, name: &'static str, value: f64) -> NamedEntity {
    NamedEntity::new(entity_id, "LENGTH")
        .named(name)
        .stores(Stored::Real(value))
}

pub(super) fn angle(entity_id: u8, name: &'static str, degrees: f64) -> NamedEntity {
    NamedEntity::new(entity_id, "ANGLE")
        .named(name)
        .stores(Stored::Real(degrees))
}

pub(super) fn integer(entity_id: u8, name: &'static str, value: u8) -> NamedEntity {
    NamedEntity::new(entity_id, "Integer")
        .named(name)
        .stores(Stored::Integer(value))
}

fn kind(entity_id: u8, class: &'static str, value: u8) -> NamedEntity {
    NamedEntity::new(entity_id, class).stores(Stored::Integer(value))
}

pub(super) fn sketch() -> NamedEntity {
    NamedEntity::new(SKETCH, "PRTSketch")
        .named("Sketch")
        .owned_by(PROFILE)
}

fn profile() -> NamedEntity {
    NamedEntity::new(PROFILE, "Profile").list("ProfileList", &[SKETCH])
}

/// The limit `entity_id` with its length and its kind in the next two
/// entities.
fn limit(entity_id: u8, value: f64, stored: u8) -> [NamedEntity; 3] {
    [
        NamedEntity::new(entity_id, "Limit")
            .one("Length", entity_id + 1)
            .one("Type", entity_id + 2),
        length(entity_id + 1, "Length", value),
        kind(entity_id + 2, "PrismLimitType", stored),
    ]
}

fn pad() -> NamedEntity {
    NamedEntity::new(USER, "Pad")
        .one("Profile", PROFILE)
        .one("EndLimit", 10)
        .one("StartLimit", 13)
        .one("Direction", 16)
}

fn direction(reversed: u8) -> NamedEntity {
    NamedEntity::new(16, "Axis1")
        .one("Direction", PROFILE)
        .property("Rev", Property::Integer(reversed))
}

fn pad_operands(end: [NamedEntity; 3]) -> Vec<NamedEntity> {
    let mut records = vec![sketch(), profile(), direction(1)];
    records.extend(end);
    records.extend(limit(13, 2.0, 0));
    records
}

fn body(ir: &CadIr) -> (Vec<(&'static str, u32)>, Option<Rollback>) {
    let Container::Ordered {
        members, rollback, ..
    } = container(ir, "catia:", 3)
    else {
        panic!("an ordered body");
    };
    (members.iter().map(member).collect(), rollback.clone())
}

/// A pad sweeps the one sketch of its profile between its two lengths. The
/// sketch that no list holds is a member right before the pad.
#[test]
fn a_pad_sweeps_its_sketch_between_its_limits() {
    let result = user(pad(), pad_operands(limit(10, 12.5, 0)));
    let ir = result.ir();
    let pad = operation(ir, USER);
    assert_eq!(picks(&pad["profile"]), input(&["sketch 8"]));
    assert_eq!(pad["direction"]["kind"], "profile_normal");
    assert_eq!(pad["direction"]["reversed"]["value"], true);
    let span = &pad["span"];
    assert_eq!(span["kind"], "between");
    assert_eq!(stored(&result, &span["end"]["value"]), "12.5[mm]");
    assert_eq!(stored(&result, &span["start"]["value"]), "2[mm]");
    assert_eq!(
        body(ir).0,
        [("feature", u32::from(SKETCH)), ("feature", u32::from(USER))]
    );
    let owners = ir
        .design
        .parameters
        .iter()
        .map(|parameter| match &parameter.owner {
            Some(ParameterOwner::Feature(owner)) => entity(owner.as_str()),
            other => panic!("a feature owner: {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(owners, [5, 5]);
    for code in [
        CatiaLossCode::DesignLimitKindAssumed,
        CatiaLossCode::DesignLimitUnread,
        CatiaLossCode::DesignFeaturesUngrouped,
    ] {
        assert!(!has_loss(&result, code, ""), "{code:?}");
    }
}

/// Kind 2 ends at the next face, kinds 3 and 6 end at the last material, kinds
/// 4 and 5 end at the element that `Init` selects, and any other kind is
/// stated as stored.
#[test]
fn a_limit_kind_selects_the_end_of_a_pad() {
    for (stored, end, code) in [
        (2, "next", CatiaLossCode::DesignLimitKindAssumed),
        (3, "last", CatiaLossCode::DesignLimitKindAssumed),
        (6, "last", CatiaLossCode::DesignLimitKindAssumed),
        (4, "to_plane", CatiaLossCode::DesignLimitKindAssumed),
        (5, "to_plane", CatiaLossCode::DesignLimitKindAssumed),
        (7, "native", CatiaLossCode::DesignLimitUnread),
    ] {
        let mut end_limit = limit(10, 12.5, stored);
        end_limit[0] = end_limit[0].clone().one("Init", PLANE);
        let result = user(pad(), pad_operands(end_limit));
        let limit = operation(result.ir(), USER)["span"]["end"].clone();
        assert_eq!(limit["kind"], end, "kind {stored}");
        assert!(has_loss(&result, code, ""), "kind {stored}");
        match end {
            "to_plane" => assert_eq!(built(&limit["value"]), at("current", &["datum 4"])),
            "native" => assert_eq!(limit["value"], "PrismLimitType 7"),
            _ => {}
        }
    }
}

/// An extrude whose end lies before its start runs the other way, between the
/// same two planes.
#[test]
fn a_pad_with_a_negative_depth_runs_the_other_way() {
    let result = user(pad(), pad_operands(limit(10, -12.5, 0)));
    let pad = operation(result.ir(), USER);
    assert_eq!(pad["direction"]["reversed"]["value"], false);
    for end in ["start", "end"] {
        assert_eq!(pad["span"][end]["kind"], "amount");
        assert_eq!(pad["span"][end]["value"]["kind"], "negated", "{end}");
    }
}

/// A direction record without `Rev` leaves the sense unread, and a direction
/// that selects an element is parallel to it.
#[test]
fn a_pad_runs_along_the_element_of_its_direction() {
    for (along, kind) in [(PROFILE, "profile_normal"), (PLANE, "along")] {
        let mut operands = pad_operands(limit(10, 12.5, 0));
        operands[2] = NamedEntity::new(16, "Axis1").one("Direction", along);
        let result = user(pad(), operands);
        let direction = operation(result.ir(), USER)["direction"].clone();
        assert_eq!(direction["kind"], kind);
        assert!(direction["reversed"].is_null());
        if along == PLANE {
            assert_eq!(built(&direction["direction"]), at("current", &["datum 4"]));
        }
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignOperandSenseAssumed, ""),
            along == PLANE
        );
    }
}

/// A direction with stored components has them, against `Rev`.
#[test]
fn a_pad_runs_along_stored_components() {
    for (reversed, z) in [(0, 1.0), (1, -1.0)] {
        let mut operands = pad_operands(limit(10, 12.5, 0));
        operands[2] = NamedEntity::new(16, "Axis1")
            .one("Direction", 17)
            .property("Rev", Property::Integer(reversed));
        operands.push(
            NamedEntity::new(17, "Direction")
                .property("DX", Property::Reals(vec![0.0]))
                .property("DY", Property::Reals(vec![0.0]))
                .property("DZ", Property::Reals(vec![1.0])),
        );
        let result = user(pad(), operands);
        let direction = operation(result.ir(), USER)["direction"].clone();
        let value = &direction["direction"]["inputs"][0]["value"];
        assert_eq!(value["kind"], "components", "{direction}");
        assert_eq!(value["value"]["z"]["value"], z);
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignOperandSenseAssumed,
            ""
        ));
    }
}

/// An axis of a sketch is a selected element of that sketch, also where the
/// sketch is not the profile. A wireframe feature that no list holds is a
/// member of the part's group. An element of another document stays native.
#[test]
fn a_pad_runs_along_an_element_that_no_list_holds() {
    let along = |record: NamedEntity| {
        let mut operands = pad_operands(limit(10, 12.5, 0));
        operands[2] = NamedEntity::new(16, "Axis1").one("Direction", 17);
        operands.push(record);
        operands.push(NamedEntity::new(18, "SketchSupport").owned_by(SKETCH));
        let result = user(pad(), operands);
        let direction = operation(result.ir(), USER)["direction"]["direction"].clone();
        (built(&direction), result)
    };
    let (axis, _) = along(NamedEntity::new(17, "2DAxis_HDirection").owned_by(18));
    assert_eq!(axis, input(&["sketch_frame 8"]));
    let (nested, result) = along(NamedEntity::new(17, "GSMIntersect"));
    assert_eq!(nested, at("pinned", &["feature_result 17"]));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignFeaturesUngrouped,
        ""
    ));
    let (external, result) =
        along(NamedEntity::new(17, "2DDatum").one("FromExternalSpecification", 18));
    assert_eq!(external, input(&["native"]));
    assert!(has_loss(&result, CatiaLossCode::DesignPickExternal, ""));
}

#[test]
fn external_records_stay_native_skip_labels_and_nesting_and_deduplicate() {
    // 1. External FeatureREDGE carrying an unread Label must stay native without charging DesignNamesUnstated.
    let mut operands = pad_operands(limit(10, 12.5, 0));
    operands[2] = NamedEntity::new(16, "Axis1").one("Direction", 17);
    operands.push(
        NamedEntity::new(17, "FeatureREDGE")
            .one("FromExternalSpecification", 19)
            .one("Label", 20),
    );
    operands.push(NamedEntity::new(19, "ExternalLink"));
    operands.push(NamedEntity::new(20, "BrpRsur").one("_Support", 21));
    operands.push(
        NamedEntity::new(21, "ShortBrpLocation")
            .property("_Label", Property::Octets(b"2(T,2)".to_vec()))
            .list("_SpecList", &[USER])
            .property("_SpecList", Property::NoFields),
    );
    let result = user(pad(), operands);
    let direction = operation(result.ir(), USER)["direction"]["direction"].clone();
    assert_eq!(built(&direction), input(&["native"]));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignPickExternal,
        "1 selected record(s)"
    ));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));

    // 2. External unlisted GSMIntersect must not nest or charge DesignFeaturesUngrouped.
    let mut operands = pad_operands(limit(10, 12.5, 0));
    operands[2] = NamedEntity::new(16, "Axis1").one("Direction", 17);
    operands.push(NamedEntity::new(17, "GSMIntersect").one("FromExternalSpecification", 19));
    operands.push(NamedEntity::new(19, "ExternalLink"));
    let result = user(pad(), operands);
    let direction = operation(result.ir(), USER)["direction"]["direction"].clone();
    assert_eq!(built(&direction), input(&["native"]));
    assert!(!result
        .ir()
        .design
        .features
        .iter()
        .any(|f| entity(f.id.as_str()) == 17));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignFeaturesUngrouped,
        ""
    ));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignPickExternal,
        "1 selected record(s)"
    ));

    // 3. External GSMPlane listed in an unordered set stays native when picked, and repeated picks count once.
    let stream = named_stream(&[
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3, 21])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[USER]),
        NamedEntity::new(PLANE, "GSMPlane"),
        NamedEntity::new(21, "GSMTool").list("_FtrList", &[22]),
        NamedEntity::new(22, "GSMPlane").one("FromExternalSpecification", 23),
        NamedEntity::new(23, "ExternalLink"),
        NamedEntity::new(USER, "Split").one("SplitPlane", 22),
    ]);
    let result = admit(&stream);
    let split = operation(result.ir(), USER);
    assert_eq!(picks(&split["mode"]["tools"]["tools"]), input(&["native"]));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignPickExternal,
        "1 selected record(s)"
    ));

    let mut p_ops = pad_operands(limit(10, 12.5, 0));
    p_ops[2] = NamedEntity::new(16, "Axis1").one("Direction", 17);
    p_ops[3] = NamedEntity::new(10, "SimpleLimit")
        .one("Type", 23)
        .one("Init", 17);
    p_ops.push(NamedEntity::new(17, "GSMPlane").one("FromExternalSpecification", 19));
    p_ops.push(NamedEntity::new(19, "ExternalLink"));
    p_ops.push(NamedEntity::new(23, "Integer").stores(Stored::Integer(4)));
    let result = user(pad(), p_ops);
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignPickExternal,
        "1 selected record(s)"
    ));
}

/// A member of a set selects the result of a member of another set in the
/// current state.
#[test]
fn a_member_of_a_set_selects_the_result_of_another_set() {
    let result = admit(&named_stream(&[
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3, 21, 24])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody"),
        NamedEntity::new(PLANE, "GSMPlane"),
        NamedEntity::new(21, "GSMTool").list("_FtrList", &[22]),
        NamedEntity::new(22, "GSMExtrude"),
        NamedEntity::new(24, "GSMTool").list("_FtrList", &[25, USER]),
        NamedEntity::new(25, "GSMExtrude"),
        NamedEntity::new(USER, "GSMAssemble").list("Elements", &[22, 25]),
    ]));
    let join = operation(result.ir(), USER);
    assert_eq!(
        picks(&join["elements"]),
        at("current", &["feature_result 22", "feature_result 25"])
    );
}

/// `Thin` one marks a thin wall, and `NeutralFiber` one centers it. The two
/// thicknesses are stored without a wall also.
#[test]
fn a_thin_pad_has_a_wall_about_its_profile() {
    for (thin, neutral, thickness) in [
        (0, 0, None),
        (1, 0, Some("offsets")),
        (1, 1, Some("symmetric")),
    ] {
        let mut operands = pad_operands(limit(10, 12.5, 0));
        operands.push(length(20, "ThickThin1", 2.0));
        operands.push(length(21, "ThickThin2", 0.5));
        let result = user(
            pad()
                .one("ThickThin1", 20)
                .one("ThickThin2", 21)
                .property("Thin", Property::Integer(thin))
                .property("NeutralFiber", Property::Integer(neutral)),
            operands,
        );
        let output = operation(result.ir(), USER)["output"].clone();
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignThicknessSideAssumed, ""),
            thickness.is_some()
        );
        let Some(kind) = thickness else {
            assert!(output["body"].is_null());
            continue;
        };
        assert_eq!(output["body"]["kind"], "thin");
        let wall = &output["body"]["thickness"];
        assert_eq!(wall["kind"], kind);
        let value = &wall["value"];
        if kind == "offsets" {
            assert_eq!(stored(&result, &value["inside"]), "2[mm]");
            assert_eq!(stored(&result, &value["outside"]), "0.5[mm]");
        } else {
            assert_eq!(stored(&result, value), "2[mm]");
        }
    }
}

/// A profile that lists another element than a sketch selects that element.
#[test]
fn a_pad_sweeps_a_curve_that_is_no_sketch() {
    let mut operands = pad_operands(limit(10, 12.5, 0));
    operands[1] = NamedEntity::new(PROFILE, "Profile").list("ProfileList", &[20]);
    operands.push(NamedEntity::new(20, "GSMCircle"));
    let result = admit(&named_part(&[20, USER], {
        let mut records = vec![pad()];
        records.extend(operands);
        records
    }));
    let pad = operation(result.ir(), USER);
    assert_eq!(picks(&pad["profile"]), input(&["feature_result 20"]));
}

/// A profile that lists an edge of a sketch curve sweeps that curve.
#[test]
fn a_pad_sweeps_a_selected_sketch_curve() {
    let mut operands = pad_operands(limit(10, 12.5, 0));
    operands[0] = sketch().roster("_FtrList", &[6, 20]);
    operands[1] = NamedEntity::new(PROFILE, "Profile").list("ProfileList", &[21]);
    operands.extend([
        NamedEntity::new(6, "SolveManager"),
        NamedEntity::new(20, "2DLine")
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
            )
            .property("ReportName", Property::Integers(vec![1, 0, 3])),
        NamedEntity::new(21, "FeatureWIREREDGE").one("Label", 22),
        NamedEntity::new(22, "BrpWire").one("_Support", 23),
        NamedEntity::new(23, "ShortBrpLocation")
            .list("_SpecList", &[SKETCH])
            .property("_Label", Property::Octets(b"2(E,3)".to_vec())),
    ]);
    let result = user(pad(), operands);
    let ir = result.ir();
    let pad = operation(ir, USER);
    let target = &pad["profile"]["picks"]["value"][0]["target"];
    assert_eq!(target["kind"], "sketch_entity");
    assert_eq!(target["value"], ir.design.sketch_entities[0].id.as_str());
}

/// A split keeps the side that the normal of its tool points to for the
/// `SplitType` zero, and the other side for one.
#[test]
fn a_split_keeps_the_side_of_its_type() {
    for (stored, against) in [(Some(0), Some(false)), (Some(1), Some(true)), (None, None)] {
        let mut split = NamedEntity::new(USER, "Split").one("SplitPlane", PLANE);
        if let Some(stored) = stored {
            split = split.property("SplitType", Property::Integer(stored));
        }
        let result = user(split, Vec::new());
        let kept = operation(result.ir(), USER)["mode"]["kept"].clone();
        assert_eq!(kept["value"]["side"]["value"].as_bool(), against);
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignSurfaceSideAssumed, ""),
            against.is_some()
        );
    }
}

/// A sketch that the body lists after its first user is a member right
/// before that user. The in-work position follows the stored list.
#[test]
fn a_sketch_listed_after_its_user_moves_before_it() {
    let mut records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3])
            .one("CurrentFeature", SKETCH)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[USER, SKETCH, 20]),
        NamedEntity::new(PLANE, "GSMPlane"),
        pad(),
        NamedEntity::new(20, "Pad"),
    ];
    records.extend(pad_operands(limit(10, 12.5, 0)));
    let result = admit(&named_stream(&records));
    let (members, rollback) = body(result.ir());
    assert_eq!(members, [("feature", 8), ("feature", 5), ("feature", 20)]);
    let Some(Rollback::Before(next)) = rollback else {
        panic!("a rollback before the member after the sketch: {rollback:?}");
    };
    assert_eq!(member(&next), ("feature", 20));
}

/// A feature of a second body picks the sketch in the state right after it.
#[test]
fn a_sketch_of_another_body_is_picked_after_its_feature() {
    let mut records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3, 21])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[USER]),
        NamedEntity::new(PLANE, "GSMPlane"),
        NamedEntity::new(21, "MechanicalTool").list("_FtrList", &[22]),
        NamedEntity::new(22, "Pad").one("Profile", PROFILE),
        pad(),
    ];
    records.extend(pad_operands(limit(10, 12.5, 0)));
    let result = admit(&named_stream(&records));
    let other = operation(result.ir(), 22);
    assert_eq!(picks(&other["profile"]), at("pinned", &["sketch 8"]));
}

/// A shaft turns its sketch about the sketch axis that `Axis` selects. A
/// partial turn has an assumed sense, and a full turn has none.
#[test]
fn a_shaft_turns_about_an_axis_of_its_sketch() {
    for (degrees, assumed) in [(360.0, false), (90.0, true)] {
        let result = user(
            NamedEntity::new(USER, "Shaft")
                .one("Profile", PROFILE)
                .one("EndAngle", 10)
                .one("StartAngle", 11)
                .one("Axis", 12),
            vec![
                sketch().one("AbsoluteAxis", 14),
                profile(),
                angle(10, "FirstAngle", degrees),
                angle(11, "SecondAngle", 0.0),
                NamedEntity::new(12, "Axis1").one("Direction", 13),
                NamedEntity::new(13, "2DAxis_VDirection").one("PlanarSupport", 14),
                NamedEntity::new(14, "SketchSupport").property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 7.0, 8.0, 9.0]),
                ),
            ],
        );
        let shaft = operation(result.ir(), USER);
        assert_eq!(built(&shaft["axis"]), input(&["sketch_frame 8"]));
        let pick = &shaft["axis"]["inputs"][0]["reference"]["value"]["picks"]["value"][0];
        assert_eq!(pick["target"]["value"]["entity"], "y_axis");
        assert_eq!(
            stored(&result, &shaft["span"]["end"]["value"]),
            format!("{degrees}[deg]")
        );
        assert_eq!(stored(&result, &shaft["span"]["start"]["value"]), "0[deg]");
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignOperandSenseAssumed, ""),
            assumed
        );
    }
}

/// A part whose body lists the sketch and `user`, and whose profile record
/// states the sketch with the identity of the body or with a different one.
fn stating(user: NamedEntity, same: bool, operands: Vec<NamedEntity>) -> EditableDecodeResult {
    let listed = 0x1000 + u32::from(SKETCH);
    let identity = if same { listed } else { listed ^ 1 };
    let mut records = vec![
        user,
        sketch()
            .roster("_FtrList", &[6, 40])
            .one("AbsoluteAxis", 41),
        NamedEntity::new(PROFILE, "Profile").member("ProfileList", SKETCH, identity),
        NamedEntity::new(6, "SolveManager"),
        NamedEntity::new(40, "2DLine")
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
            )
            .property("ReportName", Property::Integers(vec![1, 0, 3])),
        NamedEntity::new(41, "SketchSupport").owned_by(SKETCH),
    ];
    records.extend(operands);
    let result = admit(&named_part(&[SKETCH, USER], records));
    assert_eq!(
        has_loss(&result, CatiaLossCode::DesignProfileIdentityMismatch, ""),
        !same
    );
    result
}

/// The records that select a line of the sketch, from the record `edge`.
fn sketch_edge(edge: u8) -> [NamedEntity; 3] {
    [
        NamedEntity::new(edge, "FeatureWIREREDGE").one("Label", edge + 1),
        NamedEntity::new(edge + 1, "BrpWire").one("_Support", edge + 2),
        NamedEntity::new(edge + 2, "ShortBrpLocation")
            .list("_SpecList", &[SKETCH])
            .property("_Label", Property::Octets(b"2(E,3)".to_vec())),
    ]
}

/// A revolve whose profile states another identity for its sketch than the
/// body takes no axis and no line of that sketch.
#[test]
fn a_revolve_takes_no_axis_of_a_sketch_that_its_profile_withholds() {
    let principal = |class| vec![NamedEntity::new(21, class).one("PlanarSupport", 41)];
    for class in ["Shaft", "Groove"] {
        for (direction, kind) in [
            (principal("2DAxis_HDirection"), "sketch_frame"),
            (principal("2DAxis_VDirection"), "sketch_frame"),
            (sketch_edge(21).to_vec(), "sketch_entity"),
        ] {
            for same in [true, false] {
                let mut operands = vec![NamedEntity::new(20, "Axis1").one("Direction", 21)];
                operands.extend(direction.clone());
                let revolve = NamedEntity::new(USER, class)
                    .one("Profile", PROFILE)
                    .one("Axis", 20);
                let result = stating(revolve, same, operands);
                let revolve = operation(result.ir(), USER);
                let pick = &revolve["axis"]["inputs"][0]["reference"]["value"]["picks"]["value"][0];
                let expected = if same { kind } else { "native" };
                assert_eq!(pick["target"]["kind"], expected, "{class} {kind}");
            }
        }
    }
}

/// An axis of a sketch that the profile does not withhold stays a pick.
#[test]
fn a_revolve_keeps_the_axis_of_another_sketch() {
    let shaft = NamedEntity::new(USER, "Shaft")
        .one("Profile", PROFILE)
        .one("Axis", 20);
    let result = stating(
        shaft,
        false,
        vec![
            NamedEntity::new(20, "Axis1").one("Direction", 21),
            NamedEntity::new(21, "2DAxis_VDirection").one("PlanarSupport", 23),
            NamedEntity::new(22, "PRTSketch").named("Sketch"),
            NamedEntity::new(23, "SketchSupport").owned_by(22),
        ],
    );
    let shaft = operation(result.ir(), USER);
    assert_eq!(built(&shaft["axis"]).1, ["sketch_frame 22"]);
    assert_eq!(picks(&shaft["profile"]), input(&["native"]));
}

/// The direction of a pad and the path of a rib follow the same rule, for the
/// whole sketch and for a part of it.
#[test]
fn a_sweep_takes_no_pick_of_a_sketch_that_its_profile_withholds() {
    let along = |entity| {
        vec![
            NamedEntity::new(20, "Axis1").one("Direction", entity),
            NamedEntity::new(24, "2DAxis_HDirection").one("PlanarSupport", 41),
        ]
    };
    for (selected, kind) in [(24, "sketch_frame"), (SKETCH, "sketch")] {
        for same in [true, false] {
            let pad = NamedEntity::new(USER, "Pad")
                .one("Profile", PROFILE)
                .one("Direction", 20);
            let result = stating(pad, same, along(selected));
            let direction = operation(result.ir(), USER)["direction"]["direction"].clone();
            let pick = &direction["inputs"][0]["reference"]["value"]["picks"]["value"][0];
            let expected = if same { kind } else { "native" };
            assert_eq!(pick["target"]["kind"], expected, "{kind}");
        }
    }
    for (selected, kind) in [(21, "sketch_entity"), (SKETCH, "sketch")] {
        for same in [true, false] {
            let rib = NamedEntity::new(USER, "Rib")
                .one("ExtendedProfile", PROFILE)
                .one("ExtendedCenterCurve", 20);
            let mut operands = vec![NamedEntity::new(20, "CenterCurve").one("Item", selected)];
            operands.extend(sketch_edge(21));
            let result = stating(rib, same, operands);
            let rib = operation(result.ir(), USER);
            let pick = &rib["path"]["picks"]["value"][0];
            let expected = if same { kind } else { "native" };
            assert_eq!(pick["target"]["kind"], expected, "{kind}");
        }
    }
}

/// The limit of a pad that selects the sketch, or its plane, is native. It
/// names the sketch as its owner where the profile does not withhold it.
#[test]
fn a_limit_names_no_sketch_that_the_profile_withholds() {
    for selected in [SKETCH, 41] {
        for same in [true, false] {
            let pad = NamedEntity::new(USER, "Pad")
                .one("Profile", PROFILE)
                .one("EndLimit", 10);
            let mut end = limit(10, 12.5, 4);
            end[0] = end[0].clone().one("Init", selected);
            let result = stating(pad, same, end.to_vec());
            let end = operation(result.ir(), USER)["span"]["end"].clone();
            assert_eq!(end["kind"], "to_geometry", "{end}");
            let target = &end["value"]["target"]["picks"]["value"][0]["target"];
            assert_eq!(target["kind"], "native", "{end}");
            assert_eq!(target["value"]["within"].is_null(), !same, "{end}");
        }
    }
}

/// A shaft without an `Axis`, or with one that has no direction, turns about
/// the center line of its sketch. That line is marked as an axis.
#[test]
fn a_shaft_turns_about_the_center_line_of_its_sketch() {
    let shaft = || NamedEntity::new(USER, "Shaft").one("Profile", PROFILE);
    turns_about_the_center_line(shaft());
    turns_about_the_center_line(shaft().one("Axis", 12));
}

fn turns_about_the_center_line(shaft: NamedEntity) {
    let result = user(
        shaft,
        vec![
            NamedEntity::new(12, "Axis1"),
            sketch()
                .roster("_FtrList", &[6, 10])
                .one("CurrentCenterLine", 10),
            profile(),
            NamedEntity::new(6, "SolveManager"),
            NamedEntity::new(10, "2DLine")
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
                )
                .property("MngFlgs", Property::Octets(vec![0x01])),
        ],
    );
    let ir = result.ir();
    let [line] = ir.design.sketch_entities.as_slice() else {
        panic!("one sketch entity");
    };
    assert_eq!(
        (line.construction, line.centerline),
        (Some(true), Some(true))
    );
    let axis = operation(ir, USER)["axis"].clone();
    let target = &axis["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"];
    assert_eq!(target["kind"], "sketch_entity");
    assert_eq!(target["value"], line.id.as_str());
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignSketchEntitiesUnread,
        ""
    ));
}

/// An axis that selects an edge of a sketch line is that line. An edge without
/// a sketch line stays a native pick.
#[test]
fn a_shaft_turns_about_a_selected_sketch_line() {
    let line = |entity_id, number| {
        NamedEntity::new(entity_id, "2DLine")
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
            )
            .property("ReportName", Property::Integers(vec![1, 0, number]))
    };
    for (number, external, selected) in [(2, false, Some(1)), (7, false, None), (2, true, None)] {
        let mut edge = NamedEntity::new(13, "FeatureWIREREDGE").one("Label", 14);
        if external {
            edge = edge.one("FromExternalSpecification", 16);
        }
        let mut entities = vec![
            sketch().roster("_FtrList", &[6, 10, 11]),
            profile(),
            NamedEntity::new(6, "SolveManager"),
            line(10, 1),
            line(11, 2),
            NamedEntity::new(12, "Axis1").one("Direction", 13),
            edge,
            NamedEntity::new(14, "BrpWire").one("_Support", 15),
            NamedEntity::new(15, "ShortBrpLocation")
                .list("_SpecList", &[SKETCH])
                .property(
                    "_Label",
                    Property::Octets(format!("2(E,{number})").into_bytes()),
                ),
        ];
        if external {
            entities.push(NamedEntity::new(16, "ExternalLink"));
        }
        let result = user(
            NamedEntity::new(USER, "Shaft")
                .one("Profile", PROFILE)
                .one("Axis", 12),
            entities,
        );
        let ir = result.ir();
        let axis = operation(ir, USER)["axis"].clone();
        let target = &axis["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"];
        let Some(at) = selected else {
            assert_eq!(target["kind"], "native");
            assert_eq!(
                has_loss(
                    &result,
                    CatiaLossCode::DesignPickExternal,
                    "1 selected record(s)"
                ),
                external
            );
            continue;
        };
        assert_eq!(target["kind"], "sketch_entity");
        let entity: &cadmpeg_ir::design::ops::sketch::SketchEntity<_> =
            &ir.design.sketch_entities[at];
        assert_eq!(target["value"], entity.id.as_str());
    }
}

/// A ribbon without a radius rounds its edges with the radius of the ribbon
/// before it.
#[test]
fn a_fillet_ribbon_without_a_radius_follows_the_one_before_it() {
    let result = user(
        NamedEntity::new(USER, "EdgeFillet").list("RibbonList", &[10, 11, 12]),
        vec![
            NamedEntity::new(10, "CstEdgeRibbon")
                .list("ObjectList", &[13])
                .one("Radius", 16),
            NamedEntity::new(11, "CstEdgeRibbon").list("ObjectList", &[14]),
            NamedEntity::new(12, "CstEdgeRibbon")
                .list("ObjectList", &[15])
                .one("Radius", 17),
            NamedEntity::new(13, "FeatureREDGE"),
            NamedEntity::new(14, "FeatureREDGE"),
            NamedEntity::new(15, "FeatureREDGE"),
            length(16, "Radius", 2.0),
            length(17, "Radius", 3.0),
        ],
    );
    let fillet = operation(result.ir(), USER);
    let sets = fillet["sets"].as_array().unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(picks(&sets[0]["edges"]), input(&["native", "native"]));
    assert_eq!(
        stored(&result, &sets[0]["section"]["size"]["value"]),
        "2[mm]"
    );
    assert_eq!(picks(&sets[1]["edges"]), input(&["native"]));
    assert_eq!(
        stored(&result, &sets[1]["section"]["size"]["value"]),
        "3[mm]"
    );
}

/// A variable ribbon has a radius at each point that it lists. Without a list
/// it has the radius of the constant ribbon before it.
#[test]
fn a_variable_ribbon_states_a_radius_at_each_point() {
    let point = |entity_id, x| {
        NamedEntity::new(entity_id, "FeaturePOINTONEDGE")
            .property("XptOnEdge", Property::Reals(vec![x]))
            .property("YptOnEdge", Property::Reals(vec![0.0]))
            .property("ZptOnEdge", Property::Reals(vec![4.0]))
    };
    let result = user(
        NamedEntity::new(USER, "EdgeFillet").list("RibbonList", &[10, 11, 12]),
        vec![
            NamedEntity::new(10, "CstEdgeRibbon")
                .list("ObjectList", &[13])
                .one("Radius", 16),
            NamedEntity::new(11, "VarEdgeRibbon")
                .list("ObjectList", &[14])
                .list("FilletRadiusList", &[18, 19]),
            NamedEntity::new(12, "VarEdgeRibbon").list("ObjectList", &[13, 15]),
            NamedEntity::new(13, "FeatureREDGE"),
            NamedEntity::new(14, "FeatureREDGE"),
            NamedEntity::new(15, "FeatureREDGE"),
            length(16, "Radius", 2.0),
            length(17, "Radius", 3.0),
            NamedEntity::new(18, "FilletRadius")
                .one("Radius", 17)
                .one("Vertex", 21),
            NamedEntity::new(19, "FilletRadius")
                .one("Radius", 20)
                .one("Vertex", 22),
            length(20, "Radius", 0.0),
            point(21, 1.5),
            point(22, 2.5),
        ],
    );
    let fillet = operation(result.ir(), USER);
    let [constant, variable] = fillet["sets"].as_array().unwrap().as_slice() else {
        panic!("two sets");
    };
    assert_eq!(picks(&constant["edges"]), input(&["native", "native"]));
    assert_eq!(
        stored(&result, &constant["section"]["size"]["value"]),
        "2[mm]"
    );
    let size = &variable["section"]["size"];
    assert_eq!(size["kind"], "variable");
    let stations = size["value"]["points"].as_array().unwrap();
    let stated = stations
        .iter()
        .map(|station| {
            let at = &station["at"]["value"];
            assert_eq!(built(at), input(&["native"]));
            (
                at["resolved"]["x"].as_f64().unwrap(),
                stored(&result, &station["value"]),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stated,
        [(1.5, "3[mm]".to_owned()), (2.5, "0[mm]".to_owned())]
    );
    assert!(has_loss(&result, CatiaLossCode::DesignBlendSizeUnread, ""));
}

/// `Mode` 0 is two lengths. `Mode` 1 is a length and an angle, and so is a
/// ribbon without a mode.
#[test]
fn a_chamfer_mode_selects_the_form_of_its_size() {
    for (mode, form) in [
        (Some(0), "distances"),
        (Some(1), "distance_angle"),
        (None, "distance_angle"),
    ] {
        let mut ribbon = NamedEntity::new(10, "ChamferRibbon")
            .list("ObjectList", &[11])
            .one("Length1", 12)
            .one("Length2", 13)
            .one("Angle", 14);
        if let Some(mode) = mode {
            ribbon = ribbon.property("Mode", Property::Integer(mode));
        }
        let result = user(
            NamedEntity::new(USER, "Chamfer").list("RibbonList", &[10]),
            vec![
                ribbon,
                NamedEntity::new(11, "FeatureREDGE"),
                length(12, "Length1", 1.0),
                length(13, "Length2", 2.0),
                angle(14, "Angle", 45.0),
            ],
        );
        let size = operation(result.ir(), USER)["sets"][0]["size"].clone();
        assert_eq!(size["kind"], form);
        let (first, second) = match form {
            "distances" => ("first", "second"),
            _ => ("distance", "angle"),
        };
        assert_eq!(stored(&result, &size["value"][first]), "1[mm]");
        assert_eq!(
            stored(&result, &size["value"][second]),
            if mode == Some(0) { "2[mm]" } else { "45[deg]" }
        );
    }
}

/// A hole starts at the points of its sketch. `BottomType` 1 is a drill
/// point, and `TypeObject` is the recess at its start.
#[test]
fn a_hole_states_its_points_its_depth_and_its_recess() {
    let result = user(
        NamedEntity::new(USER, "Hole")
            .one("Sketch", SKETCH)
            .one("Diameter", 10)
            .one("StartLimit", 11)
            .one("TypeObject", 15)
            .property("BottomType", Property::Integer(1))
            .property("Type", Property::Integer(2)),
        vec![
            sketch().owned_by(USER),
            length(10, "Diameter", 5.0),
            NamedEntity::new(11, "HoleLimit")
                .one("Length", 12)
                .one("BottomAngle", 13)
                .one("Type", 14),
            length(12, "Depth", 10.0),
            angle(13, "Angle", 120.0),
            kind(14, "HoleLimitType", 0),
            NamedEntity::new(15, "HoleCounterBoredType")
                .one("Diameter", 16)
                .one("Depth", 17),
            length(16, "Diameter", 9.0),
            length(17, "Depth", 3.0),
        ],
    );
    let hole = operation(result.ir(), USER);
    assert_eq!(
        picks(&hole["positions"]["value"]["points"]),
        input(&["sketch 8"])
    );
    assert_eq!(stored(&result, &hole["extent"]["value"]), "10[mm]");
    let text = hole["shape"].to_string();
    for part in ["counterbore", "drill_point", "shoulder"] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignLimitKindAssumed,
        ""
    ));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignHoleRecessAssumed,
        ""
    ));
}

/// The kind 2 of a hole limit ends at the next face, the kinds 3 and 6 at the
/// last material, and the kinds 4 and 5 at the selected element. Another kind
/// keeps the stored depth.
#[test]
fn a_limit_kind_selects_the_end_of_a_hole() {
    for (stored, end) in [
        (3, "last"),
        (6, "last"),
        (4, "to_plane"),
        (5, "to_plane"),
        (2, "next"),
        (7, "amount"),
    ] {
        let result = user(
            NamedEntity::new(USER, "Hole").one("StartLimit", 11),
            vec![
                NamedEntity::new(11, "HoleLimit")
                    .one("Length", 12)
                    .one("Init", PLANE)
                    .one("Type", 14),
                length(12, "Depth", 10.0),
                kind(14, "HoleLimitType", stored),
            ],
        );
        let extent = operation(result.ir(), USER)["extent"].clone();
        assert_eq!(extent["kind"], end, "kind {stored}");
        assert!(has_loss(&result, CatiaLossCode::DesignLimitKindAssumed, ""));
    }
}

/// The `Mode` of a countersink names the two values that are current.
#[test]
fn a_countersink_states_the_values_of_its_mode() {
    for (mode, stated) in [
        (Some(0), ["angle", "depth"]),
        (Some(1), ["depth", "diameter"]),
        (Some(2), ["angle", "diameter"]),
        (None, ["angle", "diameter"]),
    ] {
        let mut recess = NamedEntity::new(15, "HoleCounterSunkType")
            .one("Diameter", 16)
            .one("Depth", 17)
            .one("Angle", 18);
        if let Some(mode) = mode {
            recess = recess.property("Mode", Property::Integer(mode));
        }
        let result = user(
            NamedEntity::new(USER, "Hole").one("TypeObject", 15),
            vec![
                recess,
                length(16, "Diameter", 9.0),
                length(17, "Depth", 3.0),
                angle(18, "Angle", 90.0),
            ],
        );
        let head = operation(result.ir(), USER)["shape"]["head"].clone();
        assert_eq!(head["kind"], "countersink");
        let cone = head["value"].as_object().unwrap();
        let mut held = cone
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        held.sort_unstable();
        assert_eq!(held, stated, "mode {mode:?}");
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignHoleRecessAssumed, ""),
            !matches!(mode, Some(0 | 2)),
            "mode {mode:?}"
        );
    }
}

fn label(entity_id: u8, name: &'static str, value: &'static str) -> NamedEntity {
    NamedEntity::new(entity_id, "String")
        .named(name)
        .stores(Stored::Text(value))
}

/// The lengths of a thread, and its hand.
fn thread_values(result: &EditableDecodeResult, thread: &Value) -> Vec<String> {
    let mut values = ["major_diameter", "minor_diameter", "pitch"]
        .into_iter()
        .filter(|name| !thread[*name].is_null())
        .map(|name| stored(result, &thread[name]))
        .collect::<Vec<_>>();
    values.push(stored(result, &thread["length"]["value"]));
    values.push(thread["hand"].to_string());
    values
}

/// A thread has its size from its standard, and a minor diameter that is less
/// than its major one. A size without a standard is an option.
#[test]
fn a_thread_states_its_size_and_its_length() {
    for (minor, standard) in [(4.1, true), (0.0, false)] {
        let mut thread = NamedEntity::new(USER, "Thread")
            .one("FaceSupport", 10)
            .one("FaceLimit", 11)
            .one("Diameter", 12)
            .one("InternalDiameter", 13)
            .one("Pitch", 14)
            .one("Depth", 15)
            .one("ThreadDescription", 16)
            .property("SensThread", Property::Integer(0));
        if standard {
            thread = thread.one("StandardType", 17);
        }
        let result = user(
            thread,
            vec![
                NamedEntity::new(10, "FeatureRSUR"),
                NamedEntity::new(11, "FeatureRSUR"),
                length(12, "Diameter", 5.0),
                length(13, "InternalDiameter", minor),
                length(14, "Pitch", 0.75),
                length(15, "Depth", 9.0),
                label(16, "ThreadDescription", "M5"),
                label(17, "StandardType", "Metric"),
            ],
        );
        let thread = operation(result.ir(), USER);
        assert_eq!(picks(&thread["face"]), input(&["native"]));
        assert_eq!(picks(&thread["start"]), input(&["native"]));
        let mut values = vec!["5[mm]", "0.75[mm]", "9[mm]", "\"right\""];
        if standard {
            values.insert(1, "4.1[mm]");
        }
        assert_eq!(thread_values(&result, &thread["spec"]), values);
        let designation = &thread["spec"]["standard"];
        if standard {
            assert_eq!(designation["standard"], "Metric");
            assert_eq!(designation["size"]["value"], "M5");
        } else {
            assert!(designation.is_null());
            assert!(thread["native_options"].to_string().contains("M5"));
        }
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignThreadReadingAssumed,
            ""
        ));
    }
}

/// A sense without a reading is an option and states no hand. The first face
/// stays assumed.
#[test]
fn a_thread_of_an_unread_sense_has_an_assumed_start() {
    let result = user(
        NamedEntity::new(USER, "Thread")
            .one("FaceLimit", 11)
            .property("SensThread", Property::Integer(1)),
        vec![NamedEntity::new(11, "FeatureRSUR")],
    );
    let thread = operation(result.ir(), USER);
    assert!(thread["spec"]["hand"].is_null());
    assert_eq!(picks(&thread["start"]), input(&["native"]));
    assert!(thread["native_options"]["catia:SensThread"].is_object());
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignThreadReadingAssumed,
        ""
    ));
}

#[test]
fn a_thread_retains_support_diameter_and_type_thread_as_options() {
    let result = user(
        NamedEntity::new(USER, "Thread")
            .one("SupportDiameter", 10)
            .property("TypeThread", Property::Integer(1)),
        vec![length(10, "SupportDiameter", 8.0)],
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert_eq!(
        stored(&result, &options["catia:SupportDiameter"]["value"]),
        "8[mm]"
    );
    assert_eq!(options["catia:TypeThread"]["value"]["value"], 1);
}

/// `ThreadType` 1 is a threaded hole. Another hole can store the same values
/// and has no thread.
#[test]
fn a_threaded_hole_states_its_thread() {
    for threaded in [1, 0] {
        let result = user(
            NamedEntity::new(USER, "Hole")
                .one("Diameter", 10)
                .one("DiameterThread", 11)
                .one("Pas", 12)
                .one("ThreadDepth", 13)
                .one("ThreadDescription", 14)
                .one("StandardTable", 15)
                .property("SensThread", Property::Integer(0))
                .property("ThreadType", Property::Integer(threaded)),
            vec![
                length(10, "Diameter", 4.2),
                length(11, "DiameterThread", 5.0),
                length(12, "Pas", 0.75),
                length(13, "ThreadDepth", 9.0),
                label(14, "ThreadDescription", "M5"),
                NamedEntity::new(15, "DesignTable").property("comment", Property::Text("Metric")),
            ],
        );
        let hole = operation(result.ir(), USER);
        assert_eq!(
            stored(&result, &hole["shape"]["diameter"]),
            "4.2[mm]",
            "{hole}"
        );
        let thread = &hole["thread"];
        assert_eq!(thread.is_null(), threaded == 0);
        if threaded == 1 {
            assert_eq!(
                thread_values(&result, thread),
                ["5[mm]", "0.75[mm]", "9[mm]", "\"right\""]
            );
            assert_eq!(thread["standard"]["size"]["value"], "M5");
        }
    }
}

#[test]
fn a_threaded_hole_without_size_keeps_standard_under_standard_table() {
    let result = user(
        NamedEntity::new(USER, "Hole")
            .one("Diameter", 10)
            .one("StandardTable", 15)
            .property("ThreadType", Property::Integer(1)),
        vec![
            length(10, "Diameter", 4.2),
            NamedEntity::new(15, "DesignTable").property("comment", Property::Text("Metric")),
        ],
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert_eq!(options["catia:StandardTable"]["value"]["value"], "Metric");
    assert!(options["catia:StandardType"].is_null());
}

/// A counterdrill is a counterbore with a cone from its wall to the bore. Its
/// `Angle` is the whole angle of the cone. The angle of a tapered hole is the
/// whole angle of its wall, and the slope of the wall is half of it. The part
/// names a recess without a reading.
#[test]
fn a_hole_states_a_counterdrill_and_a_taper() {
    let hole = |recess: NamedEntity| {
        let result = user(
            NamedEntity::new(USER, "Hole").one("TypeObject", 15),
            vec![
                recess,
                length(16, "Diameter", 9.0),
                length(17, "Depth", 3.0),
                angle(18, "Angle", 90.0),
            ],
        );
        let codes = [
            CatiaLossCode::DesignHoleRecessAssumed,
            CatiaLossCode::DesignHoleRecessUnread,
        ];
        let losses = codes.map(|code| has_loss(&result, code, "1 hole(s)"));
        let shape = operation(result.ir(), USER)["shape"].clone();
        (result, shape, losses)
    };

    let (result, shape, losses) = hole(
        NamedEntity::new(15, "HoleCounterDrilledType")
            .one("Diameter", 16)
            .one("Depth", 17)
            .one("Angle", 18),
    );
    assert_eq!(losses, [true, false]);
    assert_eq!(shape["head"]["kind"], "counterbore");
    let recess = &shape["head"]["value"];
    assert_eq!(stored(&result, &recess["diameter"]), "9[mm]");
    assert_eq!(stored(&result, &recess["depth"]), "3[mm]");
    let neck = &shape["neck_chamfer"];
    assert_eq!(stored(&result, &neck["diameter"]), "9[mm]");
    assert_eq!(stored(&result, &neck["angle"]), "90[deg]");
    assert!(neck["depth"].is_null());

    let (_, shape, losses) = hole(NamedEntity::new(15, "HoleTaperedType").one("Angle", 18));
    assert_eq!(losses, [true, false]);
    assert_eq!(shape["head"]["kind"], "plain");
    assert_eq!(shape["taper"]["kind"], "literal");
    let taper = shape["taper"]["value"].as_f64().expect("an angle");
    assert!((taper - 45.0_f64.to_radians()).abs() < 1.0e-12);

    for unread in ["HoleTaperedType", "HoleOtherType"] {
        let (_, shape, losses) = hole(NamedEntity::new(15, unread));
        assert_eq!(losses, [false, true], "{unread}");
        assert!(shape["head"].is_null() && shape["taper"].is_null());
    }
}

/// A run exists for each `Line` that a rectangular pattern selects. The
/// stored seed position starts at one.
#[test]
fn a_rectangular_pattern_has_a_run_for_each_line() {
    let result = admit(&named_part(
        &[20, USER],
        vec![
            NamedEntity::new(20, "Pad"),
            NamedEntity::new(USER, "RectPattern")
                .one("Item", 20)
                .one("Line1", PLANE)
                .one("Nb1", 10)
                .one("Step1", 11)
                .one("Nb2", 12)
                .one("Step2", 13)
                .one("i", 14)
                .property("Sens1", Property::Integer(1)),
            integer(10, "Nb1", 4),
            length(11, "Step1", 25.0),
            integer(12, "Nb2", 1),
            length(13, "Step2", 20.0),
            integer(14, "i", 3),
        ],
    ));
    let pattern = operation(result.ir(), USER);
    assert_eq!(pattern["seeds"]["kind"], "features");
    assert_eq!(
        picks(&pattern["seeds"]["features"]),
        input(&["feature_result 20"])
    );
    let layout = &pattern["layout"]["value"];
    assert_eq!(
        built(&layout["first"]["direction"]),
        at("current", &["datum 4"])
    );
    let run = &layout["first"]["run"];
    assert_eq!(stored(&result, &run["spacing"]["value"]["count"]), "4");
    assert_eq!(stored(&result, &run["spacing"]["value"]["pitch"]), "25[mm]");
    assert_eq!(run["seed"]["value"], 2);
    assert!(layout["second"].is_null());
    assert!(pattern["native_options"].to_string().contains("Sens1"));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignOperandSenseAssumed,
        ""
    ));
}

/// A user pattern repeats its item at each vertex that it names. Without them
/// the points are those of the sketch that it lists.
#[test]
fn a_user_pattern_has_an_instance_at_each_point() {
    let pattern = |pattern: NamedEntity| {
        admit(&named_part(
            &[20, USER],
            vec![
                NamedEntity::new(20, "Pad"),
                pattern.one("Item", 20).one("ListSpec", SKETCH),
                sketch(),
                NamedEntity::new(10, "FeatureBORDERFVERTEX"),
                NamedEntity::new(11, "FeatureBORDERFVERTEX"),
            ],
        ))
    };
    let user = || NamedEntity::new(USER, "UserPattern");
    for (result, points, assumed) in [
        (
            pattern(user().list("VertexList", &[10, 11])),
            input(&["native", "native"]),
            false,
        ),
        (pattern(user()), input(&["sketch 8"]), true),
    ] {
        let pattern = operation(result.ir(), USER);
        assert_eq!(
            picks(&pattern["seeds"]["features"]),
            input(&["feature_result 20"])
        );
        assert_eq!(pattern["layout"]["kind"], "points");
        assert_eq!(picks(&pattern["layout"]["value"]["points"]), points);
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignSurfaceReadingAssumed, ""),
            assumed
        );
    }
}

/// A pattern that an unordered set lists repeats the result of the member it
/// selects.
#[test]
fn a_pattern_of_a_set_repeats_the_result_of_its_member() {
    let result = admit(&named_stream(&[
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3, 21])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[]),
        NamedEntity::new(PLANE, "GSMPlane"),
        NamedEntity::new(21, "HybridBody").list("_FtrList", &[22, 23]),
        NamedEntity::new(22, "GSMAssemble"),
        NamedEntity::new(23, "RectPattern")
            .one("Item", 22)
            .one("Line1", PLANE)
            .one("Nb1", 24)
            .one("Step1", 25),
        integer(24, "Nb1", 4),
        length(25, "Step1", 25.0),
    ]));
    let pattern = operation(result.ir(), 23);
    assert_eq!(
        picks(&pattern["seeds"]["features"]),
        at("pinned", &["feature_result 22"])
    );
    assert_eq!(
        built(&pattern["layout"]["value"]["first"]["direction"]),
        at("current", &["datum 4"])
    );
}

/// A complete crown divides one turn by its count. A pattern without a seed
/// repeats its body.
#[test]
fn a_complete_crown_divides_one_turn() {
    for (complete, spacing) in [(1, "fit"), (0, "pitch")] {
        let result = admit(&named_part(
            &[20, USER],
            vec![
                NamedEntity::new(20, "Pad"),
                NamedEntity::new(USER, "CircPattern")
                    .one("Direction", PLANE)
                    .one("AngularNumber", 10)
                    .one("AngularStep", 11)
                    .property("CompleteCrown", Property::Integer(complete)),
                integer(10, "AngularNumber", 6),
                angle(11, "AngularStep", 60.0),
            ],
        ));
        let pattern = operation(result.ir(), USER);
        assert_eq!(pattern["seeds"]["kind"], "bodies");
        let angular = &pattern["layout"]["value"]["angular"]["spacing"];
        assert_eq!(angular["kind"], spacing);
        assert_eq!(stored(&result, &angular["value"]["count"]), "6");
    }
}

/// Each class reads its operands from its own fields.
#[test]
fn a_body_feature_selects_the_records_of_its_fields() {
    let face = || NamedEntity::new(10, "FeatureRSUR");
    let datum = || at("current", &["datum 4"]);

    let result = user(
        NamedEntity::new(USER, "Mirror").one("SymPlane", PLANE),
        Vec::new(),
    );
    let mirror = operation(result.ir(), USER);
    assert_eq!(built(&mirror["layout"]["value"]["plane"]), datum());

    let result = user(
        NamedEntity::new(USER, "Split").one("SplitPlane", PLANE),
        Vec::new(),
    );
    assert!(operation(result.ir(), USER).to_string().contains("datum"));

    let result = user(
        NamedEntity::new(USER, "Shell")
            .list("FaceList", &[10])
            .one("ExtOffset", 11)
            .one("IntOffset", 12),
        vec![
            face(),
            length(11, "OffsetExt", 0.0),
            length(12, "OffsetInt", 1.5),
        ],
    );
    let shell = operation(result.ir(), USER);
    assert_eq!(picks(&shell["removed"]), input(&["native"]));
    assert_eq!(
        stored(&result, &shell["thickness"]["value"]["inside"]),
        "1.5[mm]"
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignThicknessSideAssumed,
        ""
    ));

    let result = user(
        NamedEntity::new(USER, "Draft")
            .list("SupportToDraft", &[10])
            .one("Neutral", PLANE)
            .one("Angle", 11)
            .one("PullDir", 12),
        vec![
            face(),
            angle(11, "Angle", 5.0),
            NamedEntity::new(12, "PullDir")
                .property("XVector", Property::Reals(vec![0.0]))
                .property("YVector", Property::Reals(vec![0.0]))
                .property("ZVector", Property::Reals(vec![2.0])),
        ],
    );
    let draft = operation(result.ir(), USER);
    assert_eq!(picks(&draft["sets"][0]["faces"]), input(&["native"]));
    assert_eq!(built(&draft["neutral"]), datum());
    assert_eq!(draft["pull"]["resolved"]["z"], 1.0);
}

/// The kind of each end of the span of the feature under test.
fn ends(result: &EditableDecodeResult) -> [String; 2] {
    let span = operation(result.ir(), USER)["span"].clone();
    ["start", "end"].map(|end| span[end]["kind"].as_str().expect("an end").to_owned())
}

/// A pad with one stored limit keeps it, and the other end is unread.
#[test]
fn a_pad_keeps_the_one_limit_that_it_stores() {
    for (field, expected) in [
        ("StartLimit", ["amount", "unread"]),
        ("EndLimit", ["unread", "amount"]),
    ] {
        let mut records = vec![sketch(), profile()];
        records.extend(limit(10, 12.5, 0));
        let pad = NamedEntity::new(USER, "Pad")
            .one("Profile", PROFILE)
            .one(field, 10);
        let result = user(pad, records);
        assert_eq!(ends(&result), expected);
        assert!(has_loss(&result, CatiaLossCode::DesignLimitUnread, ""));
    }
}

/// A shaft keeps each angle that has a reading. A limit of a kind that is no
/// angle is stated as stored.
#[test]
fn a_shaft_keeps_the_one_angle_that_it_reads() {
    let turn_limit = |stored| {
        vec![
            NamedEntity::new(11, "Limit")
                .one("Length", 12)
                .one("Type", 13),
            angle(12, "Length", 30.0),
            kind(13, "RevolLimitType", stored),
        ]
    };
    let shaft = || {
        NamedEntity::new(USER, "Shaft")
            .one("Profile", PROFILE)
            .one("StartAngle", 10)
    };
    let native = CatiaLossCode::DesignLimitUnread;
    for (shaft, end, expected) in [
        (shaft(), Vec::new(), "unread"),
        (shaft().one("EndLimit", 11), turn_limit(0), "amount"),
        (shaft().one("EndLimit", 11), turn_limit(4), "native"),
    ] {
        let mut records = vec![sketch(), profile(), angle(10, "FirstAngle", 90.0)];
        records.extend(end);
        let result = user(shaft, records);
        assert_eq!(ends(&result), ["amount", expected]);
        assert_eq!(has_loss(&result, native, ""), expected != "amount");
        let assumed = CatiaLossCode::DesignOperandSenseAssumed;
        assert!(has_loss(&result, assumed, ""));
    }
}

/// The number of edges and the presence of a size for each set of a blend
/// `class` with `ribbons`.
fn blend_sets(
    class: &'static str,
    ribbons: Vec<NamedEntity>,
    size: impl Fn(&Value) -> Value,
) -> (Vec<(usize, bool)>, bool) {
    let mut records = (10..).zip(ribbons).collect::<Vec<_>>();
    let ids = records.iter().map(|(id, _)| *id).collect::<Vec<u8>>();
    let mut operands = Vec::new();
    for (id, ribbon) in &mut records {
        ribbon.entity_id = *id;
        operands.push(ribbon.clone().list("ObjectList", &[*id + 10]));
        operands.push(NamedEntity::new(*id + 10, "FeatureREDGE"));
    }
    operands.extend([
        length(30, "Length1", 2.0),
        length(31, "Length2", 3.0),
        angle(32, "Angle", 45.0),
        length(33, "Radius", 0.0),
    ]);
    let result = user(
        NamedEntity::new(USER, class).list("RibbonList", &ids),
        operands,
    );
    let sets = operation(result.ir(), USER)["sets"]
        .as_array()
        .expect("edge sets")
        .iter()
        .map(|set| (picks(&set["edges"]).1.len(), !size(set).is_null()))
        .collect();
    (
        sets,
        has_loss(&result, CatiaLossCode::DesignBlendSizeUnread, ""),
    )
}

/// A constant ribbon without a `Radius` field, and a variable one without a
/// `FilletRadiusList`, has the radius of the last constant ribbon with the
/// field. A size without a reading starts a set without a size.
#[test]
fn a_ribbon_with_an_unread_radius_is_a_set_without_a_size() {
    let ribbon = |class| NamedEntity::new(0, class);
    let sized = || ribbon("CstEdgeRibbon").one("Radius", 30);
    for (ribbons, sets, unread) in [
        (
            vec![sized(), ribbon("CstEdgeRibbon")],
            vec![(2, true)],
            false,
        ),
        (
            vec![
                sized(),
                ribbon("CstEdgeRibbon").one("Radius", 33),
                ribbon("CstEdgeRibbon"),
            ],
            vec![(1, true), (2, false)],
            true,
        ),
        (
            vec![
                sized(),
                ribbon("VarEdgeRibbon").list("FilletRadiusList", &[33]),
                ribbon("VarEdgeRibbon"),
                ribbon("CstEdgeRibbon"),
            ],
            vec![(3, true), (1, false)],
            true,
        ),
        (vec![ribbon("CstEdgeRibbon")], vec![(1, false)], true),
    ] {
        let read = blend_sets("EdgeFillet", ribbons, |set| set["section"]["size"].clone());
        assert_eq!(read, (sets, unread));
    }
}

#[test]
fn a_first_variable_ribbon_without_radii_is_reported_once() {
    let result = user(
        NamedEntity::new(USER, "EdgeFillet").list("RibbonList", &[10]),
        vec![
            NamedEntity::new(10, "VarEdgeRibbon").list("ObjectList", &[11]),
            NamedEntity::new(11, "FeatureREDGE"),
        ],
    );
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == CatiaLossCode::DesignBlendSizeUnread.kind())
        .expect("blend size unread loss");
    assert!(
        loss.message.starts_with("1 edge set(s)"),
        "{}",
        loss.message
    );
}

/// A chamfer ribbon with a part of its size keeps that part. A `Mode` other
/// than 0 and 1 has no reading.
#[test]
fn a_chamfer_ribbon_with_an_unread_size_is_a_set_of_its_own() {
    let ribbon = || NamedEntity::new(0, "ChamferRibbon");
    let sized = || ribbon().one("Length1", 30).one("Angle", 32);
    for (ribbons, sets, unread) in [
        (vec![sized(), ribbon()], vec![(2, true)], false),
        (
            vec![sized(), ribbon().one("Length1", 30)],
            vec![(1, true), (1, true)],
            true,
        ),
        (
            vec![sized(), sized().property("Mode", Property::Integer(2))],
            vec![(1, true), (1, false)],
            true,
        ),
    ] {
        let read = blend_sets("Chamfer", ribbons, |set| set["size"].clone());
        assert_eq!(read, (sets, unread));
    }
}

/// The parameters of a part whose body lists two features of `class`. Both
/// select with `field` the first record of a chain of `link` records, each of
/// which selects the next one with `next`. The chain is longer than a call
/// stack holds, and it ends at a length.
fn chained(
    [class, field, link, next]: [&'static str; 4],
) -> Vec<cadmpeg_ir::design::parameter::DesignParameter> {
    const FIRST: u32 = 7;
    const CHAIN: u32 = 20_000;
    let catalog = [
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "MechanicalPart",
        "Part1",
        "_FtrList",
        "CurrentFeature",
        "MainTool",
        "_ReferencePlanes",
        "HybridBody",
        "GSMPlane",
        "LENGTH",
        class,
        field,
        link,
        next,
    ];
    let tag = |name: &str| {
        let ordinal = catalog.iter().position(|entry| *entry == name);
        0x34 + u8::try_from(ordinal.expect("a catalog name")).expect("a small ordinal")
    };
    let one = |field: &str, entity_id: u32| [vec![tag(field)], escaped(entity_id)].concat();
    let list = |field: &str, members: &[u32]| {
        let count = 0x81 + u8::try_from(members.len()).expect("a short list");
        let mut bytes = vec![tag(field), count, 0x81];
        for member in members {
            bytes.extend(escaped(*member));
            bytes.extend(escaped(0x0100_0000 + member));
        }
        bytes
    };
    let record = |entity_id, class: &str, second: &str, mut payload: Vec<u8>| {
        payload.push(0xfe);
        ValuedEntity {
            entity_id,
            prefix: vec![0x00, 0x08, tag(class), tag(second)],
            payload,
            value: vec![0xfe],
            suffix: Vec::new(),
        }
    };
    let root = [
        list("_FtrList", &[4, 3]),
        one("CurrentFeature", 3),
        one("MainTool", 3),
        list("_ReferencePlanes", &[4]),
    ]
    .concat();
    let mut records = vec![
        record(2, "MechanicalPart", "Part1", root),
        record(3, "HybridBody", "HybridBody", list("_FtrList", &[5, 6])),
        record(4, "GSMPlane", "GSMPlane", Vec::new()),
        record(5, class, class, one(field, FIRST)),
        record(6, class, class, one(field, FIRST)),
    ];
    let end = FIRST + CHAIN;
    records.extend((FIRST..end).map(|id| record(id, link, link, one(next, id + 1))));
    let mut value = record(end, "LENGTH", next, Vec::new());
    value.suffix = [
        &[0x84, 0x96, 0x82, tag("LENGTH"), 0xe6][..],
        &12.5_f64.to_le_bytes(),
    ]
    .concat();
    value.suffix.extend([0x81, 0xdb]);
    records.push(value);
    let result = admit(&stream_with_catalog_values(&records, &catalog));
    result.ir().design.parameters.clone()
}

/// The records of a chain of operand records each have one owner: the first
/// feature that reaches the chain. A surface feature looks for the sketches of
/// the whole chain.
#[test]
fn a_long_chain_of_records_belongs_to_the_first_feature_that_reaches_it() {
    for names in [
        ["Pad", "EndLimit", "Limit", "Length"],
        ["GSMSpiral", "Direction", "GSMDirection", "ElementDir"],
    ] {
        let parameters = chained(names);
        let [parameter] = parameters.as_slice() else {
            panic!("one parameter");
        };
        let Some(ParameterOwner::Feature(owner)) = &parameter.owner else {
            panic!("a feature owns the parameter");
        };
        assert_eq!(entity(owner.as_str()), 5);
    }
}

/// The one term of a rule: the rule, the seeds, and the propagation.
pub(super) fn term(selection: &Value) -> (String, Vec<String>, Value) {
    let terms = selection["picks"]["value"]["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1);
    (
        terms[0]["rule"]["kind"].as_str().unwrap().to_owned(),
        terms[0]["seeds"]
            .as_array()
            .unwrap()
            .iter()
            .map(target)
            .collect(),
        terms[0]["propagation"].clone(),
    )
}

/// An extract and a boundary state the selected element and how the selection
/// extends from it.
#[test]
fn an_extract_states_its_seed_and_its_propagation() {
    let source = || NamedEntity::new(10, "GSMExtrude");
    let extracted = |class, field, mode, value: u8, seed: NamedEntity| {
        let record = NamedEntity::new(USER, class)
            .one(field, 10)
            .property(mode, Property::Integer(value));
        // The body lists the seed only where it is a feature.
        let members: &[u8] = if seed.class.starts_with("Feature") {
            &[USER]
        } else {
            &[10, USER]
        };
        let stream = named_part(members, vec![seed, record]);
        let result = admit(&stream);
        let assumed = has_loss(&result, CatiaLossCode::DesignPropagationAssumed, "");
        let (rule, seeds, propagation) = term(&operation(result.ir(), USER)["source"]);
        let continuity = propagation["value"]["continuity"]["kind"].clone();
        let shown = match &continuity {
            Value::String(continuity) => continuity.clone(),
            _ => match &propagation["value"] {
                Value::String(name) => name.clone(),
                _ => propagation["kind"].as_str().unwrap_or("none").to_owned(),
            },
        };
        (rule, seeds, shown, assumed)
    };
    let seeds = vec!["feature_result 10".to_owned()];
    let extract = |value, seed| extracted("GSMExtract", "ExtractElem", "ExtractType", value, seed);
    let boundary = |value| extracted("GSMBoundary", "Boundary", "TypeExtrapol", value, source());
    let explicit = |shown: &str, assumed| {
        (
            "explicit".to_owned(),
            seeds.clone(),
            shown.to_owned(),
            assumed,
        )
    };
    assert_eq!(extract(3, source()), explicit("off", false));
    assert_eq!(extract(1, source()), explicit("g0", true));
    assert_eq!(extract(2, source()), explicit("g1", true));
    assert_eq!(
        extract(7, source()),
        explicit("catia:extract-type-7", false)
    );
    assert_eq!(boundary(1), explicit("g0", true));
    assert_eq!(boundary(3), explicit("off", false));
    assert_eq!(
        boundary(4),
        (
            "boundary".to_owned(),
            seeds.clone(),
            "none".to_owned(),
            false
        )
    );
    let vertex = extract(1, NamedEntity::new(10, "FeatureBORDERFVERTEX"));
    assert_eq!(vertex.1, ["native"]);
    assert_eq!((vertex.2.as_str(), vertex.3), ("off", false));
}

/// The vertices that end a boundary are not stated.
#[test]
fn a_boundary_between_two_vertices_is_charged() {
    let record = NamedEntity::new(USER, "GSMBoundary")
        .one("Boundary", 10)
        .one("BoundaryFrom", 11)
        .property("TypeExtrapol", Property::Integer(4));
    let records = vec![
        NamedEntity::new(10, "GSMExtrude"),
        NamedEntity::new(11, "FeatureFVERTEX"),
        record,
    ];
    let result = admit(&named_part(&[10, USER], records));
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignPickLimitsUnread,
        "1 selection(s)"
    ));
}

/// The surface and curve features select their operands by their own fields.
#[test]
fn a_surface_feature_selects_the_records_of_its_fields() {
    let shaped = |record: NamedEntity| {
        let records = vec![
            NamedEntity::new(10, "GSMExtrude"),
            NamedEntity::new(11, "GSMCurve"),
            length(12, "Length", 2.5),
            record,
        ];
        let result = admit(&named_part(&[10, 11, USER], records));
        let operation = operation(result.ir(), USER);
        (result, operation)
    };
    let (first, second) = ("feature_result 10", "feature_result 11");

    let (result, join) = shaped(
        NamedEntity::new(USER, "GSMAssemble")
            .list("Elements", &[10, 11])
            .one("DevUser", 12)
            .property("Simplify", Property::Integer(1)),
    );
    assert_eq!(picks(&join["elements"]), input(&[first, second]));
    assert_eq!(stored(&result, &join["tolerance"]), "2.5[mm]");
    assert_eq!(join["simplify"]["value"], true);

    let (_, join) = shaped(NamedEntity::new(USER, "GSMAssemble").list("Elements", &[10]));
    let (rule, seeds, propagation) = term(&join["elements"]);
    assert_eq!((rule.as_str(), seeds), ("explicit", vec![first.to_owned()]));
    assert_eq!(propagation["kind"], "off");

    let (_, trim) = shaped(NamedEntity::new(USER, "GSMTrim").list("Trimmed", &[10, 11]));
    let elements = &trim["mode"]["elements"];
    assert_eq!(picks(elements), input(&[first, second]));

    let (_, fill) = shaped(NamedEntity::new(USER, "GSMFill").list("Boundary", &[10, 11]));
    let outer = fill["bounds"]["outer"].as_array().unwrap();
    let curves = outer.iter().map(|edge| picks(&edge["curve"]));
    assert_eq!(
        curves.collect::<Vec<_>>(),
        [input(&[first]), input(&[second])]
    );

    let (_, split) = shaped(
        NamedEntity::new(USER, "GSMSplit")
            .one("ToCut", 10)
            .list("Cutting", &[11]),
    );
    let mode = &split["mode"];
    assert_eq!(picks(&mode["targets"]), input(&[first]));
    assert_eq!(mode["tools"]["kind"], "geometry");
    assert_eq!(picks(&mode["tools"]["tools"]), input(&[second]));

    let (_, split) = shaped(
        NamedEntity::new(USER, "GSMSplit")
            .one("ToCut", 10)
            .list("Cutting", &[PLANE]),
    );
    let tools = &split["mode"]["tools"];
    assert_eq!(built(tools), at("current", &["datum 4"]));

    // A split takes a body or a face, and a tool that cuts one.
    let records = vec![
        NamedEntity::new(10, "PRTSketch").named("Sketch"),
        NamedEntity::new(11, "GSMPoint"),
        NamedEntity::new(USER, "GSMSplit")
            .one("ToCut", 10)
            .list("Cutting", &[11]),
    ];
    let result = admit(&named_part(&[10, 11, USER], records));
    let mode = operation(result.ir(), USER)["mode"].clone();
    assert_eq!(picks(&mode["targets"]), input(&["native"]));
    assert_eq!(picks(&mode["tools"]["tools"]), input(&["native"]));

    let (result, extend) = shaped(
        NamedEntity::new(USER, "GSMExtrapol")
            .one("ToExtrapol", 10)
            .one("Length", 12),
    );
    assert_eq!(picks(&extend["edges"]), input(&[first]));
    assert_eq!(stored(&result, &extend["limit"]["value"]), "2.5[mm]");

    let (_, project) = shaped(
        NamedEntity::new(USER, "GSMProject")
            .one("ToProject", 11)
            .one("Support", 10)
            .property("Normal", Property::Integer(1)),
    );
    let definition = &project["definition"]["value"];
    assert_eq!(picks(&definition["source"]), input(&[second]));
    assert_eq!(picks(&definition["onto"]), input(&[first]));
    assert_eq!(definition["direction"]["kind"], "surface_normal");

    let (_, intersect) = shaped(
        NamedEntity::new(USER, "GSMIntersect")
            .one("ToIntersect1", 10)
            .one("ToIntersect2", PLANE),
    );
    let definition = &intersect["definition"]["value"];
    assert_eq!(picks(&definition["first"]), input(&[first]));
    assert_eq!(picks(&definition["second"]), at("current", &["datum 4"]));

    let (result, offset) = shaped(
        NamedEntity::new(USER, "GSMOffset")
            .one("Offset", 10)
            .one("Length", 12)
            .property("Orientation", Property::Integer(1)),
    );
    assert_eq!(picks(&offset["sets"][0]["faces"]), input(&[first]));
    assert_eq!(stored(&result, &offset["sets"][0]["distance"]), "2.5[mm]");

    let (_, extrude) = shaped(NamedEntity::new(USER, "GSMExtrude").one("Element1", 11));
    assert_eq!(picks(&extrude["profile"]), input(&[second]));
}

/// Features that share an operand record read its list again, up to a limit;
/// a later feature that reads no shared list keeps its operands.
#[test]
fn a_list_that_too_many_features_share_leaves_them_without_operands() {
    const FIRST: u8 = USER;
    const FEATURES: u8 = 60;
    const SHARED: u8 = FIRST + FEATURES;
    const PAD: u8 = SHARED + 1;
    let mut members = (FIRST..SHARED).collect::<Vec<_>>();
    members.push(PAD);
    for (lists, unread) in [(1, false), (3, true)] {
        let mut records = (FIRST..SHARED)
            .map(|id| NamedEntity::new(id, "GSMIntersect").one("ToIntersect1", SHARED))
            .collect::<Vec<_>>();
        let mut shared = NamedEntity::new(SHARED, "GSMBlendLimit");
        for field in ["Curve1", "Curve2", "Curve3"].into_iter().take(lists) {
            shared = shared.list(field, &[PLANE; 75]);
        }
        records.push(shared);
        records.push(
            NamedEntity::new(PAD, "Pad")
                .one("EndLimit", PAD + 1)
                .one("StartLimit", PAD + 4),
        );
        records.extend(limit(PAD + 1, 12.5, 0));
        records.extend(limit(PAD + 4, 2.0, 0));
        let result = admit(&named_part(&members, records));
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignOperandsUnread, ""),
            unread
        );
        let pad_op = operation(result.ir(), PAD);
        assert_eq!(stored(&result, &pad_op["span"]["end"]["value"]), "12.5[mm]");
        assert_eq!(stored(&result, &pad_op["span"]["start"]["value"]), "2[mm]");
    }
}
