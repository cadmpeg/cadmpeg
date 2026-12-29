// SPDX-License-Identifier: Apache-2.0

use super::{resolved_rings, rings_of_parts};
use crate::design::profile_select::stored_rings::{Entry, Loop, StoredRegion};
use crate::design::sketch_curves::SketchCurveIndex;
use crate::test_support::region_selection::{fixture_with_pieces, line};
use cadmpeg_f3d_native::ids::native_stream;

fn ring(outer: bool, curves: &[u64]) -> Loop {
    let entries = curves.iter().map(|primary_id| Entry {
        primary_id: *primary_id,
        secondary_id: 0,
        reversed: false,
        piece: [1, 1],
    });
    Loop {
        entries: entries.collect(),
        outer,
    }
}

/// The first region repeats the curves of its parts, so it counts only without
/// parts.
#[test]
fn the_rings_of_the_parts_stand_for_the_first_region() {
    let own = ring(true, &[31, 34]);
    let part = ring(true, &[31]);
    let hole = ring(false, &[47]);
    let rings = |further: Vec<Vec<Loop>>| {
        let region = StoredRegion {
            first: vec![own.clone()],
            further,
        };
        rings_of_parts(&[region]).cloned().collect::<Vec<_>>()
    };
    assert_eq!(rings(Vec::new()), std::slice::from_ref(&own));
    let further = vec![vec![part.clone(), hole.clone()], vec![part.clone()]];
    assert_eq!(rings(further), [part.clone(), hole, part]);
}

/// An entry has no secondary number here, so it names each curve with its
/// primary number.
#[test]
fn the_curves_of_a_shared_name_are_not_told_apart() {
    let geometry = vec![line((0.0, 0.0), (1.0, 0.0)); 5];
    let (sketch, _, mut curves, _) = fixture_with_pieces(geometry, &[], &[]);
    let names = [(31, 8), (34, 0), (34, 0), (47, 1), (47, 2)];
    for (curve, (primary, secondary)) in curves.iter_mut().zip(names) {
        curve.primary_id = std::num::NonZeroU64::new(primary).unwrap();
        curve.secondary_id = secondary;
    }
    let index = SketchCurveIndex::new(&curves);
    let ids = curves
        .iter()
        .map(|curve| index.entity_id(&sketch.id, curve))
        .collect::<Vec<_>>();
    let stream = native_stream(&curves[0].id).unwrap();
    let owner = curves[0].owner_reference.unwrap();
    let resolved = |names: &[u64]| {
        let region = StoredRegion {
            first: vec![ring(true, names)],
            further: Vec::new(),
        };
        resolved_rings(&[region], &sketch.id, &index, (stream, owner))
    };
    let (rings, shared) = resolved(&[31]);
    assert_eq!(rings[0][0].0.entity, ids[0]);
    assert!(shared.is_empty());
    for (name, sharing) in [(34, &ids[1..3]), (47, &ids[3..])] {
        let (rings, shared) = resolved(&[31, name]);
        assert_eq!(rings[0][0].0.entity, ids[0]);
        assert!(ids.iter().all(|id| *id != rings[0][1].0.entity));
        assert_eq!(shared, sharing.iter().cloned().collect());
    }
}
