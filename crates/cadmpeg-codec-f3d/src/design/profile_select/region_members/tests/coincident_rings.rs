// SPDX-License-Identifier: Apache-2.0

use super::*;

type StoredMember = (u32, u32, [u32; 2]);

/// A selection of one selected region with loop `own`, made up of `atomics`.
/// Each atomic region is an exterior loop and an optional hole loop.
fn atomic_operand(
    own: &[StoredMember],
    atomics: &[(&[StoredMember], Option<&[StoredMember]>)],
) -> DesignSketchProfileOperand {
    let ring = |members: &[StoredMember], hole: bool| {
        let members = members
            .iter()
            .map(|(primary, flag, [piece, count])| cadmpeg_core::json!({"kind_offset":0,"curve_primary_id":primary,"curve_primary_id_offset":0,"incidence_words_offset":0,"incidence_words":[0,0,0,flag,piece,count,0,0],"kind":3}))
            .collect::<Vec<_>>();
        cadmpeg_core::json!({"member_count_offset":0,"members":members,"hole":hole})
    };
    let atomics = atomics
        .iter()
        .map(|(outer, hole)| {
            let loops = std::iter::once(ring(outer, false))
                .chain(hole.iter().map(|hole| ring(hole, true)))
                .collect::<Vec<_>>();
            cadmpeg_core::json!({"region_ordinal":0,"loop_count_offset":0,"loops":loops})
        })
        .collect::<Vec<_>>();
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal":0,"record_index":1,"byte_offset":0,"class_tag":"411","asset_id":"00000000-0000-0000-0000-000000000001","asset_id_offset":1,"entity_id":"1_42","entity_suffix":42,"entity_reference_offset":2,"paired_class_tag":"262","paired_byte_offset":3,
        "region_selection":{"record_index":4,"byte_offset":0,"class_tag":"382","region_count_offset":0,"regions":[ring(own, false)],"atomic_regions":atomics,"companion_class_tag":"291","companion_byte_offset":0}
    })).unwrap()
}

/// A plate of curves 1 to 4 whose top side lies on the longer line 5, with a
/// square island of curves 6 to 9.
fn plate_with_island() -> Vec<SketchEntity> {
    let id = rounded_id();
    vec![
        line(&id, 1, (0., 0.), (10., 0.)),
        line(&id, 2, (10., 0.), (10., 8.)),
        line(&id, 3, (10., 8.), (0., 8.)),
        line(&id, 4, (0., 8.), (0., 0.)),
        line(&id, 5, (12., 8.), (-2., 8.)),
        line(&id, 6, (3., 3.), (5., 3.)),
        line(&id, 7, (5., 3.), (5., 5.)),
        line(&id, 8, (5., 5.), (3., 5.)),
        line(&id, 9, (3., 5.), (3., 3.)),
    ]
}

const PLATE: [StoredMember; 5] = [
    (1, 0, [1, 1]),
    (2, 0, [1, 1]),
    (3, 0, [1, 1]),
    (4, 0, [1, 1]),
    (5, 0, [2, 3]),
];

fn island(flag: u32, primaries: std::ops::RangeInclusive<u32>) -> Vec<StoredMember> {
    primaries.map(|primary| (primary, flag, [1, 1])).collect()
}

#[test]
fn a_coincident_exterior_and_an_island_settled_by_flags_select_both_atomic_regions() {
    let entities = plate_with_island();
    let curves = (1u32..=9)
        .map(|primary| curve_identity(primary, None))
        .collect::<Vec<_>>();
    let sketch = sketch_of(rounded_id());
    let (hole, inner) = (island(1, 6..=9), island(0, 6..=9));
    let profile = atomic_operand(
        &PLATE,
        &[
            (PLATE.as_slice(), Some(hole.as_slice())),
            (inner.as_slice(), None),
        ],
    );
    let selected = with_resolution(&entities, |work, resolution| {
        let selected = resolve(
            "stream",
            &profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            Reading::STATED,
        )?;
        work.finish_selection();
        assert!(work.losses().is_empty());
        let losses = work.coincident_losses([0; 2], "Feature 1");
        let codes = losses
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>();
        assert_eq!(codes, ["feature.profile-coincident-direction-assumed"]);
        Ok(selected)
    });
    let Some(PlanarProfileRef::SketchRegions { regions, .. }) = selected else {
        panic!("the two atomic regions");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary: plate,
        hole_boundaries: plate_holes,
    }, SketchProfileRegion::Trimmed {
        outer_boundary: square,
        hole_boundaries: square_holes,
    }] = regions.as_slice()
    else {
        panic!("two trimmed regions");
    };
    let square_curves = entities[5..]
        .iter()
        .map(SketchEntity::id)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(plate.iter().count(), 4);
    assert!(plate
        .iter()
        .all(|use_| !square_curves.contains(&use_.entity)));
    let [plate_hole] = plate_holes.as_slice() else {
        panic!("the island is the one hole of the plate");
    };
    assert!(square_holes.is_empty());
    for boundary in [plate_hole, square] {
        assert_eq!(
            boundary
                .iter()
                .map(|use_| &use_.entity)
                .collect::<std::collections::HashSet<_>>(),
            square_curves
        );
    }
}

#[test]
fn an_island_of_opposed_coincident_lines_stays_unread() {
    let id = rounded_id();
    let mut entities = plate_with_island();
    entities.extend([
        line(&id, 10, (5., 3.), (3., 3.)),
        line(&id, 11, (5., 5.), (5., 3.)),
        line(&id, 12, (3., 5.), (5., 5.)),
        line(&id, 13, (3., 3.), (3., 5.)),
    ]);
    let curves = (1u32..=13)
        .map(|primary| curve_identity(primary, None))
        .collect::<Vec<_>>();
    let sketch = sketch_of(id);
    let (hole, inner) = (island(1, 6..=13), island(0, 6..=13));
    let profile = atomic_operand(
        &PLATE,
        &[
            (PLATE.as_slice(), Some(hole.as_slice())),
            (inner.as_slice(), None),
        ],
    );
    let selected = with_resolution(&entities, |_, resolution| {
        resolve(
            "stream",
            &profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            Reading::STATED,
        )
    });
    assert!(selected.is_none());
}
