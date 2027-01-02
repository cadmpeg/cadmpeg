// SPDX-License-Identifier: Apache-2.0
//! Operands of an Extrude over several Sketches, read from their stored rings.

use super::*;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profile_select::separate_operands::{close, read, OperandProfiles};
use crate::design::profiles::PlanarProfileRef;
use crate::loss::F3dLossCode;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;
use std::collections::BTreeSet;
use std::f64::consts::TAU;

const INNER: u64 = 11;
const OUTER: u64 = 12;
const HIGH: u64 = 13;
const LOW: u64 = 14;
const BOTTOM: u64 = 21;
const BOTTOM_BACK: u64 = 22;
const RIGHT: u64 = 23;
const TOP: u64 = 24;
const TOP_TWIN: u64 = 25;
const LEFT: u64 = 26;

const OPERAND: u32 = 10;

type Stored = (u64, bool, [u32; 2]);
type Parts = [[Stored; 6]; 3];

/// Two circles about the origin, two lines that cut the ring between them open
/// on its left, and a slot through this opening whose long sides have two lines
/// each.
fn curves() -> Vec<(u64, SketchGeometry)> {
    let line = |from: (f64, f64), to: (f64, f64)| {
        SketchGeometry::line(Point2::new(from.0, from.1), Point2::new(to.0, to.1)).unwrap()
    };
    let circle =
        |radius| SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap());
    vec![
        (INNER, circle(4.0).unwrap()),
        (OUTER, circle(7.0).unwrap()),
        (HIGH, line((-9.0, 3.0), (-2.0, 3.0))),
        (LOW, line((-9.0, -3.0), (-2.0, -3.0))),
        (BOTTOM, line((-8.0, -1.0), (-2.5, -1.0))),
        (BOTTOM_BACK, line((-2.5, -1.0), (-8.0, -1.0))),
        (RIGHT, line((-2.5, -1.0), (-2.5, 1.0))),
        (TOP, line((-2.5, 1.0), (-8.0, 1.0))),
        (TOP_TWIN, line((-2.5, 1.0), (-8.0, 1.0))),
        (LEFT, line((-8.0, 1.0), (-8.0, -1.0))),
    ]
}

/// The ring without its opening. The first piece of a circle holds angle zero.
const OPEN_RING: [Stored; 4] = [
    (INNER, true, [1, 2]),
    (OUTER, false, [1, 2]),
    (HIGH, false, [2, 3]),
    (LOW, true, [2, 3]),
];

const SLOT: [Stored; 6] = [
    (BOTTOM_BACK, true, [1, 1]),
    (BOTTOM, true, [1, 1]),
    (TOP_TWIN, false, [1, 1]),
    (TOP, false, [1, 1]),
    (RIGHT, false, [1, 1]),
    (LEFT, false, [1, 1]),
];

/// The parts of the slot between its ends and the two circles.
const PARTS: Parts = [
    [
        (LEFT, false, [1, 1]),
        (TOP_TWIN, false, [2, 2]),
        (BOTTOM, true, [1, 2]),
        (TOP, false, [2, 2]),
        (OUTER, true, [2, 2]),
        (BOTTOM_BACK, true, [2, 2]),
    ],
    [
        (TOP, false, [2, 3]),
        (TOP_TWIN, false, [2, 3]),
        (INNER, true, [2, 2]),
        (OUTER, false, [2, 2]),
        (BOTTOM, true, [2, 3]),
        (BOTTOM_BACK, true, [2, 3]),
    ],
    [
        (RIGHT, false, [1, 1]),
        (BOTTOM, true, [2, 2]),
        (INNER, false, [2, 2]),
        (TOP_TWIN, false, [1, 2]),
        (BOTTOM_BACK, true, [1, 2]),
        (TOP, false, [1, 2]),
    ],
];

/// An operand that selects the open ring, which also names the curves `lost`,
/// and the slot of `parts`.
fn operand(
    record: u32,
    suffix: u32,
    parts: Option<&Parts>,
    lost: &[Stored],
) -> DesignSketchProfileOperand {
    let ring = |ordinal: u32, entries: &[Stored]| {
        let members = entries
            .iter()
            .map(|(id, reversed, [piece, pieces])| {
                json!({
                    "kind": 3, "kind_offset": 0, "curve_primary_id": id,
                    "curve_primary_id_offset": 4,
                    "incidence_words": [0, 0, 0, u32::from(*reversed), piece, pieces, 0, 0],
                    "incidence_words_offset": 8,
                })
            })
            .collect::<Vec<_>>();
        json!({
            "region_ordinal": ordinal, "member_count_offset": 340, "members": members,
            "hole": false,
        })
    };
    let mut regions = vec![ring(0, &[&OPEN_RING[..], lost].concat())];
    regions.extend(parts.map(|_| ring(1, &SLOT)));
    let atomic_regions = parts
        .into_iter()
        .flatten()
        .map(|part| {
            let loops = vec![ring(1, part)];
            json!({"region_ordinal": 1, "loop_count_offset": 500, "loops": loops})
        })
        .collect::<Vec<_>>();
    json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": record, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": format!("Sketch_{suffix}"), "entity_suffix": suffix,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": regions, "atomic_regions": atomic_regions,
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap()
}

/// The profiles and the loss codes of an Extrude whose first operand selects
/// the open ring and the slot. Its second operand is on the Sketch `other`.
fn read_operands(parts: &Parts, other: u32) -> (OperandProfiles, Vec<String>) {
    read_all(vec![
        operand(OPERAND, 42, Some(parts), &[]),
        operand(OPERAND + 1, other, None, &[]),
    ])
}

fn read_all(operands: Vec<DesignSketchProfileOperand>) -> (OperandProfiles, Vec<String>) {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let mut identities = Vec::new();
    let mut entities = Vec::new();
    for (record, (id, geometry)) in (31..).zip(curves()) {
        identities.push(stream_sketch_curve(record, id, 0));
        entities.push(SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, id, 0),
            sketch_id.clone(),
            geometry,
        ));
    }
    let sketches = [Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
    }];
    let scope = DesignParameterScope::try_empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_native_profiles: Some(operands),
            ..Default::default()
        })),
        7,
    )
    .unwrap();
    let paths = planar_resolution(&[], &placements, &identities, &sketches, &entities).paths;
    let mut profiles = OperandProfiles::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        read(
            &[scope],
            &paths,
            [1.0e-7, 1.0e-9],
            &ProfileGeometryWork::new(),
            ctx,
            &mut profiles,
        )
    })
    .unwrap();
    let codes = losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect();
    (profiles, codes)
}

fn curves_of(boundary: &[TrimmedBoundaryUse]) -> BTreeSet<u64> {
    let sketch = neutral_sketch_id(&placement());
    curves()
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| {
            let entity = neutral_sketch_curve_id(&sketch, *id, 0);
            boundary.iter().any(|use_| use_.entity == entity)
        })
        .collect()
}

#[test]
fn pieces_and_sides_of_two_lines_state_the_areas_of_an_operand() {
    let (profiles, codes) = read_operands(&PARTS, 43);
    assert_eq!(profiles.len(), 1, "{codes:?}");
    let PlanarProfileRef::SketchRegions { regions, .. } =
        &profiles[&("stream".to_owned(), OPERAND)]
    else {
        panic!("regions");
    };
    let rings = regions
        .iter()
        .map(|region| match region {
            SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } if hole_boundaries.is_empty() => outer_boundary.as_slice(),
            _ => panic!("trimmed regions without holes"),
        })
        .collect::<Vec<_>>();
    let [open_ring, left, inside, right] = rings.as_slice() else {
        panic!("four regions: {}", rings.len());
    };
    assert_eq!(
        curves_of(open_ring),
        BTreeSet::from([INNER, OUTER, HIGH, LOW])
    );
    let half = (3.0_f64 / 7.0).asin();
    let entity = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), OUTER, 0);
    let arc = open_ring.iter().find(|use_| use_.entity == entity).unwrap();
    let [from, to] = arc.parameter_range.endpoints();
    assert!(((to - from).abs() - (TAU - 2.0 * half)).abs() < 1.0e-9);
    for (part, ends) in [
        (left, [LEFT, OUTER]),
        (inside, [OUTER, INNER]),
        (right, [INNER, RIGHT]),
    ] {
        let sides = curves_of(part);
        assert_eq!(part.len(), 4);
        assert!(ends.iter().all(|end| sides.contains(end)), "{sides:?}");
        for side in [[BOTTOM, BOTTOM_BACK], [TOP, TOP_TWIN]] {
            let named = side.iter().filter(|id| sides.contains(id)).count();
            assert_eq!(named, 1, "one line of each side: {sides:?}");
        }
    }
    let expected = F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind();
    assert_eq!(codes, [expected.local_code()]);
}

/// One of the two lines of a side names another piece than the other one, or
/// the only line of a side runs against its flag.
#[test]
fn an_operand_with_a_ring_that_does_not_close_stays_unread() {
    for (index, entry) in [(1, (BOTTOM, true, [1, 2])), (0, (RIGHT, true, [1, 1]))] {
        let mut parts = PARTS;
        parts[2][index] = entry;
        let (profiles, codes) = read_operands(&parts, 43);
        assert!(profiles.is_empty() && codes.is_empty(), "{codes:?}");
    }
}

#[test]
fn an_operand_charges_what_its_reading_skips_and_assumes() {
    let codes = |states_a_profile| {
        let work = ProfileGeometryWork::new();
        let own = work.with_isolated_flags();
        own.note(ProfileNotes::ARRANGEMENT_SKIPPED);
        own.note(ProfileNotes::PIECE_PARTITION);
        own.note(ProfileNotes::COINCIDENT);
        close(&work, &own, "stream:scope#7", states_a_profile);
        assert_eq!(work.assumed(), ProfileNotes::NONE);
        let losses = work.losses();
        losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>()
    };
    let skipped = F3dLossCode::FeatureProfileArrangementCapped.kind();
    let assumed = F3dLossCode::FeatureProfilePiecePartitionAssumed.kind();
    assert_eq!(codes(false), std::slice::from_ref(&skipped));
    assert_eq!(codes(true), [skipped, assumed]);
}

#[test]
fn operands_on_one_sketch_are_no_separate_operands() {
    let (profiles, codes) = read_operands(&PARTS, 42);
    assert!(profiles.is_empty() && codes.is_empty(), "{codes:?}");
}

/// The ring names the curve 99, which the Sketch does not hold.
#[test]
fn an_operand_ring_that_closes_without_a_lost_curve_is_read_with_a_loss() {
    let (profiles, codes) = read_all(vec![
        operand(OPERAND, 42, None, &[(99, false, [1, 1])]),
        operand(OPERAND + 1, 43, None, &[]),
    ]);
    let PlanarProfileRef::SketchRegions { regions, .. } =
        &profiles[&("stream".to_owned(), OPERAND)]
    else {
        panic!("regions");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed region: {regions:?}");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(
        curves_of(outer_boundary),
        BTreeSet::from([INNER, OUTER, HIGH, LOW])
    );
    let stale = F3dLossCode::FeatureProfileRegionIdentitiesStale.kind();
    assert!(
        codes.iter().any(|code| code == stale.local_code()),
        "{codes:?}"
    );
}
