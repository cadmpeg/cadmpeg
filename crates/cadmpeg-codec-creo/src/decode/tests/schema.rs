// SPDX-License-Identifier: Apache-2.0
//! Synthetic byte-literal tests for the container framing and honest decode.
//!
//! No external CAD file is used; every fixture is a hand-built PSB byte image
//! exercising the `#UGC:2` framing, the `#\n#<name>\n` section-boundary rule, the
//! persistence-layout signals, and the `srf_array`/`crv_array` count headers.

use crate::test_support::build_prt;
use crate::test_support::test_design as design;
use crate::test_support::visibgeom_payload;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::scalar::Angle;

#[test]
fn decode_keeps_the_round_roster_native_without_selecting_its_neighbors() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = b"\x04\xeb\x04\x00\x10\x01\x00\xe5\xe3\xf6\x83\x91\xe1\
        \xe0\x21edgs_affected\0\xf8\x02\x2c\x2d"
        .to_vec();
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Round id 4\0".to_vec()),
        ],
    );
    let result = crate::test_support::decode_prt(&data);
    let feature = design::feature(result.ir(), 4);

    design::assert_unread_round(feature);
    assert_eq!(design::integers(feature, "affected_edge_ids"), [44, 45]);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(
                |loss| loss.code == crate::loss::CreoLossCode::FeatureBlendEdgesUnresolved.kind()
            )
            .count(),
        1
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

fn revolution_decode(choices: &[u8], angle: Option<&[u8]>) -> cadmpeg_ir::codec::DecodeResult {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 40, 0x01, 0, 0]);
    let mut allfeatur = b"\x28\xeb\x04\xe3\xf6\x83\x95\xe1\x02\x83\xdf\xf6\xe3".to_vec();
    allfeatur.extend_from_slice(choices);
    let mut sections = vec![
        ("VisibGeom", geometry),
        ("AllFeatur", allfeatur),
        (
            "DEPDB_DATA",
            b"\xe3icon\0protrevolve\0Revolve id 40\0".to_vec(),
        ),
    ];
    if let Some(angle) = angle {
        let mut prototype =
            b"\xe3\xe0\x00dtl_named_item\0\xe2\xe0\x00dtl_item\0\xe2\xe0\x0aname\0\xe1\
            \xe0\x01type\0\x08\xe0\x01dim_type\0\x15\xe0\x01feat_id\0\x28\
            \xe0\x01attr_arr\0\xf8\x02\x81\x81\x20\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0"
                .to_vec();
        prototype.extend_from_slice(angle);
        prototype.extend_from_slice(b"\xe0\x02bck_value\0");
        prototype.extend_from_slice(angle);
        let (dimensions, _) = crate::test_support::dim_array(
            b"",
            &[
                crate::test_support::DimSlot::Null,
                crate::test_support::DimSlot::Prototype(&prototype),
            ],
        );
        sections.push(("BasFullData", dimensions));
    }
    let data = build_prt("c", &sections);
    crate::test_support::decode_prt(&data)
}

fn revolve_extent(result: &cadmpeg_ir::codec::DecodeResult) -> Option<&Span<Angle>> {
    design::revolve(design::feature(result.ir(), 40))
        .span
        .as_ref()
}

const TO_ANGLE_CHOICES: &[u8] = b"\x00\x00\xea\x44\x00\x00\xf6\xf6\xf6\x00\x00\x00\x00";
const FULL_TURN_DEGREES: &[u8] = b"\x2f\x76\x80";

#[test]
fn to_angle_revolution_with_a_360_degree_dimension_decodes_a_full_turn() {
    let result = revolution_decode(TO_ANGLE_CHOICES, Some(FULL_TURN_DEGREES));
    assert_eq!(
        revolve_extent(&result),
        Some(&Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Angle::new(std::f64::consts::TAU).unwrap()
            ))),
        })
    );
    let records =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["feature_revolution_extents"];
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].fields().unwrap()["kind"], "full_turn");
}

#[test]
fn a_to_angle_dimension_below_360_degrees_states_its_magnitude() {
    let result = revolution_decode(TO_ANGLE_CHOICES, Some(b"\x2f\x66\xe0"));
    assert_eq!(
        revolve_extent(&result),
        Some(&Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Angle::new(183.0_f64.to_radians()).unwrap()
            ))),
        })
    );
    assert!(result
        .ir()
        .native
        .namespace_any("creo")
        .expect("Native namespace")
        .arenas()
        .get("feature_revolution_extents")
        .is_none_or(Vec::is_empty));
}

#[test]
fn revolution_without_a_to_angle_dimension_has_no_extent() {
    let symmetric = b"\x00\x00\xeb\x20\x04\x00\x00\x83\xcf\xf6\xf6\x00\x00\x00\x00";
    for (choices, angle) in [
        (TO_ANGLE_CHOICES, None),
        (symmetric.as_slice(), Some(FULL_TURN_DEGREES)),
    ] {
        let result = revolution_decode(choices, angle);
        assert_eq!(revolve_extent(&result), None);
        assert!(result
            .ir()
            .native
            .namespace_any("creo")
            .expect("Native namespace")
            .arenas()
            .get("feature_revolution_extents")
            .is_none_or(Vec::is_empty));
    }
}
