// SPDX-License-Identifier: Apache-2.0
//! Whole-loop region groups whose first region is the union of their further
//! regions.

use super::*;
use crate::records::topology::entity_selection::DesignProfileRegionGroup;

/// Concentric circles of curve primaries 11, 12 and 13 with radii 9, 4 and 1:
/// profile 0 holds profile 1, and profile 1 holds profile 2.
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
                SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                    center: Point2::new(0.0, 0.0),
                    radius: Length::new(radius).unwrap(),
                })
                .unwrap(),
            )
        })
        .collect();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        configuration: None,
        visible: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: cadmpeg_ir::sketches::SketchProfiles::try_from(
            entities
                .iter()
                .map(|entity| {
                    vec![SketchEntityUse {
                        entity: entity.id().clone(),
                        reversed: false,
                    }]
                })
                .collect::<Vec<_>>(),
        )
        .unwrap(),
        native_ref: None,
    }];
    (sketch_id, entities, sketches)
}

/// One stored region: an exterior loop of one entry, then hole loops of one
/// entry each.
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
            }],
        })
        .collect()
}

/// A selection of region groups, with entry offsets in the typed-reference
/// identity record layout.
fn grouped_selection(
    record_index: u32,
    ordinal: u32,
    groups: Vec<DesignProfileRegionGroup>,
) -> DesignProfileCurveSelection {
    let mut selection = selection(record_index, ordinal, 11, true);
    let mut cursor = 576_u64;
    selection.groups = groups;
    for group in &mut selection.groups {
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
            if position == 0 {
                cursor += 4;
            }
        }
    }
    selection.identity_end_offset = selection.lists_end().unwrap();
    selection
}

fn resolve_groups(
    selections: &[DesignProfileCurveSelection],
) -> Option<cadmpeg_ir::features::profiles::ProfileRef> {
    let mut group = group();
    group.operand_role =
        crate::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let placements = [placement()];
    let (_, entities, sketches) = concentric_sketch(&placements[0]);
    let curves = [curve(31, 11, 0), curve(32, 12, 0), curve(33, 13, 0)];
    let mut resolution =
        planar_resolution(&[], &placements, &curves, &sketches, &entities).path_resolution();
    resolution.profile_curves = selections;
    resolve_entity_selection_profile(&group, &resolution)
}

fn regions(regions: Vec<SketchProfileRegion>) -> cadmpeg_ir::features::profiles::ProfileRef {
    let (sketch_id, _, _) = concentric_sketch(&placement());
    cadmpeg_ir::features::profiles::ProfileRef::Planar(
        cadmpeg_ir::features::profiles::PlanarProfileRef::sketch_regions(sketch_id, regions)
            .unwrap(),
    )
}

fn group_of(region: Vec<DesignProfileCurveLoop>) -> DesignProfileRegionGroup {
    DesignProfileRegionGroup {
        region,
        further: vec![],
    }
}

#[test]
fn first_whole_loop_region_that_its_further_regions_compose_adds_no_region() {
    // The first region is circle 0 minus circle 2; circle 1 lies between them.
    let union = DesignProfileRegionGroup {
        region: stored_region(11, &[13]),
        further: vec![stored_region(11, &[12]), stored_region(12, &[13])],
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
    // A later member that selects the union region on its own adds no region
    // beyond the further regions that cover it.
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
    // Circle 0 minus circle 1 covers only part of circle 0 minus circle 2.
    let partial = DesignProfileRegionGroup {
        region: stored_region(11, &[13]),
        further: vec![stored_region(11, &[12])],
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
