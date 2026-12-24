// SPDX-License-Identifier: Apache-2.0
//! Operands of sheet-metal features over synthetic named records (`catia.md`
//! §7.3.3, Sheet-metal features).

use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use super::super::tests::{
    angle, at, integer, length, operation, picks, sketch, stored, user, PLANE, SKETCH, USER,
};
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

/// The kind of a sheet-metal operation and its fields.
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

/// A sheet-metal part states the defaults of its features as a rule, and the
/// record applies it. A factor that is not positive is no K factor.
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

/// The direction of the material is a side of the normal of the profile. A
/// centered wall and a shifted wall have an assumed reading.
#[test]
fn a_wall_lies_on_a_side_of_its_profile() {
    for (direction, position, shift, side, loss) in [
        (1, 0, 0.0, "along", false),
        (0, 0, 0.0, "against", false),
        (1, 1, 0.0, "symmetric", true),
        (1, 0, 3.0, "along", true),
    ] {
        let result = user(
            feature("CATSmd_Wall")
                .one("Wall_Profile", SKETCH)
                .one("Wall_Thickness", 31)
                .one("Wall_OffsetValue", 32)
                .property("Wall_MaterialDir", Property::Integer(direction))
                .property("Wall_Position", Property::Integer(position)),
            vec![
                sketch(),
                length(31, "Thickness", 1.5),
                length(32, "Offset", shift),
            ],
        );
        let (kind, wall) = sheet(&result);
        assert_eq!(kind, "wall");
        assert_eq!(wall["side"], side);
        assert_eq!(picks(&wall["profile"]).1, ["sketch 8"]);
        assert_eq!(stored(&result, &wall["thickness"]), "1.5[mm]");
        assert_eq!(assumed(&result), loss);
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

/// The stored angle is between the walls, so the bend turns by its supplement.
/// Zero offsets give the whole width of the edge.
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

/// The number of the length kind names the line that the length starts at, and
/// the number of the angle kind tells the turn from the angle between the
/// walls. A flange of another type keeps its values.
#[test]
fn a_flange_measures_its_length_and_its_angle_by_kind() {
    let sized = |kind, measure, turn, height| {
        user(
            feature("PredefinedFlange")
                .list("Flange_Guide", &[EDGE])
                .one("PredefinedFlange_Length", 31)
                .one("PredefinedFlange_Angle", 32)
                .property("Flange_Type", Property::Integer(kind))
                .property("PredefinedFlange_LengthType", Property::Integer(measure))
                .property("PredefinedFlange_AngleType", Property::Integer(turn)),
            vec![
                edge(EDGE),
                length(31, "Length", height),
                angle(32, "Angle", 60.0),
            ],
        )
    };
    let flange = |kind, measure, turn| sized(kind, measure, turn, 12.0);
    let result = sized(2, 1, 0, 0.0);
    let (_, stated) = sheet(&result);
    assert!(stated["height"].is_null() && stated["height_datum"].is_null());
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert!(options["catia:PredefinedFlange_Length"].is_object());
    for (measure, datum) in [
        (1, "inner_sharp"),
        (2, "outer_sharp"),
        (3, "tangent_to_bend"),
    ] {
        let (_, stated) = sheet(&flange(2, measure, 0));
        assert_eq!(stated["height_datum"], datum);
        assert_eq!(stated["angle"]["kind"], "literal");
    }
    let result = flange(2, 0, 1);
    let (_, stated) = sheet(&result);
    assert!(stated["height_datum"].is_null());
    assert_eq!(stored(&result, &stated["angle"]), "60[deg]");
    let result = flange(3, 0, 0);
    let (kind, name) = sheet(&result);
    assert_eq!(kind, "native");
    assert_eq!(name, "catia:PredefinedFlange");
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert!(options["catia:PredefinedFlange_Length"].is_object());
}

/// The start length runs against the normal of the profile, and the inverted
/// direction turns both lengths. A zero length ends at the profile.
#[test]
fn a_sheet_extrusion_runs_to_both_sides_of_its_profile() {
    for (inverted, ends) in [
        (false, ["amount", "at_origin"]),
        (true, ["at_origin", "amount"]),
    ] {
        let mut extrusion = feature("CATSmd_Extrusion")
            .one("Extrude_Profile", SKETCH)
            .one("Extrude_StartLength", 31)
            .one("Extrude_EndLength", 32)
            .one("Extrude_Radius", 33)
            .one("Extrude_Thickness", 34);
        extrusion = if inverted {
            extrusion.property("Extrude_InvertExtrusionDirection", Property::MinusOne)
        } else {
            extrusion.property("Extrude_InvertExtrusionDirection", Property::Integer(1))
        };
        let result = user(
            extrusion,
            vec![
                sketch(),
                length(31, "Length1", 25.0),
                length(32, "Length2", 0.0),
                length(33, "Radius", 1.0),
                length(34, "Thickness", 1.5),
            ],
        );
        let (kind, sheet) = sheet(&result);
        assert_eq!(kind, "contour_flange");
        let extent = &sheet["extent"];
        assert_eq!(extent["kind"], "between", "{extent}");
        assert_eq!(
            ["start", "end"].map(|end| extent[end]["kind"].clone()),
            ends
        );
        assert_eq!(sheet["thickness"]["kind"], "one_side");
        assert!(assumed(&result));
    }
}

/// A bend joins two walls with the radius of its surface, and a bend of a flat
/// sheet lies on a line of a sketch.
#[test]
fn a_bend_joins_two_walls_or_lies_on_a_line() {
    let result = user(
        feature("CATSmd_Bend")
            .one("Bend_FirstSupport", 31)
            .one("Bend_SecondSupport", 32)
            .one("Bend_Surface", 33),
        vec![
            NamedEntity::new(31, "FeatureFSUR"),
            NamedEntity::new(32, "FeatureFSUR"),
            NamedEntity::new(33, "CATSmd_CylindricalBendSurf")
                .one("CylindricalBendSurf_Radius", 34),
            length(34, "Radius", 2.0),
        ],
    );
    let (kind, bend) = sheet(&result);
    assert_eq!(kind, "connect");
    assert_eq!(bend["between"]["kind"], "apart");
    for side in bend["between"]["value"].as_array().unwrap() {
        assert_eq!(picks(side).1, ["native"]);
    }
    assert_eq!(stored(&result, &bend["radius"]), "2[mm]");

    let result = user(
        feature("CATSm_FlatBend")
            .list("FlatBend_LinesFeaturized", &[31])
            .list("FlatBend_AngleList", &[32])
            .list("FlatBend_RadiusList", &[33]),
        vec![
            NamedEntity::new(31, "FeatureWIREREDGE"),
            angle(32, "Angle", 135.0),
            length(33, "Radius", 1.0),
        ],
    );
    let (kind, bend) = sheet(&result);
    assert_eq!(kind, "bend");
    let turn = bend["angle"]["value"].as_f64().unwrap();
    assert!((turn - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
    assert_eq!(bend["radius_side"], "inside");
    assert!(assumed(&result));
}

/// A rounded corner is a fillet, a cut-out a cut, and a mirror of a sheet
/// feature a mirror pattern of it.
#[test]
fn sheet_features_with_a_solid_operation_state_it() {
    let result = user(
        feature("CATSmCorner")
            .list("CornerChamferEdges", &[EDGE])
            .one("CornerRadius", 31),
        vec![edge(EDGE), length(31, "Radius", 3.0)],
    );
    let set = operation(result.ir(), USER)["sets"][0].clone();
    assert_eq!(set["section"]["size"]["kind"], "radius");
    assert!(!assumed(&result));

    let result = user(
        feature("CATSmCutOut")
            .one("CATSmCutOutProfile", SKETCH)
            .one("CATSmCutOutEndLimit", 31),
        vec![
            sketch(),
            NamedEntity::new(31, "Limit")
                .one("Type", 32)
                .one("Length", 33),
            NamedEntity::new(32, "PrismLimitType").stores(Stored::Integer(0)),
            length(33, "Depth", 8.0),
        ],
    );
    let cut = operation(result.ir(), USER);
    assert_eq!(picks(&cut["profile"]).1, ["sketch 8"]);
    assert_eq!(cut["output"]["boolean"]["op"]["kind"], "cut");
    assert!(assumed(&result));

    let result = user(
        feature("CATSHM_Mirror")
            .one("MirroringPlane", PLANE)
            .one("ObjectToMirror", 31),
        vec![NamedEntity::new(31, "CATSmCutOut")],
    );
    let mirror = operation(result.ir(), USER);
    assert_eq!(mirror["layout"]["kind"], "mirror");
    assert_eq!(mirror["seeds"]["kind"], "features");
}

/// The punch of a stamp gives its form. A punch of another class keeps its
/// records.
#[test]
fn a_stamp_has_the_form_of_its_punch() {
    for (class, radius, form) in [
        ("CATSm_BeadPunch", "BeadPunch_EndRadius", "bead"),
        ("CATSm_PointPunch", "PointPunch_Radius", "raised"),
        ("CATSm_NewSurfacePunch", "NewSurfacePunch_Radius", "raised"),
        ("CATSm_LouverPunch", "LouverPunch_Radius", "louver"),
        ("CATSm_BridgePunch", "BridgePunch_Radius", "bridge"),
        (
            "CATSm_StiffeningRibPunch",
            "StiffeningRibPunch_Radius",
            "stiffening_rib",
        ),
    ] {
        let result = stamp(class, radius);
        let (kind, stamp) = sheet(&result);
        assert_eq!(
            (kind.as_str(), &stamp["form"]["kind"]),
            ("stamp", &form.into())
        );
        let of = match class {
            "CATSm_BeadPunch" => "end_radius",
            "CATSm_PointPunch" | "CATSm_NewSurfacePunch" => "floor_radius",
            "CATSm_StiffeningRibPunch" => "bottom_radius",
            _ => "rim_radius",
        };
        assert_eq!(stored(&result, &stamp["form"][of]), "1[mm]");
    }
    let result = stamp("CATSm_ExtrudedHolePunch", "ExtrudedHolePunch_Diameter");
    let (kind, hole) = sheet(&result);
    assert_eq!(kind, "extruded_hole");
    assert_eq!(hole["bore"]["kind"], "circle");
    assert_eq!(stored(&result, &hole["root_fillet"]), "0.5[mm]");
    let result = stamp("CATSm_CurvePunch", "CurvePunch_Radius");
    assert_eq!(
        sheet(&result),
        ("native".to_owned(), "catia:CATSm_CurvePunch".into())
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    for name in [
        "catia:Punch_Sketch",
        "catia:CurvePunch_Radius",
        "catia:Stamp_FilletRadius",
    ] {
        assert!(options[name].is_object(), "{name}");
    }
}

fn stamp(class: &'static str, radius: &'static str) -> EditableDecodeResult {
    user(
        feature("CATSmd_Stamp")
            .one("Stamp_Punch", 31)
            .one("Stamp_FilletRadius", 33),
        vec![
            NamedEntity::new(31, class)
                .one("Punch_Sketch", SKETCH)
                .one(radius, 32),
            sketch(),
            length(32, "Radius", 1.0),
            length(33, "Fillet", 0.5),
        ],
    )
}

/// A sheet-metal class without a reading names itself and keeps its records.
#[test]
fn a_sheet_feature_without_a_reading_keeps_its_records() {
    let result = user(feature("CATSma_Web").one("Web_Support", PLANE), Vec::new());
    assert_eq!(
        sheet(&result),
        ("native".to_owned(), "catia:CATSma_Web".into())
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    assert_eq!(
        picks(&options["catia:Web_Support"]["value"]),
        at("current", &["datum 4"])
    );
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
