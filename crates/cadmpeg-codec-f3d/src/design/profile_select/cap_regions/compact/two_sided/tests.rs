// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::sketches::{SketchEntity, SketchGeometry};
use crate::test_support::extrusion::distance;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmEntityVersion, AsmHistoricalTopology};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const TOLERANCE: f64 = 1.0e-6;

fn extent(first: f64, second: f64) -> TravelSides {
    TravelSides::Two(distance(first), distance(second))
}

fn prism(low: f64, high: f64) -> AsmHistoricalTopology {
    let mut topology = super::super::tests::prism_over(2.0);
    let position = |point: &mut Point3| point.z = low + point.z * (high - low) / 2.0;
    for row in &mut topology.point_positions {
        position(&mut row.position);
    }
    for row in &mut topology.surface_planes {
        position(&mut row.origin);
    }
    for row in &mut topology.curve_axes {
        position(&mut row.origin);
        row.direction.z *= (high - low) / 2.0;
    }
    topology
}

fn select(
    before: AsmHistoricalTopology,
    after: AsmHistoricalTopology,
    extent: &TravelSides,
    direction: bool,
) -> Option<PlanarProfileRef> {
    select_with_ambiguity(before, after, extent, direction, false)
}

fn select_with_ambiguity(
    before: AsmHistoricalTopology,
    after: AsmHistoricalTopology,
    extent: &TravelSides,
    direction: bool,
    ambiguous: bool,
) -> Option<PlanarProfileRef> {
    let travel = ExtrudeTravel {
        operation: DesignExtrudeOperation::Join,
        reversed: Some(direction),
        start: TravelStart::ProfilePlane,
        sides: extent.clone(),
    };
    select_along(before, after, &travel, ambiguous)
}

fn select_along(
    before: AsmHistoricalTopology,
    after: AsmHistoricalTopology,
    travel: &ExtrudeTravel,
    ambiguous: bool,
) -> Option<PlanarProfileRef> {
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:sketch#two-sided").unwrap(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
    };
    let entities: Vec<_> = [
        ((0.0, 0.0), (2.0, 0.0)),
        ((2.0, 0.0), (2.0, 1.0)),
        ((2.0, 1.0), (0.0, 1.0)),
        ((0.0, 1.0), (0.0, 0.0)),
        ((1.0, 0.0), (1.0, 1.0)),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (start, end))| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:curve#{index}")).unwrap(),
            sketch.id.clone(),
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        )
    })
    .collect();
    let states: Vec<_> = [(2, after), (1, before)]
        .into_iter()
        .map(|(state_id, topology): (i64, AsmHistoricalTopology)| {
            let versions = topology
                .faces
                .iter()
                .map(|face| AsmEntityVersion {
                    entity_ref: *face,
                    record_ref: state_id * 100 + face,
                })
                .collect();
            (
                AsmDeltaState {
                    id: format!("synthetic:test:state#{state_id}"),
                    parent: "synthetic:test:history#two-sided".into(),
                    byte_offset: 0,
                    state_id,
                    version_flag: 1,
                    state_flag: 0,
                    previous_ref: None,
                    next_ref: None,
                    node_index: state_id,
                    partner_ref: None,
                    owner_ref: 0,
                    bulletin_boards: Vec::new(),
                    records: Vec::new(),
                    transition: None,
                },
                Some(topology),
                versions,
            )
        })
        .collect();
    let alternate = ambiguous.then(|| {
        let mut alternate = states.clone();
        for (state, _, _) in &mut alternate {
            state.parent = "synthetic:test:history#two-sided-other".into();
            state.id = format!("synthetic:test:other-state#{}", state.state_id);
        }
        crate::test_support::history::history(
            "synthetic:test:history#two-sided-other".into(),
            0,
            None,
            false,
            alternate,
        )
    });
    let history = crate::test_support::history::history(
        "synthetic:test:history#two-sided".into(),
        0,
        None,
        false,
        states,
    );
    let mut histories = vec![history];
    if let Some(alternate) = alternate {
        histories.push(alternate);
    }
    crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let result = super::super::added_candidate(
            &sketch,
            ScopedExtrudeProfileResolution {
                entities: &entities,
                spatial_entities: &[],
                histories: &histories,
                linear_tolerance: TOLERANCE,
                angular_tolerance: TOLERANCE,
                profile_work: &work,
                ctx,
            },
            (2, 1),
            travel,
        );
        assert_eq!(work.assumed(), ProfileNotes::NONE);
        result
    })
    .unwrap()
}

#[test]
fn both_end_caps_certify_the_same_atomic_regions() {
    let normal = false;
    let empty = AsmHistoricalTopology::default;
    let selected = select(empty(), prism(-2.0, 3.0), &extent(3.0, 2.0), normal).unwrap();
    let PlanarProfileRef::SketchRegions { regions, .. } = selected else {
        panic!("two directed atomic regions");
    };
    assert_eq!(regions.len(), 2);
    assert!(select(empty(), prism(-2.0, 3.0), &extent(3.0, 1.0), normal).is_none());
    assert!(select(empty(), prism(-2.0, 3.0), &extent(2.0, 2.0), normal).is_none());
    assert!(select(empty(), prism(0.0, 3.0), &extent(3.0, 2.0), normal).is_none());
    assert!(select(empty(), prism(-3.0, 2.0), &extent(3.0, 2.0), true).is_some());
    let mut unmatched = prism(-2.0, 3.0);
    unmatched.surface_planes[0].origin.z = -1.0;
    assert!(select(empty(), unmatched, &extent(3.0, 2.0), normal).is_none());
}

#[test]
fn a_join_checks_updated_caps_and_laterals_on_both_sides() {
    let normal = false;
    let before = || prism(-1.0, 1.0);
    assert!(select(before(), prism(-2.0, 3.0), &extent(3.0, 2.0), normal).is_some());
    let mut unsupported = prism(-2.0, 3.0);
    unsupported.surface_planes[2].origin.y = 0.5;
    assert!(select(before(), unsupported, &extent(3.0, 2.0), normal).is_none());
    let mut unsupported_before = before();
    unsupported_before.surface_planes[2].origin.y = 0.5;
    assert!(select(
        unsupported_before,
        prism(-2.0, 3.0),
        &extent(3.0, 2.0),
        normal
    )
    .is_none());
}

#[test]
fn incomplete_and_non_unique_transitions_retain_the_native_selection() {
    let normal = false;
    let empty = AsmHistoricalTopology::default;
    assert!(
        select_with_ambiguity(empty(), prism(-2.0, 3.0), &extent(3.0, 2.0), normal, true).is_none()
    );
    let mut incomplete = prism(-2.0, 3.0);
    incomplete.face_loops.retain(|row| row.owner_ref != 0);
    assert!(select(empty(), incomplete, &extent(3.0, 2.0), normal).is_none());
    assert!(select(
        prism(-2.0, 3.0),
        prism(-2.0, 3.0),
        &extent(3.0, 2.0),
        normal
    )
    .is_none());
    let mut outside = prism(-1.0, 1.0);
    for row in &mut outside.point_positions {
        row.position.x *= 1.5;
    }
    for row in &mut outside.surface_planes {
        row.origin.x *= 1.5;
    }
    for row in &mut outside.curve_axes {
        row.origin.x *= 1.5;
        row.direction.x *= 1.5;
    }
    assert!(select(outside, prism(-2.0, 3.0), &extent(3.0, 2.0), normal).is_none());
}
