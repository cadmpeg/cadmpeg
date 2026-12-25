// SPDX-License-Identifier: Apache-2.0
//! Stored parts that close beside the regions of a certified cap.

use super::super::super::cap_regions::compact::tests::prism_over;
use super::super::super::{EntitySelectionPathResolution, ScopedExtrudeProfileResolution};
use super::stale::{group, selection};
use super::{xy_sketch, TOLERANCE};
use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::tests::placement;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::{SketchEntity, SketchGeometry};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::distance;
use crate::test_support::stream_sketch_curve;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileRegionGroup,
};
use cadmpeg_ir::math::{Point2, Vector3};

type Ring = &'static [(u64, [u32; 3])];

const BOTTOM: u64 = 1;
const RIGHT: u64 = 2;
const TOP: u64 = 3;
const LEFT: u64 = 4;
const FIRST: u64 = 5;
const SECOND: u64 = 6;
const SPUR: u64 = 7;

const CURVES: [(u64, [f64; 4]); 7] = [
    (BOTTOM, [0.0, 0.0, 3.0, 0.0]),
    (RIGHT, [3.0, 0.0, 3.0, 1.0]),
    (TOP, [3.0, 1.0, 0.0, 1.0]),
    (LEFT, [0.0, 1.0, 0.0, 0.0]),
    (FIRST, [1.0, 0.0, 1.0, 1.0]),
    (SECOND, [2.0, 0.0, 2.0, 1.0]),
    (SPUR, [0.5, -0.5, 0.5, 0.5]),
];

const OUTLINE: Ring = &[
    (BOTTOM, [0, 1, 1]),
    (RIGHT, [0, 1, 1]),
    (TOP, [0, 1, 1]),
    (LEFT, [0, 1, 1]),
];
const LEFT_PART_WITH_SPUR: Ring = &[
    (BOTTOM, [0, 1, 3]),
    (SPUR, [0, 2, 2]),
    (BOTTOM, [0, 2, 3]),
    (FIRST, [0, 1, 1]),
    (TOP, [0, 2, 2]),
    (LEFT, [0, 1, 1]),
];
const MIDDLE_PART: Ring = &[
    (BOTTOM, [0, 2, 3]),
    (SECOND, [0, 1, 1]),
    (TOP, [0, 2, 3]),
    (FIRST, [1, 1, 1]),
];
const RIGHT_PART: Ring = &[
    (BOTTOM, [0, 2, 2]),
    (RIGHT, [0, 1, 1]),
    (TOP, [0, 1, 2]),
    (SECOND, [1, 1, 1]),
];

fn prisms(columns: &[(f64, f64)]) -> AsmHistoricalTopology {
    let mut all = AsmHistoricalTopology::default();
    for (index, &(from, width)) in (0_i64..).zip(columns) {
        let shift = index * 10_000;
        let offset = Vector3::new(from, 0.0, 0.0);
        let mut one = prism_over(width);
        for id in &mut one.faces {
            *id += shift;
        }
        for id in &mut one.surfaces {
            *id += shift;
        }
        for row in one.face_surfaces.iter_mut().chain(&mut one.vertex_points) {
            row.entity += shift;
            row.carrier += shift;
        }
        for row in &mut one.point_positions {
            row.point += shift;
            row.position = row.position.translated(offset, 1.0);
        }
        for row in &mut one.surface_planes {
            row.surface += shift;
            row.origin = row.origin.translated(offset, 1.0);
        }
        for row in one.face_loops.iter_mut().chain(&mut one.loop_coedges) {
            row.owner_ref += shift;
            for id in &mut row.member_refs {
                *id += shift;
            }
        }
        for row in &mut one.coedge_topology {
            row.coedge += shift;
            row.owner_loop += shift;
            row.edge += shift;
        }
        for row in &mut one.edge_vertices {
            row.edge += shift;
            row.start_vertex += shift;
            row.end_vertex += shift;
        }
        for row in &mut one.edge_curves {
            row.entity += shift;
            row.carrier = row.carrier.map(|carrier| carrier + shift);
        }
        for row in &mut one.curve_axes {
            row.curve += shift;
            row.origin = row.origin.translated(offset, 1.0);
        }
        all.faces.extend(one.faces);
        all.surfaces.extend(one.surfaces);
        all.face_surfaces.extend(one.face_surfaces);
        all.vertex_points.extend(one.vertex_points);
        all.point_positions.extend(one.point_positions);
        all.surface_planes.extend(one.surface_planes);
        all.face_loops.extend(one.face_loops);
        all.loop_coedges.extend(one.loop_coedges);
        all.coedge_topology.extend(one.coedge_topology);
        all.edge_vertices.extend(one.edge_vertices);
        all.edge_curves.extend(one.edge_curves);
        all.curve_axes.extend(one.curve_axes);
    }
    all
}

fn region_groups(rings: &[Ring]) -> Vec<DesignProfileRegionGroup> {
    let mut cursor = 576;
    rings
        .iter()
        .map(|ring| {
            cursor += 8;
            let entries = ring
                .iter()
                .map(|&(primary_id, entry_fields)| {
                    let primary_id_offset = cursor + 4;
                    cursor += 40;
                    DesignProfileCurveEntry {
                        primary_id,
                        secondary_id: 0,
                        primary_id_offset,
                        entry_fields,
                        assumed_kind: None,
                    }
                })
                .collect();
            cursor += 5;
            DesignProfileRegionGroup {
                region: vec![DesignProfileCurveLoop {
                    outer: true,
                    entries,
                }],
                further: Vec::new(),
            }
        })
        .collect()
}

fn select(
    curves: &[u64],
    stored: &[Ring],
    columns: &[(f64, f64)],
) -> (Vec<Vec<u64>>, Vec<F3dLossCode>) {
    let placements = [placement()];
    let mut sketch = xy_sketch();
    sketch.id = crate::record_ids::neutral_sketch_id(&placements[0]);
    let held = CURVES
        .into_iter()
        .filter(|(id, _)| curves.contains(id))
        .collect::<Vec<_>>();
    let identities = held
        .iter()
        .map(|&(id, _)| stream_sketch_curve(u32::try_from(id).unwrap(), id, 0))
        .collect::<Vec<_>>();
    let entities = held
        .iter()
        .map(|&(id, [x0, y0, x1, y1])| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch.id, id, 0),
                sketch.id.clone(),
                SketchGeometry::line(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let mut group = group();
    group
        .try_set_members(vec![cadmpeg_f3d_native::records::identity::Located {
            value: 10,
            offset: 0,
        }])
        .unwrap();
    let mut selection = selection();
    selection.groups = region_groups(stored);
    selection.identity_end_offset = selection.lists_end().unwrap();
    let mut after = crate::test_support::history::linked_state(2, None);
    after.1 = Some(prisms(columns));
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![after, crate::test_support::history::linked_state(1, None)],
    );
    let sketches = [sketch];
    let selections = [selection];
    let (profile, losses) = crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        super::super::resolve(
            &group,
            &EntitySelectionPathResolution {
                operands: &[],
                profile_curves: &selections,
                placements: &placements,
                curve_identities: &identities,
                sketches: &sketches,
                sketch_entities: &entities,
                spatial_sketches: &[],
                spatial_sketch_entities: &[],
            },
            ScopedExtrudeProfileResolution {
                entities: &entities,
                spatial_entities: &[],
                histories: std::slice::from_ref(&history),
                linear_tolerance: TOLERANCE,
                angular_tolerance: TOLERANCE,
                profile_work: &work,
                ctx,
            },
            (2, 1),
            &ExtrudeTravel {
                operation: DesignExtrudeOperation::Join,
                reversed: Some(false),
                start: TravelStart::ProfilePlane,
                sides: TravelSides::One(distance(2.0)),
            },
        )
    })
    .unwrap()
    .expect("certified regions");
    let PlanarProfileRef::SketchRegions { regions, .. } = profile else {
        panic!("sketch regions: {profile:?}");
    };
    let mut outlines = regions
        .iter()
        .map(|region| {
            let SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } = region
            else {
                panic!("trimmed region: {region:?}");
            };
            assert!(hole_boundaries.is_empty());
            let mut outline = outer_boundary
                .iter()
                .map(|use_| {
                    held.iter()
                        .map(|(id, _)| *id)
                        .find(|id| neutral_sketch_curve_id(&sketches[0].id, *id, 0) == use_.entity)
                        .unwrap()
                })
                .collect::<Vec<_>>();
            outline.sort_unstable();
            outline.dedup();
            outline
        })
        .collect::<Vec<_>>();
    outlines.sort_unstable();
    (outlines, losses)
}

const EVERY_CURVE: [u64; 7] = [BOTTOM, RIGHT, TOP, LEFT, FIRST, SECOND, SPUR];
const NO_SPUR: [u64; 6] = [BOTTOM, RIGHT, TOP, LEFT, FIRST, SECOND];
const OUTER_COLUMNS: [(f64, f64); 2] = [(0.0, 1.0), (2.0, 1.0)];

#[test]
fn a_closed_part_that_the_cap_does_not_show_stays_in_the_profile() {
    let (outlines, losses) = select(
        &EVERY_CURVE,
        &[LEFT_PART_WITH_SPUR, MIDDLE_PART, RIGHT_PART],
        &OUTER_COLUMNS,
    );
    assert_eq!(
        outlines,
        [
            vec![BOTTOM, RIGHT, TOP, SECOND],
            vec![BOTTOM, TOP, LEFT, FIRST],
            vec![BOTTOM, TOP, FIRST, SECOND],
        ]
    );
    assert_eq!(
        losses,
        [
            F3dLossCode::FeatureProfilePartialEntryAssumed,
            F3dLossCode::FeatureProfileTransitionRegionAssumed,
        ]
    );
}

#[test]
fn a_closed_part_that_the_cap_shows_in_pieces_replaces_them() {
    let (outlines, losses) = select(&NO_SPUR, &[OUTLINE], &OUTER_COLUMNS);
    assert_eq!(outlines, [vec![BOTTOM, RIGHT, TOP, LEFT]]);
    assert_eq!(losses, [F3dLossCode::FeatureProfileTransitionRegionAssumed]);
}

#[test]
fn a_cap_that_covers_each_closed_part_states_the_profile_alone() {
    let (outlines, losses) = select(&NO_SPUR, &[OUTLINE], &[(0.0, 3.0)]);
    assert_eq!(outlines.len(), 3);
    assert!(losses.is_empty(), "{losses:?}");
}
