// SPDX-License-Identifier: Apache-2.0
//! Stored parts that close beside the regions of a certified cap.

use super::super::super::cap_regions::compact::tests::prism_over;
use super::super::super::own_rings::closed_regions;
use super::super::super::{EntitySelectionPathResolution, ScopedExtrudeProfileResolution};
use super::super::with_closed_parts;
use super::stale::{group, selection};
use super::{xy_sketch, TOLERANCE};
use crate::design::extrude_travel::{ExtrudeTravel, TravelSides, TravelStart};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::tests::placement;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::scope_members::Operands;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::distance;
use crate::test_support::history::{history, linked_state};
use crate::test_support::stream_sketch_curve;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
    DesignProfileRegionGroup,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::Length;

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

fn region_groups(regions: &[&[Ring]]) -> Vec<DesignProfileRegionGroup> {
    let mut cursor = 576;
    regions
        .iter()
        .map(|rings| {
            cursor += 4;
            let region = rings
                .iter()
                .enumerate()
                .map(|(position, ring)| {
                    cursor += 4;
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
                    cursor += 1;
                    DesignProfileCurveLoop {
                        outer: position == 0,
                        entries,
                    }
                })
                .collect();
            cursor += 4;
            DesignProfileRegionGroup {
                region,
                ..DesignProfileRegionGroup::default()
            }
        })
        .collect()
}

struct Picked {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
    identities: Vec<SketchCurveIdentity>,
    selection: DesignProfileCurveSelection,
}

impl Picked {
    fn new(shapes: Vec<(u64, SketchGeometry)>, stored: &[&[Ring]]) -> Self {
        let mut sketch = xy_sketch();
        sketch.id = crate::record_ids::neutral_sketch_id(&placement());
        let identities = shapes
            .iter()
            .map(|&(id, _)| stream_sketch_curve(u32::try_from(id).unwrap(), id, 0))
            .collect();
        let entities = shapes
            .into_iter()
            .map(|(id, geometry)| {
                SketchEntity::new(
                    neutral_sketch_curve_id(&sketch.id, id, 0),
                    sketch.id.clone(),
                    geometry,
                )
            })
            .collect();
        let mut selection = selection();
        selection.groups = region_groups(stored);
        selection.identity_end_offset = selection.lists_end().unwrap();
        Self {
            sketch,
            entities,
            identities,
            selection,
        }
    }

    fn read<T>(
        &self,
        histories: &[AsmHistory],
        read: impl FnOnce(
            &DesignConstructionOperandGroup,
            &EntitySelectionPathResolution<'_>,
            ScopedExtrudeProfileResolution<'_>,
        ) -> Result<T, CodecError>,
    ) -> T {
        let mut group = group();
        group
            .try_set_members(vec![Located {
                value: 10,
                offset: 0,
            }])
            .unwrap();
        crate::test_support::with_decode_context(|ctx| {
            let work = ProfileGeometryWork::new();
            read(
                &group,
                &EntitySelectionPathResolution {
                    operands: Operands::held(&[]),
                    profile_curves: std::slice::from_ref(&self.selection),
                    placements: &[placement()],
                    curve_identities: &self.identities,
                    sketches: std::slice::from_ref(&self.sketch),
                    sketch_entities: &self.entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                ScopedExtrudeProfileResolution {
                    entities: &self.entities,
                    spatial_entities: &[],
                    histories,
                    linear_tolerance: TOLERANCE,
                    angular_tolerance: TOLERANCE,
                    profile_work: &work,
                    ctx,
                },
            )
        })
        .unwrap()
    }
}

fn line([x0, y0, x1, y1]: [f64; 4]) -> SketchGeometry {
    SketchGeometry::line(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap()
}

fn circle(center: f64, radius: f64) -> SketchGeometry {
    SketchGeometry::circle(Point2::new(center, 0.0), Length::new(radius).unwrap()).unwrap()
}

fn arch(center: f64) -> SketchGeometry {
    let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point2::new(center + 2.0, 0.0),
            Point2::new(center, 4.0),
            Point2::new(center - 2.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    SketchGeometry::Curve(PlanarCurve::Nurbs(curve))
}

fn select(
    curves: &[u64],
    stored: &[Ring],
    columns: &[(f64, f64)],
    operation: DesignExtrudeOperation,
) -> (Vec<Vec<u64>>, Vec<F3dLossCode>) {
    let shapes = CURVES
        .into_iter()
        .filter(|(id, _)| curves.contains(id))
        .map(|(id, ends)| (id, line(ends)))
        .collect();
    let stored = stored.iter().map(std::slice::from_ref).collect::<Vec<_>>();
    let picked = Picked::new(shapes, &stored);
    let mut after = linked_state(2, None);
    after.1 = Some(prisms(columns));
    let history = history(
        "history".into(),
        0,
        None,
        false,
        vec![after, linked_state(1, None)],
    );
    let (profile, losses) = picked
        .read(std::slice::from_ref(&history), |group, path, scoped| {
            super::super::resolve(
                group,
                path,
                scoped,
                (2, 1),
                &ExtrudeTravel {
                    operation,
                    reversed: Some(false),
                    start: TravelStart::ProfilePlane,
                    sides: TravelSides::One(distance(2.0)),
                },
            )
        })
        .expect("certified regions");
    let mut outlines = regions_of(&profile)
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
                    curves
                        .iter()
                        .copied()
                        .find(|id| {
                            neutral_sketch_curve_id(&picked.sketch.id, *id, 0) == use_.entity
                        })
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

fn regions_of(profile: &PlanarProfileRef) -> &[SketchProfileRegion] {
    let PlanarProfileRef::SketchRegions { regions, .. } = profile else {
        panic!("sketch regions: {profile:?}");
    };
    regions.as_slice()
}

fn join(
    shapes: &[(u64, SketchGeometry)],
    certified: &[&[Ring]],
    stored: &[&[Ring]],
    operation: DesignExtrudeOperation,
) -> (usize, bool) {
    let shown = Picked::new(shapes.to_vec(), certified);
    let regions = shown.read(&[], |group, path, scoped| {
        closed_regions(group, path, &shown.sketch, scoped)
    });
    assert_eq!(regions.len(), certified.len());
    let certified = PlanarProfileRef::sketch_regions(shown.sketch.id.clone(), regions).unwrap();
    let picked = Picked::new(shapes.to_vec(), stored);
    let (profile, assumed) = picked.read(&[], |group, path, scoped| {
        with_closed_parts(certified, operation, group, path, &picked.sketch, scoped)
    });
    (regions_of(&profile).len(), assumed)
}

const EVERY_CURVE: [u64; 7] = [BOTTOM, RIGHT, TOP, LEFT, FIRST, SECOND, SPUR];
const NO_SPUR: [u64; 6] = [BOTTOM, RIGHT, TOP, LEFT, FIRST, SECOND];
const OUTER_COLUMNS: [(f64, f64); 2] = [(0.0, 1.0), (2.0, 1.0)];
const COLUMN_PARTS: [Ring; 3] = [LEFT_PART_WITH_SPUR, MIDDLE_PART, RIGHT_PART];

#[test]
fn a_closed_part_beside_the_certified_regions_stays_in_the_profile() {
    let (outlines, losses) = select(
        &EVERY_CURVE,
        &COLUMN_PARTS,
        &OUTER_COLUMNS,
        DesignExtrudeOperation::Join,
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
fn a_new_body_keeps_the_certified_regions_alone() {
    let (outlines, losses) = select(
        &EVERY_CURVE,
        &COLUMN_PARTS,
        &OUTER_COLUMNS,
        DesignExtrudeOperation::NewBody,
    );
    assert_eq!(
        outlines,
        [
            vec![BOTTOM, RIGHT, TOP, SECOND],
            vec![BOTTOM, TOP, LEFT, FIRST],
        ]
    );
    assert_eq!(losses, [F3dLossCode::FeatureProfilePartialEntryAssumed]);
}

#[test]
fn certified_regions_that_cover_a_part_in_places_stay_with_a_loss() {
    let (outlines, losses) = select(
        &NO_SPUR,
        &[OUTLINE],
        &OUTER_COLUMNS,
        DesignExtrudeOperation::Join,
    );
    assert_eq!(
        outlines,
        [
            vec![BOTTOM, RIGHT, TOP, SECOND],
            vec![BOTTOM, TOP, LEFT, FIRST],
        ]
    );
    assert_eq!(losses, [F3dLossCode::FeatureProfileTransitionRegionAssumed]);
}

#[test]
fn a_cap_that_covers_each_closed_part_states_the_profile_alone() {
    let (outlines, losses) = select(
        &NO_SPUR,
        &[OUTLINE],
        &[(0.0, 3.0)],
        DesignExtrudeOperation::Join,
    );
    assert_eq!(outlines.len(), 3);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_disk_inside_a_certified_ring_with_a_slit_is_added() {
    let shapes = [
        (1, circle(0.0, 4.0)),
        (2, circle(0.0, 2.0)),
        (3, line([0.0, -6.0, 0.0, 1.0])),
    ];
    let ring_with_slit: Ring = &[(1, [0, 1, 1]), (2, [1, 1, 1]), (3, [0, 2, 3])];
    assert_eq!(
        join(
            &shapes,
            &[&[&[(1, [0, 1, 1])], &[(2, [1, 1, 1])]]],
            &[&[&[(2, [0, 1, 1])]], &[ring_with_slit]],
            DesignExtrudeOperation::Cut,
        ),
        (2, true)
    );
}

const WHOLE_DISK: Ring = &[(1, [0, 1, 1])];
const DISK_OUTSIDE_THE_OTHER: Ring = &[(1, [0, 2, 2]), (2, [1, 2, 2])];
const COMMON_LENS: Ring = &[(1, [0, 1, 2]), (2, [0, 2, 2])];

#[test]
fn a_part_that_a_moved_circle_crosses_is_not_added() {
    let shapes = [(1, circle(0.0, 2.0)), (2, circle(2.0, 1.0))];
    for (operation, assumed) in [
        (DesignExtrudeOperation::Cut, true),
        (DesignExtrudeOperation::NewBody, false),
    ] {
        assert_eq!(
            join(
                &shapes,
                &[&[DISK_OUTSIDE_THE_OTHER]],
                &[&[WHOLE_DISK]],
                operation
            ),
            (1, assumed)
        );
    }
}

#[test]
fn a_part_inside_an_added_part_is_not_added_again() {
    let shapes = [
        (1, circle(0.0, 2.0)),
        (2, circle(2.0, 1.0)),
        (3, circle(10.0, 1.0)),
    ];
    assert_eq!(
        join(
            &shapes,
            &[&[&[(3, [0, 1, 1])]]],
            &[&[WHOLE_DISK], &[COMMON_LENS]],
            DesignExtrudeOperation::Cut,
        ),
        (2, true)
    );
}

#[test]
fn a_part_with_a_coincident_side_of_equal_area_is_shown() {
    let mut shapes = CURVES
        .into_iter()
        .filter(|(id, _)| [BOTTOM, RIGHT, TOP, LEFT].contains(id))
        .map(|(id, ends)| (id, line(ends)))
        .collect::<Vec<_>>();
    shapes.push((8, line([3.0, 0.0, 3.0, 1.0])));
    let other_side: Ring = &[
        (BOTTOM, [0, 1, 1]),
        (8, [0, 1, 1]),
        (TOP, [0, 1, 1]),
        (LEFT, [0, 1, 1]),
    ];
    assert_eq!(
        join(
            &shapes,
            &[&[OUTLINE]],
            &[&[other_side]],
            DesignExtrudeOperation::Cut,
        ),
        (1, false)
    );
}

const FIRST_ARCH: Ring = &[(1, [0, 1, 1]), (2, [0, 1, 1])];
const OTHER_ARCH: Ring = &[(3, [0, 1, 1]), (4, [0, 1, 1])];

#[test]
fn equal_nurbs_parts_in_another_order_are_shown() {
    let shapes = [
        (1, arch(0.0)),
        (2, line([-2.0, 0.0, 2.0, 0.0])),
        (3, arch(10.0)),
        (4, line([8.0, 0.0, 12.0, 0.0])),
    ];
    assert_eq!(
        join(
            &shapes,
            &[&[OTHER_ARCH], &[FIRST_ARCH]],
            &[&[FIRST_ARCH], &[OTHER_ARCH]],
            DesignExtrudeOperation::Cut,
        ),
        (2, false)
    );
}

#[test]
fn a_nurbs_part_around_a_smaller_certified_region_leaves_it_with_a_loss() {
    let shapes = [
        (1, arch(0.0)),
        (2, line([-2.0, -0.5, 2.0, -0.5])),
        (3, line([-2.0, 0.0, -2.0, -0.5])),
        (4, line([2.0, -0.5, 2.0, 0.0])),
        (5, circle(0.0, 0.25)),
    ];
    let around: Ring = &[
        (1, [0, 1, 1]),
        (3, [0, 1, 1]),
        (2, [0, 1, 1]),
        (4, [0, 1, 1]),
    ];
    assert_eq!(
        join(
            &shapes,
            &[&[&[(5, [0, 1, 1])]]],
            &[&[around]],
            DesignExtrudeOperation::Cut,
        ),
        (1, true)
    );
}
