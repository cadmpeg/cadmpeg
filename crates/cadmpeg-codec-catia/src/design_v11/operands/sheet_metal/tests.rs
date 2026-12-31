// SPDX-License-Identifier: Apache-2.0
//! Operands of sheet-metal features over synthetic named records (`catia.md`
//! §7.3.3, Sheet-metal features).

use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use super::super::tests::{angle, integer, length, operation, stored, user, USER};
use crate::design_v11::tests::has_loss;
use crate::loss::CatiaLossCode;
use crate::test_support::test_feature_tree::{NamedEntity, Property, Stored};

const EDGE: u8 = 30;

fn feature(class: &'static str) -> NamedEntity {
    NamedEntity::new(USER, class)
}

fn edge(entity_id: u8) -> NamedEntity {
    NamedEntity::new(entity_id, "FeatureREDGE")
}

fn assumed(result: &EditableDecodeResult) -> bool {
    has_loss(result, CatiaLossCode::DesignSheetMetalReadingAssumed, "")
}

fn sheet(result: &EditableDecodeResult) -> (String, Value) {
    let kind = operation(result.ir(), USER)["kind"].clone();
    (
        kind["kind"].as_str().unwrap().to_owned(),
        kind["value"].clone(),
    )
}

fn number(entity_id: u8, name: &'static str, value: f64) -> NamedEntity {
    NamedEntity::new(entity_id, "Real")
        .named(name)
        .stores(Stored::Real(value))
}

#[test]
fn a_sheet_metal_part_states_its_rule() {
    for (factor, stated) in [(0.4, true), (0.0, false)] {
        let result = user(
            feature("ShePart")
                .one("Thickness", 31)
                .one("BendRadius", 32)
                .one("KFactor", 33),
            vec![
                length(31, "Thickness", 1.5),
                length(32, "BendRadius", 2.0),
                number(33, "KFactor", factor),
            ],
        );
        let [rule] = result.ir().design.sheet_metal_rules.as_slice() else {
            panic!("one rule");
        };
        assert!(rule.thickness.is_some() && rule.bend.radius.is_some());
        assert_eq!(rule.allowance.is_some(), stated);
        let (kind, applied) = sheet(&result);
        assert_eq!(kind, "apply_rule");
        assert_eq!(applied["rule"], rule.id.as_str());
        let options = operation(result.ir(), USER)["native_options"].clone();
        assert_eq!(options["catia:KFactor"].is_object(), !stated);
        assert!(assumed(&result));
    }
}

fn wall_on_edge(records: Vec<NamedEntity>) -> EditableDecodeResult {
    let mut operands = vec![
        edge(EDGE),
        integer(31, "Type", 0),
        integer(32, "LengthCotation", 0),
        length(33, "Length", 20.0),
        length(35, "BendRadius", 2.0),
        length(36, "Offset1", 0.0),
    ];
    operands.extend(records);
    user(
        feature("CATSmd_NewWallOnEdge")
            .list("NewWallOnEdge_EdgeList", &[EDGE])
            .one("NewWallOnEdge_Type", 31)
            .one("NewWallOnEdge_LengthCotation", 32)
            .one("NewWallOnEdge_Length", 33)
            .one("NewWallOnEdge_Angle", 34)
            .one("NewWallOnEdge_BendRadiusValue", 35)
            .one("NewWallOnEdge_WidthOffset1", 36)
            .one("NewWallOnEdge_WidthOffset2", 37),
        operands,
    )
}

#[test]
fn a_wall_on_an_edge_turns_by_the_supplement_of_its_angle() {
    let result = wall_on_edge(vec![angle(34, "Angle", 120.0), length(37, "Offset2", 0.0)]);
    let (kind, flange) = sheet(&result);
    assert_eq!(kind, "flange");
    assert_eq!(flange["angle"]["kind"], "literal");
    let turn = flange["angle"]["value"].as_f64().unwrap();
    assert!((turn - std::f64::consts::FRAC_PI_3).abs() < 1e-12);
    assert_eq!(flange["width"]["kind"], "full");
    assert_eq!(stored(&result, &flange["height"]["value"]), "20[mm]");
    assert_eq!(flange["height_datum"], "outer_sharp");
    assert_eq!(flange["bend"]["radius_side"], "inside");
    assert_eq!(stored(&result, &flange["bend"]["radius"]), "2[mm]");
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert_eq!(
        stored(&result, &options["catia:NewWallOnEdge_Angle"]["value"]),
        "120[deg]"
    );
    assert!(assumed(&result));

    let result = wall_on_edge(vec![angle(34, "Angle", 90.0), length(37, "Offset2", 4.0)]);
    let (_, flange) = sheet(&result);
    assert_eq!(stored(&result, &flange["angle"]), "90[deg]");
    assert!(flange["width"].is_null());
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert!(options["catia:NewWallOnEdge_WidthOffset2"].is_object());
}

#[test]
fn a_sheet_cutout_keeps_limit_kind_six_as_next() {
    let result = user(
        feature("CATSmCutOut")
            .one("CATSmCutOutProfile", super::super::tests::SKETCH)
            .one("CATSmCutOutStartLimit", 31)
            .one("CATSmCutOutEndLimit", 34),
        vec![
            super::super::tests::sketch(),
            NamedEntity::new(31, "Limit")
                .one("Type", 32)
                .one("Length", 33),
            NamedEntity::new(32, "PrismLimitType").stores(Stored::Integer(6)),
            length(33, "Depth", 4.0),
            NamedEntity::new(34, "Limit")
                .one("Type", 35)
                .one("Length", 36),
            NamedEntity::new(35, "PrismLimitType").stores(Stored::Integer(2)),
            length(36, "Depth", 8.0),
        ],
    );
    let cut = operation(result.ir(), USER);
    assert_eq!(cut["span"]["start"]["kind"], "next");
    assert_eq!(cut["span"]["end"]["kind"], "next");
    assert_eq!(
        cut["native_options"]["catia:CATSmCutOutStartLimitType"]["value"]["value"].as_i64(),
        Some(6)
    );
    assert!(cut["native_options"]["catia:CATSmCutOutEndLimitType"].is_null());
}

#[test]
fn unconsumed_wall_limit_and_flange_angle_kind_stay_as_options() {
    let result = user(
        feature("CATSmd_NewWallOnEdge")
            .list("NewWallOnEdge_EdgeList", &[EDGE])
            .one("NewWallOnEdge_Type", 31)
            .one("NewWallOnEdge_Length", 32)
            .one("NewWallOnEdge_HeightLimit", 33)
            .one("NewWallOnEdge_HeightLimitOffset", 34)
            .property("NewWallOnEdge_HeightLimitType", Property::Integer(2)),
        vec![
            edge(EDGE),
            integer(31, "Type", 0),
            length(32, "Length", 15.0),
            NamedEntity::new(33, "FeatureRSUR"),
            length(34, "Offset", 2.0),
        ],
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert_eq!(
        options["catia:NewWallOnEdge_HeightLimitType"]["value"]["value"],
        2
    );
    assert!(options["catia:NewWallOnEdge_HeightLimit"].is_object());
    assert_eq!(
        stored(
            &result,
            &options["catia:NewWallOnEdge_HeightLimitOffset"]["value"]
        ),
        "2[mm]"
    );

    let result = user(
        feature("PredefinedFlange")
            .list("Flange_Guide", &[EDGE])
            .one("PredefinedFlange_Length", 31)
            .one("PredefinedFlange_Angle", 32)
            .property("Flange_Type", Property::Integer(2))
            .property("PredefinedFlange_AngleType", Property::Integer(2)),
        vec![
            edge(EDGE),
            length(31, "Length", 12.0),
            angle(32, "Angle", 60.0),
        ],
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert_eq!(
        options["catia:PredefinedFlange_AngleType"]["value"]["value"],
        2
    );
}

#[test]
fn a_held_k_factor_outside_the_sheet_states_no_allowance() {
    let part = |factor| {
        user(
            feature("ShePart")
                .one("Thickness", 31)
                .one("BendRadius", 32)
                .one("KFactor", 33),
            vec![
                length(31, "Thickness", 1.5),
                length(32, "BendRadius", 2.0),
                number(33, "KFactor", factor),
            ],
        )
    };
    let refusals = |result: &EditableDecodeResult| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == CatiaLossCode::DesignSheetMetalReadingAssumed.kind())
            .count()
    };
    let (inside, outside) = (part(0.4), part(1.5));
    assert!(inside.ir().design.sheet_metal_rules[0].allowance.is_some());
    assert!(outside.ir().design.sheet_metal_rules[0].allowance.is_none());
    assert_eq!(refusals(&outside), refusals(&inside) + 1);
}

#[test]
fn a_bend_extremity_after_a_missing_one_keeps_its_place() {
    let result = user(
        feature("CATSmd_NewWallOnEdge")
            .list("NewWallOnEdge_EdgeList", &[EDGE])
            .list("NewWallOnEdge_BendExtremities", &[40, 41]),
        vec![
            edge(EDGE),
            NamedEntity::new(41, "BendExtremity")
                .property("BendExtremity_Type", Property::Integer(3)),
        ],
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert!(options["catia:BendExtremity_Type_1"].is_null(), "{options}");
    assert_eq!(
        options["catia:BendExtremity_Type_2"]["value"]["value"], 3,
        "{options}"
    );
}
