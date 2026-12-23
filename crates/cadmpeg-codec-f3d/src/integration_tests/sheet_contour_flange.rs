// SPDX-License-Identifier: Apache-2.0
//! The extent, the side and the bend radius that a design states for a
//! contour flange of the current scope version.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::records::feature::scope::DesignFeatureKind;
use crate::records::feature::sheet_metal::contour::{
    DesignContourExtent, DesignContourFlangeOperation,
};
use crate::records::feature::sheet_metal::DesignFlangeSide;
use crate::test_support::design_facts::{feature, operation, rows, scalar, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::sheet_metal_fixture::{
    f3d_with_contour_flange, ContourFlange, AGAINST_OWNER, ALONG_OWNER, PROFILE_GROUP,
};
use crate::test_support::sheet_metal_rule::Rule;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const RULE_RADIUS_ASSUMED: &str = "feature.contour-rule-radius-assumed";
const VECTOR_ASSUMED: &str = "feature.contour-owner-vector-direction-assumed";

/// The native operation of `flange`, the options of its feature, and the codes
/// of the losses.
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

/// The sketch of each flange has the normal -z. A box beside the flange spans
/// z = 0 to 10 mm.
#[test]
fn a_contour_flange_travels_along_the_normal_of_its_sketch() {
    for (bytes, along, against, span) in [
        (
            &include_bytes!("../../../../corpus/f3d/contour_flange_negative.f3d")[..],
            -25.0,
            None,
            [0.0, 25.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/contour_flange_two_sides.f3d")[..],
            25.0,
            Some(10.0),
            [-25.0, 10.0],
        ),
    ] {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
        let native = f3d_native(result.ir());
        let mut placements = native.design_sketch_placements.iter();
        assert!(placements.any(|placement| (placement.transform()[2][2] + 1.0).abs() < 1e-9));

        let ir = wire(result.ir());
        let options = &operation(feature(&ir, "ContourFlange1"), "sheet_metal")["native_options"];
        let direction = &options["f3d:contour_flange_direction"]["value"]["value"];
        assert_eq!(direction, "profile_normal", "{options}");
        let distance = scalar(&ir, &options["f3d:contour_flange_distance"]["value"]);
        assert!((distance - along).abs() < 1e-9, "{distance}");
        let second = &options["f3d:contour_flange_against_distance"];
        assert_eq!(second.is_object(), against.is_some(), "{options}");
        if let Some(against) = against {
            let distance = scalar(&ir, &second["value"]);
            assert!((distance - against).abs() < 1e-9, "{distance}");
        }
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
