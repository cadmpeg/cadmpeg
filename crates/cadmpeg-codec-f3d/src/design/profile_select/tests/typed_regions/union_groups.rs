// SPDX-License-Identifier: Apache-2.0
//! Whole-loop region groups whose first region is the union of their further
//! regions.

use super::*;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup;

fn concentric_sketch(
    placement: &DesignSketchPlacement,
) -> (SketchId, Vec<SketchEntity>, [Sketch; 1]) {
    let sketch_id = neutral_sketch_id(placement);
    let entities: Vec<_> = [(11, 9.0), (12, 4.0), (13, 1.0)]
        .into_iter()
        .map(|(id, radius)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, id, 0),
                sketch_id.clone(),
                SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    let sketches = [crate::design::test_support::sketch_of_loops(
        sketch_id.clone(),
        entities
            .iter()
            .map(|entity| vec![entity.id().clone()])
            .collect(),
    )];
    (sketch_id, entities, sketches)
}

fn stored_region(outer: u64, holes: &[u64]) -> Vec<DesignProfileCurveLoop> {
    std::iter::once((outer, true))
        .chain(holes.iter().map(|hole| (*hole, false)))
        .map(|(primary_id, outer)| DesignProfileCurveLoop {
            outer,
            entries: vec![DesignProfileCurveEntry {
                primary_id,
                primary_id_offset: 0,
                secondary_id: 0,
                entry_fields: [1, 1, 1],
                assumed_kind: None,
            }],
        })
        .collect()
}

pub(in crate::design::profile_select) fn grouped_selection(
    record_index: u32,
    ordinal: u32,
    groups: Vec<DesignProfileRegionGroup>,
) -> DesignProfileCurveSelection {
    let mut selection = loop_selection(record_index, ordinal, &[11], true);
    let mut cursor = 576_u64;
    selection.groups = groups;
    for group in &mut selection.groups {
        if group.lone_ordinal == Some(0) {
            cursor += 8;
        }
        let is_lone = group.lone_ordinal.is_some();
        for (position, region) in std::iter::once(&mut group.region)
            .chain(group.further.iter_mut())
            .enumerate()
        {
            cursor += 4;
            for loop_ in region {
                cursor += 4;
                for entry in &mut loop_.entries {
                    entry.primary_id_offset = cursor + 4;
                    cursor += 40;
                }
                cursor += 1;
            }
            if position == 0 && !is_lone {
                cursor += 4;
            }
        }
    }
    selection.identity_end_offset = selection.lists_end().unwrap();
    selection
}

fn resolve_groups(
    selections: &[DesignProfileCurveSelection],
) -> Option<crate::design::profiles::ProfileRef> {
    let mut group = group();
    group
        .try_set_members(group.members()[..selections.len()].to_vec())
        .unwrap();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let placements = [placement()];
    let (_, entities, sketches) = concentric_sketch(&placements[0]);
    let curves = [
        stream_sketch_curve(31, 11, 0),
        stream_sketch_curve(32, 12, 0),
        stream_sketch_curve(33, 13, 0),
    ];
    let mut resolution = planar_resolution(&[], &placements, &curves, &sketches, &entities).paths;
    resolution.profile_curves = selections;
    resolve_entity_selection_profile(&group, &resolution)
}

fn regions(regions: Vec<SketchProfileRegion>) -> crate::design::profiles::ProfileRef {
    let (sketch_id, _, _) = concentric_sketch(&placement());
    crate::design::profiles::ProfileRef::Planar(
        crate::design::profiles::PlanarProfileRef::sketch_regions(sketch_id, regions).unwrap(),
    )
}

fn group_of(region: Vec<DesignProfileCurveLoop>) -> DesignProfileRegionGroup {
    DesignProfileRegionGroup {
        region,
        ..DesignProfileRegionGroup::default()
    }
}

#[test]
fn first_whole_loop_region_that_its_further_regions_compose_adds_no_region() {
    let union = DesignProfileRegionGroup {
        region: stored_region(11, &[13]),
        further: vec![stored_region(11, &[12]), stored_region(12, &[13])],
        ..DesignProfileRegionGroup::default()
    };
    let expected = Some(regions(vec![
        SketchProfileRegion::loops(0, vec![1]).unwrap(),
        SketchProfileRegion::loops(1, vec![2]).unwrap(),
    ]));
    assert_eq!(
        resolve_groups(&[
            grouped_selection(10, 0, vec![union.clone()]),
            grouped_selection(11, 1, vec![group_of(stored_region(12, &[13]))]),
        ]),
        expected
    );
    assert_eq!(
        resolve_groups(&[
            grouped_selection(10, 0, vec![union]),
            grouped_selection(11, 1, vec![group_of(stored_region(11, &[13]))]),
        ]),
        expected
    );
}

#[test]
fn first_whole_loop_region_that_its_further_regions_do_not_compose_is_kept() {
    let partial = DesignProfileRegionGroup {
        region: stored_region(11, &[13]),
        further: vec![stored_region(11, &[12])],
        ..DesignProfileRegionGroup::default()
    };
    assert_eq!(
        resolve_groups(&[
            grouped_selection(10, 0, vec![partial]),
            grouped_selection(11, 1, vec![group_of(stored_region(13, &[]))]),
        ]),
        Some(regions(vec![
            SketchProfileRegion::loops(0, vec![2]).unwrap(),
            SketchProfileRegion::loops(0, vec![1]).unwrap(),
            SketchProfileRegion::loops(2, vec![]).unwrap(),
        ]))
    );
}

/// The outline of a group and the parts of a group without a first region in one
/// selection.
#[test]
fn an_outline_that_the_parts_of_all_groups_compose_adds_no_region() {
    let outline = || DesignProfileRegionGroup {
        region: stored_region(11, &[]),
        further: vec![stored_region(11, &[12]), stored_region(12, &[13])],
        ..DesignProfileRegionGroup::default()
    };
    let lone = |region| DesignProfileRegionGroup {
        region,
        lone_ordinal: Some(0),
        ..DesignProfileRegionGroup::default()
    };
    let whole = SketchProfileRegion::loops(0, vec![]).unwrap();
    let ring = SketchProfileRegion::loops(0, vec![1]).unwrap();
    let inner = SketchProfileRegion::loops(1, vec![2]).unwrap();
    let disc = SketchProfileRegion::loops(2, vec![]).unwrap();
    let read = |groups| resolve_groups(&[grouped_selection(10, 0, groups)]);
    assert_eq!(
        read(vec![outline(), lone(stored_region(13, &[]))]),
        Some(regions(vec![ring.clone(), inner.clone(), disc.clone()]))
    );
    assert_eq!(
        read(vec![outline(), lone(stored_region(12, &[13]))]),
        Some(regions(vec![whole.clone(), ring.clone(), inner.clone()])),
        "the parts leave the disc open"
    );
    assert_eq!(
        read(vec![outline(), group_of(stored_region(13, &[]))]),
        Some(regions(vec![whole, ring, inner, disc]))
    );
}
