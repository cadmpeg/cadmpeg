// SPDX-License-Identifier: Apache-2.0
//! Dress-up operation wire-form tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cadmpeg_core::json;

use super::*;
use crate::design::names::NameKind;
use crate::design::ops::shared::tests::fixtures::unread;
use crate::design::ops::shared::tests::generated::{
    edge_selection as selection, point_construction,
};
use crate::design::tests::unit_variants::{assert_units_refuse_value, reads, Reader};
use crate::test_support::round_trip::{refuses, to_value};

fn hole_positions() -> Vec<HolePositions> {
    vec![
        HolePositions::Points {
            points: selection(1),
            centers: Some(BTreeSet::from([CenterSource::Arcs, CenterSource::Points])),
        },
        HolePositions::Points {
            points: unread(),
            centers: None,
        },
        HolePositions::Placed(vec![point_construction(NameKind::Edge)]),
        HolePositions::PointsAndPlaced {
            points: selection(1),
            centers: Some(BTreeSet::from([CenterSource::Points])),
            placed: vec![point_construction(NameKind::Edge)],
        },
        HolePositions::PointsAndPlaced {
            points: unread(),
            centers: None,
            placed: vec![point_construction(NameKind::Edge)],
        },
    ]
}

#[test]
fn hole_centers_are_a_sorted_set_that_refuses_null_and_repeats() {
    let positions = hole_positions().remove(0);
    let mut wire = to_value(&positions);
    assert_eq!(wire["value"]["centers"], json!(["points", "arcs"]));
    wire["value"]["centers"] = json!(null);
    assert!(refuses::<HolePositions>(&wire.to_string()).contains("centers"));
    wire["value"]["centers"] = json!(["arcs", "arcs"]);
    assert!(refuses::<HolePositions>(&wire.to_string()).contains("twice"));
    refuses::<HolePositions>(
        r#"{"kind": "points_and_placed", "value": {"points": {"at": "input", "picks": "unread"}, "centers": null, "placed": []}}"#,
    );
}

/// §2.5: each value has one spelling, so a unit variant of an adjacently
/// tagged enum is its `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 11] = [
        ("ChamferMeasure", reads::<ChamferMeasure>),
        ("CornerStyle", reads::<CornerStyle>),
        ("EmbossEffect", reads::<EmbossEffect>),
        ("EmbossMapping", reads::<EmbossMapping>),
        ("FilletProfile", reads::<FilletProfile>),
        ("FilletSize", reads::<FilletSize>),
        ("HoleBottom", reads::<HoleBottom>),
        ("HoleHead", reads::<HoleHead>),
        ("Overflow", reads::<Overflow>),
        ("ThreadLength", reads::<ThreadLength>),
        ("TransitionKind", reads::<TransitionKind>),
    ];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/dressup.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}
