// SPDX-License-Identifier: Apache-2.0
//! Stored profiles that name curves which their Sketch does not hold.

use super::*;
use crate::design::decode::operands::tracked_curves::TrackedCurve;
use crate::design::extrusions::AbsentProfileCurves;
use crate::design::profile_select::tests::after_state_picks::rectangle_cap;
use crate::design::profile_select::{
    bind_extrude_profile_selections, ExtrudeBindInputs, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history_records::AsmHistoricalTopology;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
/// The curves that the Sketch lost.
const DIVIDER: u64 = 115;
const SECOND: u64 = 118;
/// The secondary identity of a second curve with the primary identity of
/// `LEFT`.
const TWIN: u64 = 91;

type Segment = (u64, (f64, f64), (f64, f64));
/// A stored curve: its identity, its traversal flag, its piece and the number
/// of its pieces.
type Stored = (u64, bool, [u32; 2]);

/// One curve has a secondary identity. The profile that a selection group
/// resolves can then replace an unresolved region selection.
fn secondary(primary: u64) -> u64 {
    if primary == LEFT {
        90
    } else {
        0
    }
}

/// A rectangle of 20 by 10, counterclockwise.
const RECTANGLE: [Segment; 4] = [
    (BOTTOM, (0.0, 0.0), (20.0, 0.0)),
    (RIGHT, (20.0, 0.0), (20.0, 10.0)),
    (TOP, (20.0, 10.0), (0.0, 10.0)),
    (LEFT, (0.0, 10.0), (0.0, 0.0)),
];

/// The part left of the lost divider, with the pieces that it made.
const LEFT_PART: [Stored; 4] = [
    (BOTTOM, false, [1, 2]),
    (TOP, false, [2, 2]),
    (DIVIDER, false, [1, 1]),
    (LEFT, false, [1, 1]),
];
const LEFT_REGION: [(bool, &[Stored]); 1] = [(true, &LEFT_PART)];

fn track(primary_id: u64, first: u64, second: u64) -> TrackedCurve {
    TrackedCurve {
        primary_id,
        secondary_id: secondary(primary_id),
        ends: [vec![first], vec![second]],
    }
}

/// What the table of the Extrude tracks after the divider was deleted.
fn grown() -> Vec<TrackedCurve> {
    vec![
        track(DIVIDER, BOTTOM, TOP),
        track(TOP, DIVIDER, LEFT),
        track(LEFT, TOP, BOTTOM),
        track(BOTTOM, LEFT, DIVIDER),
        track(RIGHT, BOTTOM, TOP),
    ]
}

/// How the scope stores its profile.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// A nested region selection of the sketch-profile operand.
    Nested,
    /// A profile curve selection of the profile group.
    CurveSelection,
    /// The same selection of an Extrude whose profile is the whole Sketch.
    WholeSketch,
}

struct Case<'a> {
    form: Form,
    segments: &'a [Segment],
    /// The loops of one region, each with whether it is the exterior loop.
    loops: &'a [(bool, &'a [Stored])],
    /// The curves of the exterior loop of a second region.
    second: &'a [Stored],
    /// Whether the region has itself as its one further region.
    further: bool,
    /// The curves of the exterior loop of each further region.
    parts: &'a [&'a [Stored]],
    tracked: Vec<TrackedCurve>,
    /// The curves of the one Sketch loop. Empty when no loop is found.
    profile: &'a [u64],
    /// The curves that are construction geometry.
    construction: &'a [u64],
    /// The ends along the X axis of a cap, 3 high, of the state after the
    /// Extrude. The state before the Extrude is absent.
    cap: Option<(f64, f64)>,
    /// Whether the scope has a selection group whose members name no curve.
    group: bool,
    /// Whether another curve of the Sketch has the primary identity of `LEFT`.
    twin: bool,
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            form: Form::Nested,
            segments: &RECTANGLE,
            loops: &LEFT_REGION,
            second: &[],
            further: false,
            parts: &[],
            tracked: grown(),
            profile: &[BOTTOM, RIGHT, TOP, LEFT],
            construction: &[],
            cap: None,
            group: false,
            twin: false,
        }
    }
}

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    sketch: SketchId,
}

impl Bound {
    /// The curves around the one selected region, each with its direction.
    fn outline(&self) -> Vec<(SketchEntityId, bool)> {
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &self.profile
        else {
            panic!("no regions: {:?}", self.losses);
        };
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("not one trimmed region");
        };
        assert!(hole_boundaries.is_empty());
        let mut outline = outer_boundary
            .iter()
            .map(|use_| (use_.entity.clone(), use_.reversed))
            .collect::<Vec<_>>();
        outline.sort();
        outline
    }

    fn curves(&self, expected: &[(u64, bool)]) -> Vec<(SketchEntityId, bool)> {
        let mut curves = expected
            .iter()
            .map(|(id, reversed)| {
                (
                    neutral_sketch_curve_id(&self.sketch, *id, secondary(*id)),
                    *reversed,
                )
            })
            .collect::<Vec<_>>();
        curves.sort();
        curves
    }

    fn codes(&self) -> Vec<bool> {
        self.losses
            .iter()
            .map(|loss| {
                let stale = loss.code == F3dLossCode::FeatureProfileRegionIdentitiesStale.kind();
                assert!(
                    stale || loss.code == F3dLossCode::FeatureProfileRegionUnresolved.kind(),
                    "{loss:?}"
                );
                stale
            })
            .collect()
    }

    fn assert_settled(&self) {
        assert!(self.losses.is_empty(), "{:?}", self.losses);
        assert!(!self.inferred);
    }

    /// One loss names the tracked and the lost curves.
    fn assert_assumed(&self, tracked: &str, lost: &str) {
        assert_eq!(self.codes(), [true]);
        assert!(self.inferred);
        let message = &self.losses[0].message;
        assert!(message.contains(tracked), "{message}");
        assert!(message.contains(lost), "{message}");
    }

    /// The profile is the outline of its picked parts. A second loss names the
    /// curve `lost`.
    fn assert_outline(&self, lost: Option<&str>) {
        assert_eq!(self.outline(), self.curves(&WHOLE));
        assert!(self.inferred);
        let codes = self
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        let mut expected = vec![F3dLossCode::FeatureProfilePartsOutlineAssumed.kind()];
        if let Some(lost) = lost {
            expected.push(F3dLossCode::FeatureProfileRegionIdentitiesStale.kind());
            let message = &self.losses.last().unwrap().message;
            assert!(message.contains(lost), "{message}");
        }
        assert_eq!(codes, expected, "{:?}", self.losses);
    }

    /// The region of the one loop of the Sketch.
    fn assert_whole_loop(&self) {
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &self.profile
        else {
            panic!("the loop of the Sketch: {:?}", self.losses);
        };
        assert_eq!(
            regions.as_slice(),
            [SketchProfileRegion::loops(0, Vec::new()).unwrap()]
        );
    }

    fn assert_native(&self) {
        assert!(
            matches!(
                &self.profile,
                ProfileRef::Planar(
                    PlanarProfileRef::SketchSelection { .. } | PlanarProfileRef::Native(_)
                )
            ),
            "a native profile"
        );
        assert!(!self.inferred);
    }
}

fn bind(case: Case<'_>) -> Bound {
    bind_with_work(&ProfileGeometryWork::new(), case)
}

/// [`bind`] with the work tracker of the design.
fn bind_with_work(work: &ProfileGeometryWork, case: Case<'_>) -> Bound {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let mut curves = (31..)
        .zip(case.segments)
        .map(|(record, (id, ..))| stream_sketch_curve(record, *id, secondary(*id)))
        .collect::<Vec<_>>();
    let mut entities = case
        .segments
        .iter()
        .map(|(id, start, end)| {
            let mut entity = SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
                sketch_id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            );
            entity.construction = case.construction.contains(id);
            entity
        })
        .collect::<Vec<_>>();
    if case.twin {
        curves.push(stream_sketch_curve(60, LEFT, TWIN));
        entities.push(SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, LEFT, TWIN),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(100.0, 0.0), Point2::new(110.0, 0.0)).unwrap(),
        ));
    }
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Some(case.profile)
            .filter(|profile| !profile.is_empty())
            .map(|profile| {
                profile
                    .iter()
                    .map(|id| SketchEntityUse {
                        entity: neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
                        reversed: false,
                    })
                    .collect()
            })
            .into_iter()
            .collect(),
    }];
    let region_loop = |region: u32, outer: bool, entries: &[Stored]| {
        let members = entries
                .iter()
                .map(|(id, reversed, [piece, pieces])| {
                    json!({
                        "kind": 3, "kind_offset": 0, "curve_primary_id": id,
                        "curve_primary_id_offset": 4,
                        "incidence_words": [0, secondary(*id), 0, u32::from(*reversed), piece, pieces, 0, 0],
                        "incidence_words_offset": 8,
                    })
                })
                .collect::<Vec<_>>();
        json!({
            "region_ordinal": region, "member_count_offset": 340, "members": members,
            "hole": !outer,
        })
    };
    let regions = case
        .loops
        .iter()
        .map(|(outer, entries)| (0, *outer, *entries))
        .chain((!case.second.is_empty()).then_some((1, true, case.second)))
        .map(|(region, outer, entries)| region_loop(region, outer, entries))
        .collect::<Vec<_>>();
    let atomic_regions = if case.further {
        json!([{"region_ordinal": 0, "loop_count_offset": 500, "loops": regions}])
    } else {
        let parts = case
            .parts
            .iter()
            .map(|part| {
                let loops = [region_loop(0, true, part)];
                json!({"region_ordinal": 0, "loop_count_offset": 500, "loops": loops.to_vec()})
            })
            .collect::<Vec<_>>();
        json!(parts)
    };
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": regions, "atomic_regions": atomic_regions,
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    let mut scope = DesignParameterScope::empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: (case.form == Form::Nested).then_some(operand),
            ..Default::default()
        })),
        7,
    );
    let mut histories = Vec::new();
    if let Some((left, right)) = case.cap {
        scope
            .try_edit(|draft| {
                draft.frame_length = 124;
                draft.paired_byte_offset = 124;
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.previous_history_state_id_offset = Some(78);
            })
            .unwrap();
        let mut topology = AsmHistoricalTopology::default();
        rectangle_cap(&mut topology, 100, left, right);
        let mut state = crate::test_support::history::linked_state(2, None);
        state.1 = Some(topology);
        histories.push(crate::test_support::history::history(
            "stream:history".into(),
            0,
            None,
            false,
            vec![state],
        ));
    }
    let mut group = group();
    group
        .try_set_members(group.members()[..1].to_vec())
        .unwrap();
    group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    let mut selection = loop_selection(10, 0, &[0], true);
    let mut offset = 588;
    // `counts` bytes of region counts precede the loop.
    let mut profile_loop = |counts: u64, outer: bool, entries: &[Stored]| {
        offset += counts;
        let entries = entries
            .iter()
            .map(|(id, reversed, [piece, pieces])| {
                let entry = DesignProfileCurveEntry {
                    primary_id: *id,
                    primary_id_offset: offset,
                    secondary_id: secondary(*id),
                    entry_fields: [u32::from(*reversed), *piece, *pieces],
                    assumed_kind: None,
                };
                offset += 40;
                entry
            })
            .collect();
        offset += 5;
        DesignProfileCurveLoop { entries, outer }
    };
    selection.groups[0].region = case
        .loops
        .iter()
        .map(|(outer, entries)| profile_loop(0, *outer, entries))
        .collect();
    selection.groups[0].further = case
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| vec![profile_loop(if index == 0 { 8 } else { 4 }, true, part)])
        .collect();
    selection.identity_end_offset = selection.lists_end().unwrap();
    let selections = [selection];
    let (groups, profile) = match case.form {
        Form::Nested => (vec![], PlanarProfileRef::Sketch(sketch_id.clone())),
        Form::CurveSelection => {
            let native = PlanarProfileRef::Native(group.id.clone());
            (vec![group], native)
        }
        Form::WholeSketch => (vec![group], PlanarProfileRef::Sketch(sketch_id.clone())),
    };
    let selection_groups = if case.group {
        vec![DesignExtrudeSelectionGroup::try_from(selection_group(7)).unwrap()]
    } else {
        vec![]
    };
    let mut extrusion =
        crate::test_support::extrusion::new_body(&scope, ProfileRef::Planar(profile));
    let identities = case
        .loops
        .iter()
        .flat_map(|(_, entries)| entries.iter())
        .chain(case.parts.iter().copied().flatten())
        .map(|(id, ..)| *id)
        .filter(|id| !case.segments.iter().any(|(held, ..)| held == id))
        .collect::<BTreeSet<_>>();
    if !identities.is_empty() {
        extrusion.absent_curves = Some(AbsentProfileCurves {
            identities,
            tracked: case.tracked,
        });
    }
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &selection_groups,
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &groups,
                    operands: &[],
                    profile_curves: if case.form == Form::Nested {
                        &[]
                    } else {
                        &selections
                    },
                    placements: &placements,
                    curve_identities: &curves,
                    sketches: &sketches,
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &HashMap::new(),
                    linear_tolerance: 1.0e-7,
                    angular_tolerance: 1.0e-9,
                    profile_work: work,
                    ctx,
                },
            },
        )
    })
    .unwrap();
    Bound {
        profile: extrusion.profile,
        inferred: extrusion.inferred,
        losses,
        sketch: sketch_id,
    }
}

/// A group of `scope` whose one member names no curve.
fn selection_group(scope_record_index: u32) -> DesignExtrudeSelectionGroupWire {
    DesignExtrudeSelectionGroupWire {
        id: "stream:selection-group#19".into(),
        scope_record_index,
        scope_reference_ordinal: 0,
        record_index: 19,
        byte_offset: 0,
        class_tag: "277".to_owned(),
        member_count_offset: 32,
        members: vec![20],
        member_offsets: vec![37],
        opaque_index: 1,
        opaque_index_offset: 47,
        opaque_scalar: 0.0,
        opaque_scalar_offset: 51,
        variant: Some(false),
        typed_references: false,
        paired_class_tag: "277".to_owned(),
        paired_byte_offset: 100,
    }
}

const WHOLE: [(u64, bool); 4] = [(BOTTOM, false), (RIGHT, false), (TOP, false), (LEFT, false)];

/// The tracked curve is at another place than the lost one, and the pieces of
/// its neighbours are not the stored ones.
#[test]
fn a_tracked_curve_between_the_same_neighbours_replaces_a_lost_curve() {
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind(Case {
            form,
            ..Case::default()
        });
        assert_eq!(bound.outline(), bound.curves(&WHOLE));
        if form == Form::Nested {
            bound.assert_settled();
        } else {
            bound.assert_assumed("{106}", "{115}");
        }
    }
}

#[test]
fn a_replacing_curve_that_runs_against_the_loop_is_reversed() {
    let mut segments = RECTANGLE;
    segments[1] = (RIGHT, (20.0, 10.0), (20.0, 0.0));
    let mut tracked = grown();
    tracked[4] = track(RIGHT, TOP, BOTTOM);
    let bound = bind(Case {
        segments: &segments,
        tracked,
        ..Case::default()
    });
    let expected = [(BOTTOM, false), (RIGHT, true), (TOP, false), (LEFT, false)];
    assert_eq!(bound.outline(), bound.curves(&expected));
}

/// A run of two lost curves becomes a run of two tracked ones.
#[test]
fn a_run_of_lost_curves_takes_the_run_of_tracked_curves() {
    let stored: [Stored; 4] = [
        (SECOND, false, [1, 1]),
        (LEFT, false, [1, 1]),
        (DIVIDER, false, [1, 1]),
        (BOTTOM, false, [1, 1]),
    ];
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    let tracked = |right_second| {
        vec![
            track(DIVIDER, BOTTOM, SECOND),
            track(SECOND, DIVIDER, LEFT),
            track(RIGHT, BOTTOM, right_second),
            track(TOP, RIGHT, LEFT),
        ]
    };
    let bound = bind(Case {
        loops: &loops,
        tracked: tracked(TOP),
        ..Case::default()
    });
    assert_eq!(bound.outline(), bound.curves(&WHOLE));
    bound.assert_settled();

    // Both curves of a join have to name each other.
    let bound = bind(Case {
        loops: &loops,
        tracked: tracked(SECOND),
        ..Case::default()
    });
    bound.assert_native();
}

/// The one held curve of the loop stands on both sides of the run. The table
/// then gives the tracked run in two directions, and the loop has one.
#[test]
fn a_run_between_both_ends_of_one_curve_is_an_assumed_reading() {
    let stored: [Stored; 3] = [
        (BOTTOM, false, [1, 1]),
        (DIVIDER, false, [1, 1]),
        (SECOND, false, [1, 1]),
    ];
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    let bound = bind(Case {
        loops: &loops,
        tracked: vec![
            track(DIVIDER, BOTTOM, SECOND),
            track(SECOND, DIVIDER, BOTTOM),
            track(RIGHT, BOTTOM, TOP),
            track(TOP, RIGHT, LEFT),
            track(LEFT, TOP, BOTTOM),
        ],
        ..Case::default()
    });
    assert_eq!(bound.outline(), bound.curves(&WHOLE));
    bound.assert_assumed("{106, 109, 112}", "{115, 118}");
}

/// Each lost curve has its own replacement between two held curves.
#[test]
fn two_separate_runs_are_an_assumed_reading() {
    const CORNER: u64 = 205;
    let mut segments = RECTANGLE.to_vec();
    segments[3] = (LEFT, (-5.0, 5.0), (0.0, 0.0));
    segments.push((CORNER, (0.0, 10.0), (-5.0, 5.0)));
    let stored: [Stored; 5] = [
        (BOTTOM, false, [1, 1]),
        (DIVIDER, false, [1, 1]),
        (TOP, false, [1, 1]),
        (CORNER, false, [1, 1]),
        (SECOND, false, [1, 1]),
    ];
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    let bound = bind(Case {
        segments: &segments,
        loops: &loops,
        tracked: vec![
            track(DIVIDER, BOTTOM, TOP),
            track(SECOND, CORNER, BOTTOM),
            track(RIGHT, BOTTOM, TOP),
            track(LEFT, CORNER, BOTTOM),
        ],
        ..Case::default()
    });
    let expected = [BOTTOM, RIGHT, TOP, CORNER, LEFT].map(|id| (id, false));
    assert_eq!(bound.outline(), bound.curves(&expected));
    bound.assert_assumed("{106, 112}", "{115, 118}");
}

/// Bind a polygon that lost every second side. The table names both held
/// neighbours of each replacing side at each of its ends, so each side has two
/// directions.
fn bind_two_way_runs(work: &ProfileGeometryWork, runs: u32) -> (Bound, Vec<(u64, bool)>) {
    let sides = 2 * runs;
    let side = |index: u32| 1000 + u64::from(index % sides);
    let corner = |index: u32| {
        let angle = std::f64::consts::TAU * f64::from(index % sides) / f64::from(sides);
        (50.0 * angle.cos(), 50.0 * angle.sin())
    };
    let segments = (0..sides)
        .map(|index| (side(index), corner(index), corner(index + 1)))
        .collect::<Vec<_>>();
    let mut stored = Vec::<Stored>::new();
    let mut tracked = Vec::new();
    for held in (0..sides).step_by(2) {
        let lost = 2000 + u64::from(held);
        let ends = vec![side(held), side(held + 2)];
        stored.extend([(side(held), false, [1, 1]), (lost, false, [1, 1])]);
        tracked.push(track(lost, ends[0], ends[1]));
        tracked.push(TrackedCurve {
            primary_id: side(held + 1),
            secondary_id: 0,
            ends: [ends.clone(), ends],
        });
    }
    let profile = (0..sides).map(side).collect::<Vec<_>>();
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    let bound = bind_with_work(
        work,
        Case {
            segments: &segments,
            loops: &loops,
            tracked,
            profile: &profile,
            ..Case::default()
        },
    );
    (bound, profile.into_iter().map(|id| (id, false)).collect())
}

/// One of the eight readings closes the polygon.
#[test]
fn separate_runs_with_two_directions_have_one_reading() {
    let work = ProfileGeometryWork::new();
    let (bound, expected) = bind_two_way_runs(&work, 3);
    assert_eq!(bound.outline(), bound.curves(&expected));
    assert_eq!(bound.codes(), [true]);
    assert!(work.losses().is_empty(), "{:?}", work.losses());
}

/// Thirty runs have more readings than the budget of the profile pays for.
#[test]
fn readings_beyond_the_work_cap_keep_the_native_profile_with_the_cap_loss() {
    let work = ProfileGeometryWork::new();
    let (bound, _) = bind_two_way_runs(&work, 30);
    bound.assert_native();
    assert_eq!(bound.codes(), [false]);
    assert!(work
        .losses()
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileArrangementCapped.kind()));
}

/// The readings of one profile share a budget. A reading that the budget does
/// not cover leaves the profile native, also when another reading closes it.
#[test]
fn a_capped_reading_leaves_no_unique_reading() {
    let with_limit = |limit| {
        let mut work = ProfileGeometryWork::new();
        work.isolated_limit = limit;
        let (bound, _) = bind_two_way_runs(&work, 3);
        (bound, work.losses())
    };
    let resolved = |limit| {
        matches!(
            with_limit(limit).0.profile,
            ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
        )
    };
    let (mut short, mut enough) = (0, 1_000_000);
    assert!(!resolved(short));
    assert!(resolved(enough));
    while enough - short > 1 {
        let limit = usize::midpoint(short, enough);
        if resolved(limit) {
            enough = limit;
        } else {
            short = limit;
        }
    }
    // The least budget that gives a region pays for every reading.
    assert!(with_limit(enough).1.is_empty());
    let (bound, losses) = with_limit(short);
    bound.assert_native();
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileArrangementCapped.kind()));
}

#[test]
fn a_region_with_a_further_region_is_an_assumed_reading() {
    let bound = bind(Case {
        further: true,
        ..Case::default()
    });
    assert_eq!(bound.outline(), bound.curves(&WHOLE));
    bound.assert_assumed("{106}", "{115}");
}

/// The second region holds all of its curves. The sense of a curve record in a
/// profile of several regions is open.
#[test]
fn a_selection_of_two_regions_is_an_assumed_reading() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([
        (201, (30.0, 0.0), (40.0, 0.0)),
        (202, (40.0, 0.0), (40.0, 10.0)),
        (203, (40.0, 10.0), (30.0, 10.0)),
        (204, (30.0, 10.0), (30.0, 0.0)),
    ]);
    let second = [201, 202, 203, 204].map(|id| (id, false, [1, 1]));
    let bound = bind(Case {
        segments: &segments,
        second: &second,
        ..Case::default()
    });
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("no regions: {:?}", bound.losses);
    };
    assert_eq!(regions.as_slice().len(), 2);
    bound.assert_assumed("{106}", "{115}");
}

#[test]
fn a_lost_curve_without_one_tracked_reading_keeps_the_native_profile() {
    // Another held curve that the table tracks between the same neighbours.
    let mut two = RECTANGLE.to_vec();
    two.push((SECOND, (15.0, 0.0), (15.0, 10.0)));
    let mut ambiguous = grown();
    ambiguous.push(track(SECOND, BOTTOM, TOP));
    // The table tracks no curve in place of the lost one.
    let mut unreplaced = grown();
    unreplaced.pop();
    // The table does not track the lost curve.
    let untracked = grown().split_off(1);
    // The replacing curve does not close the loop.
    let mut open = RECTANGLE;
    open[1].2 = (20.0, 5.0);
    let cases: [(&[Segment], Vec<TrackedCurve>); 5] = [
        (&two, ambiguous),
        (&RECTANGLE, unreplaced),
        (&RECTANGLE, untracked),
        (&RECTANGLE, Vec::new()),
        (&open, grown()),
    ];
    for form in [Form::Nested, Form::CurveSelection] {
        for (segments, tracked) in &cases {
            let bound = bind(Case {
                form,
                segments,
                tracked: tracked.clone(),
                ..Case::default()
            });
            bound.assert_native();
            assert!(!bound.codes().contains(&true));
        }
    }
}

/// A profile group that stays native states the curves that its Sketch lost.
#[test]
fn an_unread_curve_selection_names_its_lost_curves() {
    let bound = bind(Case {
        form: Form::CurveSelection,
        tracked: Vec::new(),
        ..Case::default()
    });
    bound.assert_native();
    assert_eq!(bound.codes(), [false]);
    let message = &bound.losses[0].message;
    assert!(message.contains("curve identities {115}"), "{message}");
}

/// The Sketch holds every curve, but two of the four curves of the ring have
/// another piece count.
#[test]
fn an_unread_curve_selection_of_held_curves_states_that_no_region_matches() {
    let mut segments = RECTANGLE.to_vec();
    segments.push((DIVIDER, (8.0, 0.0), (8.0, 10.0)));
    segments.push((SECOND, (0.0, 5.0), (8.0, 5.0)));
    let mut part = LEFT_PART;
    part[0].2 = [1, 3];
    part[2].2 = [1, 3];
    let bound = bind(Case {
        form: Form::CurveSelection,
        segments: &segments,
        loops: &[(true, &part)],
        tracked: Vec::new(),
        ..Case::default()
    });
    bound.assert_native();
    assert_eq!(bound.codes(), [false]);
    let message = &bound.losses[0].message;
    assert!(message.contains("no unique region"), "{message}");
}

/// A hole loop states no direction for a tracked curve.
#[test]
fn a_hole_loop_with_a_lost_curve_keeps_the_native_profile() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([
        (201, (-5.0, -5.0), (25.0, -5.0)),
        (202, (25.0, -5.0), (25.0, 15.0)),
        (203, (25.0, 15.0), (-5.0, 15.0)),
        (204, (-5.0, 15.0), (-5.0, -5.0)),
    ]);
    let outer = [201, 202, 203, 204].map(|id| (id, false, [1, 1]));
    let loops: [(bool, &[Stored]); 2] = [(true, &outer), (false, &LEFT_PART)];
    let bound = bind(Case {
        segments: &segments,
        loops: &loops,
        ..Case::default()
    });
    bound.assert_native();
}

/// The one loop of the Sketch does not hold a stored curve that the Sketch
/// holds, so it is not the picked area.
#[test]
fn a_whole_loop_that_leaves_out_a_held_stored_curve_is_no_reading() {
    let mut segments = RECTANGLE.to_vec();
    segments.push((SECOND, (8.0, 0.0), (8.0, 10.0)));
    let stored: [Stored; 5] = [
        (BOTTOM, false, [1, 2]),
        (SECOND, false, [1, 1]),
        (TOP, false, [2, 2]),
        (DIVIDER, false, [1, 1]),
        (LEFT, false, [1, 1]),
    ];
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    let bound = bind(Case {
        segments: &segments,
        loops: &loops,
        tracked: Vec::new(),
        group: true,
        ..Case::default()
    });
    bound.assert_native();
    assert_eq!(bound.codes(), [false]);
}

/// The loop holds every stored curve that the Sketch holds. It stays the
/// reading, and one loss names the lost curve.
#[test]
fn a_whole_loop_with_every_held_stored_curve_names_the_lost_curve() {
    let bound = bind(Case {
        tracked: Vec::new(),
        group: true,
        ..Case::default()
    });
    bound.assert_whole_loop();
    let [loss] = bound.losses.as_slice() else {
        panic!("one loss: {:?}", bound.losses);
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileTransitionRegionAssumed.kind()
    );
    assert!(bound.inferred);
    assert!(bound.losses[0].message.contains("{115}"));
}

/// The rings are not compared when their budget ends. The loss of the loop
/// names the lost curve.
#[test]
fn a_whole_loop_that_is_not_compared_names_the_lost_curve() {
    let mut work = ProfileGeometryWork::new();
    work.isolated_limit = 0;
    let mut segments = RECTANGLE.to_vec();
    segments.push((SECOND, (0.0, 5.0), (20.0, 5.0)));
    let second = RECTANGLE.map(|(id, ..)| (id, false, [1, 1]));
    let bound = bind_with_work(
        &work,
        Case {
            segments: &segments,
            second: &second,
            tracked: Vec::new(),
            group: true,
            ..Case::default()
        },
    );
    let code = F3dLossCode::FeatureProfileTransitionRegionAssumed.kind();
    let Some(loss) = bound.losses.iter().find(|loss| loss.code == code) else {
        panic!("the loop of the transition: {:?}", bound.losses);
    };
    assert!(loss.message.contains("not compared"), "{}", loss.message);
    assert!(loss.message.contains("{115}"), "{}", loss.message);
}

/// Another line of the loop lies on the line of a held stored curve. The
/// regions of a transition meet the same conditions with and without lost
/// curves.
#[test]
fn a_whole_loop_along_a_held_stored_curve_is_a_reading() {
    let mut segments = RECTANGLE.to_vec();
    segments.push((SECOND, (5.0, 0.0), (15.0, 0.0)));
    let stored: [Stored; 4] = [
        (SECOND, false, [1, 1]),
        (DIVIDER, false, [1, 1]),
        (TOP, false, [2, 2]),
        (LEFT, false, [1, 1]),
    ];
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    let bound = bind(Case {
        segments: &segments,
        loops: &loops,
        tracked: Vec::new(),
        group: true,
        ..Case::default()
    });
    bound.assert_whole_loop();
    let [loss] = bound.losses.as_slice() else {
        panic!("one loss: {:?}", bound.losses);
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileTransitionRegionAssumed.kind()
    );
}

/// The ends of a tracked curve name primary identities. Two curves of the
/// Sketch have the one that the lost curve meets.
#[test]
fn a_neighbour_that_shares_its_primary_identity_is_an_assumed_reading() {
    let stored: [Stored; 4] = [
        (BOTTOM, false, [1, 1]),
        (RIGHT, false, [1, 1]),
        (DIVIDER, false, [1, 1]),
        (LEFT, false, [1, 1]),
    ];
    let loops: [(bool, &[Stored]); 1] = [(true, &stored)];
    for twin in [false, true] {
        let bound = bind(Case {
            loops: &loops,
            tracked: vec![track(DIVIDER, RIGHT, LEFT), track(TOP, RIGHT, LEFT)],
            twin,
            ..Case::default()
        });
        assert_eq!(bound.outline(), bound.curves(&WHOLE));
        if twin {
            bound.assert_assumed("{109}", "{115}");
        } else {
            bound.assert_settled();
        }
    }
}

/// The decoder does not read the tracked curves of such a profile, also when
/// they replace the lost one.
#[test]
fn a_profile_of_the_whole_sketch_names_the_lost_curve() {
    let bound = bind(Case {
        form: Form::WholeSketch,
        ..Case::default()
    });
    assert!(matches!(
        &bound.profile,
        ProfileRef::Planar(PlanarProfileRef::Sketch(_))
    ));
    assert_eq!(bound.codes(), [true]);
    assert!(bound.inferred);
    assert!(bound.losses[0].message.contains("{115}"));
}

const OUTLINE: [Stored; 4] = [
    (BOTTOM, false, [1, 1]),
    (RIGHT, false, [1, 1]),
    (TOP, false, [1, 1]),
    (LEFT, false, [1, 1]),
];

/// The part right of the lost divider, which takes `divider` of it.
fn right_part(divider: Stored) -> [Stored; 4] {
    [
        (BOTTOM, false, [2, 2]),
        (RIGHT, false, [1, 1]),
        (TOP, false, [1, 2]),
        divider,
    ]
}

/// The lost divider lies between the two picked parts, so the outline of both
/// states the area.
#[test]
fn a_lost_curve_between_two_picked_parts_leaves_their_outline() {
    let right = right_part((DIVIDER, true, [1, 1]));
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind(Case {
            form,
            loops: &[(true, &OUTLINE)],
            parts: &[&LEFT_PART, &right],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        });
        bound.assert_outline(Some("{115}"));
    }
}

/// The cap of the state after the Extrude shows the area of the two picked
/// parts, so the outline adds no assumption.
#[test]
fn a_cap_of_the_picked_parts_comes_before_their_outline() {
    let segments = [
        (BOTTOM, (0.0, 0.0), (4.0, 0.0)),
        (RIGHT, (4.0, 0.0), (4.0, 3.0)),
        (TOP, (4.0, 3.0), (0.0, 3.0)),
        (LEFT, (0.0, 3.0), (0.0, 0.0)),
    ];
    let right = right_part((DIVIDER, true, [1, 1]));
    for (cap, by_cap) in [(Some((0.0, 4.0)), true), (None, false)] {
        let bound = bind(Case {
            segments: &segments,
            loops: &[(true, &OUTLINE)],
            parts: &[&LEFT_PART, &right],
            tracked: Vec::new(),
            profile: &[],
            cap,
            ..Case::default()
        });
        let holds = |code: F3dLossCode| bound.losses.iter().any(|loss| loss.code == code.kind());
        assert_eq!(bound.outline(), bound.curves(&WHOLE));
        assert_eq!(
            holds(F3dLossCode::FeatureProfileAfterStateCapAssumed),
            by_cap,
            "{:?}",
            bound.losses
        );
        assert_eq!(
            holds(F3dLossCode::FeatureProfilePartsOutlineAssumed),
            !by_cap,
            "{:?}",
            bound.losses
        );
    }
}

/// The line between the two picked parts was moved, so their stored pieces do
/// not close. Every curve is held, and the outline states the area.
#[test]
fn a_moved_curve_between_two_picked_parts_leaves_their_outline() {
    let right = right_part((DIVIDER, true, [1, 1]));
    let mut segments = RECTANGLE.to_vec();
    segments.push((DIVIDER, (30.0, 0.0), (30.0, 10.0)));
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind(Case {
            form,
            segments: &segments,
            loops: &[(true, &OUTLINE)],
            parts: &[&LEFT_PART, &right],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        });
        bound.assert_outline(None);
    }
}

/// The line between the two picked parts is construction geometry now.
#[test]
fn a_construction_curve_between_two_picked_parts_leaves_their_outline() {
    let right = right_part((DIVIDER, true, [1, 1]));
    let mut segments = RECTANGLE.to_vec();
    segments.push((DIVIDER, (8.0, 0.0), (8.0, 10.0)));
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind(Case {
            form,
            segments: &segments,
            loops: &[(true, &OUTLINE)],
            parts: &[&LEFT_PART, &right],
            tracked: Vec::new(),
            profile: &[],
            construction: &[DIVIDER],
            ..Case::default()
        });
        bound.assert_outline(None);
    }
}

/// A lost curve that only one part lists, or lists with another piece or in the
/// same direction, can bound the area.
#[test]
fn a_lost_curve_that_two_parts_do_not_share_keeps_the_native_profile() {
    let same_way = right_part((DIVIDER, false, [1, 1]));
    let other_piece = right_part((DIVIDER, true, [1, 2]));
    let other_curve = right_part((SECOND, true, [1, 1]));
    for parts in [
        &[&LEFT_PART[..]][..],
        &[&LEFT_PART[..], &same_way[..]][..],
        &[&LEFT_PART[..], &other_piece[..]][..],
        &[&LEFT_PART[..], &other_curve[..]][..],
    ] {
        for form in [Form::Nested, Form::CurveSelection] {
            bind(Case {
                form,
                loops: &[(true, &OUTLINE)],
                parts,
                tracked: Vec::new(),
                profile: &[],
                ..Case::default()
            })
            .assert_native();
        }
    }
}
