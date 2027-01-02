// SPDX-License-Identifier: Apache-2.0
//! The extent, the side and the bend radius that a design states for a
//! contour flange of the current scope version.

use std::io::Cursor;
use std::sync::Arc;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::sheet_metal_fixture::{
    f3d_with_contour_flange, ContourFlange, AGAINST_OWNER, ALONG_OWNER, PICKED_SKETCH,
    PROFILE_GROUP,
};
use crate::test_support::sheet_metal_rule::Rule;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::feature::sheet_metal::contour::{
    DesignContourExtent, DesignContourFlangeOperation,
};
use cadmpeg_f3d_native::records::feature::sheet_metal::DesignFlangeSide;

const RULE_RADIUS_ASSUMED: &str = "feature.contour-rule-radius-assumed";
const VECTOR_ASSUMED: &str = "feature.contour-owner-vector-direction-assumed";

fn decode(
    version: u32,
    flange: ContourFlange,
    rule: Rule,
) -> (Option<DesignContourFlangeOperation>, Value, Vec<String>) {
    let bytes = f3d_with_contour_flange(&synthetic_geometry_smbh(), version, flange, rule);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let native = f3d_native(result.ir());
    let scope = native
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.kind() == DesignFeatureKind::ContourFlange)
        .expect("the contour flange scope");
    let operation = scope.contour_flange_operation().cloned();
    let ir = wire(result.ir());
    let options = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"]["value"]["native_options"])
        .find(|options| options.is_object())
        .cloned()
        .unwrap_or_default();
    let codes = result.report().losses.iter();
    let codes = codes.map(|loss| loss.code.to_string()).collect();
    (operation, options, codes)
}

fn charged(codes: &[String], detail: &str) -> bool {
    codes.iter().any(|code| code.ends_with(detail))
}

#[test]
fn a_current_contour_flange_reads_its_extent_and_side() {
    let plain = ContourFlange::PLAIN;
    for (flange, extent, side) in [
        (
            plain,
            DesignContourExtent::OneSide,
            DesignFlangeSide::SideOne,
        ),
        (
            ContourFlange {
                symmetric: 1,
                second_side: 1,
                ..plain
            },
            DesignContourExtent::Symmetric,
            DesignFlangeSide::SideTwo,
        ),
        (
            ContourFlange {
                two_sides: 1,
                against_owner: true,
                centered: 1,
                ..plain
            },
            DesignContourExtent::TwoSides,
            DesignFlangeSide::Centered,
        ),
    ] {
        let (operation, options, codes) = decode(7, flange, Rule::new(1));
        let operation = operation.expect("the operation frame");
        let current = operation.current.expect("the version-7 frame");
        assert_eq!((current.extent, current.side), (extent, side));
        assert_eq!(
            current.against_owner.map(|owner| owner.value),
            flange.against_owner.then_some(AGAINST_OWNER)
        );
        assert_eq!(current.profile_group.value, PROFILE_GROUP);
        let travel = operation.travel.expect("the travel");
        assert_eq!(travel.owner.value, ALONG_OWNER);
        assert!(travel.direction.is_none());
        assert_eq!(operation.operation.value, 4);
        assert!(options["f3d:contour_flange_side"].is_object(), "{options}");
        let direction = &options["f3d:contour_flange_direction"]["value"]["value"];
        assert_eq!(direction, "profile_normal", "{options}");
        assert!(!charged(&codes, VECTOR_ASSUMED), "{codes:?}");
    }
}

#[test]
fn a_current_contour_flange_reads_a_profile_of_separate_curve_picks() {
    let cases: [&'static [u64]; 2] = [&[31], &[31, 35, 33]];
    for picks in cases {
        let flange = ContourFlange {
            picks,
            ..ContourFlange::PLAIN
        };
        let (operation, _, _) = decode(7, flange, Rule::new(1));
        let current = operation
            .expect("the operation frame")
            .current
            .expect("the version-7 frame");
        let read = current.profile_curves.iter();
        assert_eq!(
            read.map(|curve| (curve.sketch, curve.curve))
                .collect::<Vec<_>>(),
            picks
                .iter()
                .map(|curve| (PICKED_SKETCH, *curve))
                .collect::<Vec<_>>()
        );
        assert!(current.separate_picks);
    }
    let (operation, _, _) = decode(7, ContourFlange::PLAIN, Rule::new(1));
    let current = operation.expect("the operation frame").current;
    assert!(!current.expect("the version-7 frame").separate_picks);
}

fn end(ir: &Value, limit: &Value) -> f64 {
    match limit["kind"].as_str() {
        Some("at_origin") => 0.0,
        Some("amount") => scalar(ir, &limit["value"]),
        _ => panic!("another limit: {limit}"),
    }
}

fn stated(bytes: &'static [u8]) -> (Arc<cadmpeg_ir::codec::DecodeResult>, Value, Value) {
    let result = super::corpus_decode(bytes);
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let sheet = operation(feature(&ir, "ContourFlange1"), "sheet_metal").clone();
    assert_eq!(sheet["kind"]["kind"], "contour_flange", "{sheet}");
    (result, ir, sheet)
}

#[test]
fn a_contour_flange_states_the_side_of_its_first_picked_curve() {
    for (bytes, side) in [
        (
            &include_bytes!("../../../../corpus/f3d/contour_flange_side_two.f3d")[..],
            Some("left"),
        ),
        (
            &include_bytes!("../../../../corpus/f3d/contour_flange_second_curve_first.f3d")[..],
            None,
        ),
    ] {
        let (_, ir, sheet) = stated(bytes);
        let flange = &sheet["kind"]["value"];
        let profile = picks(&flange["profile"]);
        assert_eq!(profile.len(), 2, "{sheet}");
        for pick in profile {
            assert_eq!(pick["target"]["kind"], "sketch_entity", "{sheet}");
        }
        assert_eq!(flange["thickness"]["kind"], "one_side", "{sheet}");
        let thickness = &flange["thickness"]["value"];
        assert!(
            (scalar(&ir, &thickness["value"]) - 2.5).abs() < 1e-9,
            "{sheet}"
        );
        assert_eq!(thickness["side"]["kind"].as_str(), side, "{sheet}");
        let stored = &sheet["native_options"]["f3d:contour_flange_side"];
        assert_eq!(stored.is_object(), side.is_none(), "{sheet}");
        assert!(flange["bend"]["radius"].is_null(), "{sheet}");
        assert_eq!(flange["bend"]["radius_side"], "inside", "{sheet}");
        let rule = cadmpeg_test_support::wire::row(
            &ir["design"]["sheet_metal_rules"],
            "id",
            flange["rule"].as_str().expect("rule id"),
        );
        for value in [&rule["thickness"], &rule["bend"]["radius"]] {
            assert!((scalar(&ir, value) - 2.5).abs() < 1e-9, "{rule}");
        }
        let extent = &flange["extent"];
        assert!((end(&ir, &extent["end"]) - 25.0).abs() < 1e-9, "{sheet}");
        assert_eq!(extent["start"]["kind"], "at_origin", "{sheet}");
    }
}

#[test]
fn a_contour_flange_travels_along_the_normal_of_its_sketch() {
    for (bytes, along, against, span) in [
        (
            &include_bytes!("../../../../corpus/f3d/contour_flange_negative.f3d")[..],
            0.0,
            25.0,
            [0.0, 25.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/contour_flange_two_sides.f3d")[..],
            25.0,
            10.0,
            [-25.0, 10.0],
        ),
    ] {
        let (result, ir, sheet) = stated(bytes);
        let native = f3d_native(result.ir());
        let mut placements = native.design_sketch_placements.iter();
        assert!(placements.any(|placement| (placement.transform()[2][2] + 1.0).abs() < 1e-9));

        let extent = &sheet["kind"]["value"]["extent"];
        assert_eq!(extent["kind"], "between", "{sheet}");
        for (limit, expected) in [("end", along), ("start", against)] {
            let distance = end(&ir, &extent[limit]);
            assert!((distance - expected).abs() < 1e-9, "{limit}: {sheet}");
        }
        let thickness = &sheet["kind"]["value"]["thickness"]["value"];
        assert_eq!(thickness["side"]["kind"], "right", "{sheet}");
        assert!(
            (scalar(&ir, &thickness["value"]) - 2.5).abs() < 1e-9,
            "{sheet}"
        );
        let mut codes = result.report().losses.iter().map(|loss| &loss.code);
        assert!(!codes.any(|code| code.to_string().ends_with(VECTOR_ASSUMED)));

        let points = result.ir().geometry.points.iter();
        let heights = points.map(|point| point.position().get().z);
        let [low, high] = heights.fold([f64::MAX, f64::MIN], |[low, high], z| {
            [low.min(z), high.max(z)]
        });
        assert!((low - span[0]).abs() < 1e-6, "{low}");
        assert!((high - span[1]).abs() < 1e-6, "{high}");
    }
}

#[test]
fn a_current_contour_flange_reads_its_unit_vector() {
    let along_z = ContourFlange {
        direction: [0.0, 0.0, 1.0],
        ..ContourFlange::PLAIN
    };
    let (operation, _, codes) = decode(7, along_z, Rule::new(1));
    let travel = operation.expect("the operation frame").travel;
    let direction = travel.expect("the travel").direction.expect("the vector");
    assert!((direction.value.get().z - 1.0).abs() < 1e-12);
    assert!(charged(&codes, VECTOR_ASSUMED), "{codes:?}");
}

#[test]
fn a_current_contour_flange_is_built_with_the_radius_of_its_rule() {
    let own = ContourFlange {
        bend_radius_override: true,
        ..ContourFlange::PLAIN
    };
    for (flange, version, stated, assumed) in [
        (ContourFlange::PLAIN, 1, true, false),
        (ContourFlange::PLAIN, 0, true, true),
        (own, 1, false, false),
    ] {
        let (_, options, codes) = decode(7, flange, Rule::new(version));
        let radius = &options["f3d:contour_flange_rule_radius"];
        assert_eq!(radius.is_object(), stated, "{options}");
        if stated {
            let value = radius["value"]["value"].as_f64().expect("a radius");
            assert!((value - 5.0).abs() < 1e-9, "{value}");
        }
        assert_eq!(charged(&codes, RULE_RADIUS_ASSUMED), assumed, "{codes:?}");
    }
}

#[test]
fn a_frame_outside_the_version_seven_grammar_is_not_read() {
    let plain = ContourFlange::PLAIN;
    for flange in [
        ContourFlange {
            symmetric: 1,
            two_sides: 1,
            against_owner: true,
            ..plain
        },
        ContourFlange {
            two_sides: 1,
            ..plain
        },
        ContourFlange {
            against_owner: true,
            ..plain
        },
        ContourFlange {
            second_side: 1,
            centered: 1,
            ..plain
        },
        ContourFlange {
            symmetric: 2,
            ..plain
        },
        ContourFlange {
            direction: [0.0, 0.0, 2.0],
            ..plain
        },
        ContourFlange {
            control: 2,
            ..plain
        },
        ContourFlange { flip: 1, ..plain },
    ] {
        assert!(decode(7, flange, Rule::new(1)).0.is_none());
    }
    assert!(decode(8, plain, Rule::new(1)).0.is_none());
}
