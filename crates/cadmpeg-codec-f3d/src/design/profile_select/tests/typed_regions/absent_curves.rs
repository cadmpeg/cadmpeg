// SPDX-License-Identifier: Apache-2.0
//! Stored profiles that name curves which their Sketch does not hold.

use super::*;
use crate::design::decode::operands::tracked_curves::TrackedCurve;
use crate::design::extrusions::AbsentProfileCurves;
use crate::design::profile_select::tests::after_state_picks::rectangle_cap;
use crate::design::profile_select::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileBoundaryUse};
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::loss::F3dLossCode;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength, UnitVector2};
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

mod cut_by_lost_curve;
mod later_curves;

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
const DIVIDER: u64 = 115;
const SECOND: u64 = 118;
const TWIN: u64 = 91;

type Segment = (u64, (f64, f64), (f64, f64));
type Arc = (u64, (f64, f64), f64, [f64; 2]);
/// Its identity, its center, its radii along and across `u`, and its angles.
type Ellipse = (u64, (f64, f64), [f64; 2], Option<[f64; 2]>);
type Stored = (u64, bool, [u32; 2]);

fn secondary(primary: u64) -> u64 {
    if primary == LEFT {
        90
    } else {
        0
    }
}

const RECTANGLE: [Segment; 4] = [
    (BOTTOM, (0.0, 0.0), (20.0, 0.0)),
    (RIGHT, (20.0, 0.0), (20.0, 10.0)),
    (TOP, (20.0, 10.0), (0.0, 10.0)),
    (LEFT, (0.0, 10.0), (0.0, 0.0)),
];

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

fn grown() -> Vec<TrackedCurve> {
    vec![
        track(DIVIDER, BOTTOM, TOP),
        track(TOP, DIVIDER, LEFT),
        track(LEFT, TOP, BOTTOM),
        track(BOTTOM, LEFT, DIVIDER),
        track(RIGHT, BOTTOM, TOP),
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Nested,
    CurveSelection,
}

struct Case<'a> {
    form: Form,
    segments: &'a [Segment],
    arcs: &'a [Arc],
    ellipses: &'a [Ellipse],
    loops: &'a [(bool, &'a [Stored])],
    second: &'a [Stored],
    further: bool,
    parts: &'a [&'a [Stored]],
    tracked: Vec<TrackedCurve>,
    profile: &'a [u64],
    construction: &'a [u64],
    cap: Option<(f64, f64)>,
    group: bool,
    twin: bool,
    /// A curve whose record has no geometry that is read.
    unread: Option<u64>,
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            form: Form::Nested,
            segments: &RECTANGLE,
            arcs: &[],
            ellipses: &[],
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
            unread: None,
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

    fn assert_assumed(&self, tracked: &str, lost: &str) {
        assert_eq!(self.codes(), [true]);
        assert!(self.inferred);
        let message = &self.losses[0].message;
        assert!(message.contains(tracked), "{message}");
        assert!(message.contains(lost), "{message}");
    }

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
    for (record, (id, center, radius, [start, end])) in (51..).zip(case.arcs) {
        curves.push(stream_sketch_curve(record, *id, secondary(*id)));
        entities.push(SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
            sketch_id.clone(),
            SketchGeometry::arc(
                Point2::new(center.0, center.1),
                Length::new(*radius).unwrap(),
                Angle::new(*start).unwrap(),
                Angle::new(*end).unwrap(),
            )
            .unwrap(),
        ));
    }
    for (record, (id, center, radii, range)) in (71..).zip(case.ellipses) {
        curves.push(stream_sketch_curve(record, *id, secondary(*id)));
        entities.push(SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
            sketch_id.clone(),
            SketchGeometry::Curve(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(center.0, center.1)).unwrap(),
                major: UnitVector2::new([1.0, 0.0]).unwrap(),
                radii: radii.map(|radius| PositiveLength::new(radius).unwrap()),
                range: range.map(|range| range.map(|angle| Angle::new(angle).unwrap())),
            }),
        ));
    }
    if let Some(id) = case.unread {
        curves.push(stream_sketch_curve(61, id, secondary(id)));
    }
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
    let mut scope = DesignParameterScope::try_empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: (case.form == Form::Nested).then_some(operand),
            ..Default::default()
        })),
        7,
    )
    .unwrap();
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
    if case.form == Form::CurveSelection {
        selection.identity_end_offset = selection.lists_end().unwrap();
    }
    let selections = [selection];
    let (groups, profile) = match case.form {
        Form::Nested => (vec![], PlanarProfileRef::Sketch(sketch_id.clone())),
        Form::CurveSelection => {
            let native = PlanarProfileRef::Native(group.id.clone());
            (vec![group], native)
        }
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
        .filter(|id| !case.arcs.iter().any(|(held, ..)| held == id))
        .filter(|id| !case.ellipses.iter().any(|(held, ..)| held == id))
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
                    groups: &crate::design::scope_members::ScopeGroups::of(&groups),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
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
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &ScopeHistories::default(),
                    linear_tolerance: 1.0e-7,
                    angular_tolerance: 1.0e-9,
                    profile_work: work,
                    ctx,
                },
            },
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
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

    let bound = bind(Case {
        loops: &loops,
        tracked: tracked(SECOND),
        ..Case::default()
    });
    bound.assert_native();
}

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

#[test]
fn separate_runs_with_two_directions_have_one_reading() {
    let work = ProfileGeometryWork::new();
    let (bound, expected) = bind_two_way_runs(&work, 3);
    assert_eq!(bound.outline(), bound.curves(&expected));
    assert_eq!(bound.codes(), [true]);
    assert!(work.losses().is_empty(), "{:?}", work.losses());
}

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
    assert!(with_limit(enough).1.is_empty());
    let (bound, losses) = with_limit(short);
    bound.assert_native();
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileArrangementCapped.kind()));
}

#[test]
fn a_lost_curve_without_one_tracked_reading_keeps_the_native_profile() {
    let mut unreplaced = grown();
    unreplaced.pop();
    let untracked = grown().split_off(1);
    let mut open = RECTANGLE;
    open[1].2 = (20.0, 5.0);
    let cases: [(&[Segment], Vec<TrackedCurve>); 4] = [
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

const OUTLINE: [Stored; 4] = [
    (BOTTOM, false, [1, 1]),
    (RIGHT, false, [1, 1]),
    (TOP, false, [1, 1]),
    (LEFT, false, [1, 1]),
];

fn right_part(divider: Stored) -> [Stored; 4] {
    [
        (BOTTOM, false, [2, 2]),
        (RIGHT, false, [1, 1]),
        (TOP, false, [1, 2]),
        divider,
    ]
}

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

#[test]
fn an_outline_that_is_stored_several_times_is_one_loop() {
    let right = right_part((DIVIDER, true, [1, 1]));
    let bound = |loops: &[(bool, &[Stored])]| {
        bind(Case {
            loops,
            parts: &[&LEFT_PART, &right],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
    };
    bound(&[(true, &OUTLINE), (true, &OUTLINE), (true, &OUTLINE)]).assert_outline(Some("{115}"));
    bound(&[(true, &OUTLINE), (true, &LEFT_PART)]).assert_native();
}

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

/// A curve of the lower half of the right part ends at the lost curve, so the
/// rings of the right half count two pieces of it.
#[test]
fn a_lost_curve_that_one_part_lists_in_pieces_leaves_the_outline() {
    let whole = |ordinals: &[[u32; 2]]| {
        let lower = [
            (BOTTOM, false, [2, 2]),
            (RIGHT, false, [1, 2]),
            (SECOND, false, [1, 1]),
            (DIVIDER, true, ordinals[0]),
        ];
        let mut upper = vec![
            (RIGHT, false, [2, 2]),
            (TOP, false, [1, 2]),
            (SECOND, true, [1, 1]),
        ];
        upper.extend(ordinals[1..].iter().map(|piece| (DIVIDER, true, *piece)));
        move |form| {
            bind(Case {
                form,
                loops: &[(true, &OUTLINE)],
                parts: &[&LEFT_PART, &lower, &upper],
                tracked: Vec::new(),
                profile: &[],
                ..Case::default()
            })
        }
    };
    for form in [Form::Nested, Form::CurveSelection] {
        whole(&[[1, 2], [2, 2]])(form).assert_outline(Some("{115, 118}"));
        for open in [
            &[[1, 2]][..],
            &[[1, 2], [1, 2]],
            &[[1, 3], [3, 3]],
            &[[1, 2], [2, 3]],
        ] {
            whole(open)(form).assert_native();
        }
    }
}

const CUT: u64 = 121;
const BACK: u64 = 124;

/// The ring of the left part runs from its left side along a cut to x 5 and
/// back. Two lines lie on the cut, and the ring lists each of them once.
fn bind_cut(form: Form, held: &[Segment], cut: &[Stored]) -> Bound {
    let left = [&LEFT_PART[..], cut].concat();
    let right = right_part((DIVIDER, true, [1, 1]));
    bind(Case {
        form,
        segments: &[&RECTANGLE[..], held].concat(),
        loops: &[(true, &OUTLINE)],
        parts: &[&left, &right],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    })
}

#[test]
fn doubled_curves_along_a_cut_into_a_part_leave_the_outline() {
    let both: [Stored; 2] = [(CUT, false, [1, 1]), (BACK, false, [1, 1])];
    let inside: Segment = (CUT, (0.0, 5.0), (5.0, 5.0));
    let on_the_edge: Segment = (CUT, (0.0, 0.0), (5.0, 0.0));
    let outside: Segment = (CUT, (0.0, 20.0), (5.0, 20.0));
    for form in [Form::Nested, Form::CurveSelection] {
        bind_cut(form, &[], &both).assert_outline(Some("{115, 121, 124}"));
        bind_cut(form, &[inside], &both).assert_outline(Some("{115, 124}"));
        bind_cut(form, &[], &both[..1]).assert_native();
        bind_cut(form, &[], &[both[0], both[0]]).assert_native();
        for held in [on_the_edge, outside] {
            bind_cut(form, &[held], &both).assert_native();
        }
    }
}

#[test]
fn two_held_curves_along_a_cut_lie_on_one_another() {
    let both: [Stored; 2] = [(CUT, false, [1, 1]), (BACK, false, [1, 1])];
    let cut: Segment = (CUT, (0.0, 5.0), (5.0, 5.0));
    for form in [Form::Nested, Form::CurveSelection] {
        let back: Segment = (BACK, (5.0, 5.0), (0.0, 5.0));
        bind_cut(form, &[cut, back], &both).assert_outline(Some("{115}"));
        for apart in [
            (BACK, (5.0, 3.0), (0.0, 3.0)),
            (BACK, (9.0, 5.0), (6.0, 5.0)),
        ] {
            bind_cut(form, &[cut, apart], &both).assert_native();
        }
    }
}

const HOLE: [u64; 4] = [141, 144, 147, 153];
const FAR_HOLE: [u64; 4] = [171, 174, 177, 183];

fn square(ids: [u64; 4], (u, v): (f64, f64), side: f64) -> [Segment; 4] {
    let corners = [(u, v), (u + side, v), (u + side, v + side), (u, v + side)];
    [0, 1, 2, 3].map(|at| (ids[at], corners[at], corners[(at + 1) % 4]))
}

/// The left of two parts has a square hole. The ring of this part lists its
/// outline, the hole and `line` as one exterior ring.
fn bind_line_beside_a_hole(form: Form, line: Segment, pieces: &[Stored]) -> Bound {
    bind_line_beside_holes(form, line, pieces, None)
}

/// As [`bind_line_beside_a_hole`], with a second hole at `far`, which the ring of
/// the other part names.
fn bind_line_beside_holes(
    form: Form,
    line: Segment,
    pieces: &[Stored],
    far: Option<(f64, f64)>,
) -> Bound {
    let far_square = far.map(|corner| square(FAR_HOLE, corner, 1.0));
    let divider: Segment = (DIVIDER, (10.0, 0.0), (10.0, 10.0));
    let segments = RECTANGLE
        .into_iter()
        .chain([divider, line])
        .chain(square(HOLE, (4.0, 4.0), 2.0))
        .chain(far_square.into_iter().flatten())
        .collect::<Vec<_>>();
    let ring = |id| (id, true, [1, 1]);
    let far_sides = FAR_HOLE.map(ring);
    let far_ring: &[Stored] = if far.is_some() { &far_sides } else { &[] };
    let left = pieces
        .iter()
        .copied()
        .chain([(DIVIDER, false, [1, 1]), (LEFT, false, [1, 1])])
        .chain(HOLE[1..].iter().copied().map(ring))
        .collect::<Vec<_>>();
    let right = [&right_part((DIVIDER, true, [1, 1]))[..], far_ring].concat();
    let hole = HOLE.map(ring);
    let mut loops: Vec<(bool, &[Stored])> = vec![(true, &OUTLINE[..]), (false, &hole[..])];
    loops.extend(far.map(|_| (false, far_ring)));
    bind(Case {
        form,
        segments: &segments,
        loops: &loops,
        parts: &[&left, &right],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    })
}

#[test]
fn a_hole_of_an_outline_that_is_stored_several_times_is_one_hole() {
    let hole: [Stored; 4] = HOLE.map(|id| (id, true, [1, 1]));
    let left = [&LEFT_PART[..], &hole[..]].concat();
    let right = right_part((DIVIDER, true, [1, 1]));
    let bound = bind(Case {
        segments: &[&RECTANGLE[..], &square(HOLE, (4.0, 4.0), 2.0)[..]].concat(),
        loops: &[
            (true, &OUTLINE),
            (false, &hole),
            (true, &OUTLINE),
            (false, &hole),
        ],
        parts: &[&left, &right],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    });
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("no regions: {:?}", bound.losses);
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("not one trimmed region");
    };
    assert_eq!(outer_boundary.as_slice().len(), 4);
    let [hole] = hole_boundaries.as_slice() else {
        panic!("not one hole");
    };
    assert_eq!(hole.as_slice().len(), 4);
    let assumed = F3dLossCode::FeatureProfilePartsOutlineAssumed.kind();
    assert!(bound.losses.iter().any(|loss| loss.code == assumed));
}

/// The line runs from the inside of the hole to the bottom of the outline. The
/// ring of the part lists its piece between the two once.
#[test]
fn a_line_from_a_hole_to_the_outline_of_its_part_bounds_no_area() {
    let line: Segment = (CUT, (5.0, 5.0), (5.0, 0.0));
    let pieces = |bridge: [u32; 2]| {
        [
            (BOTTOM, false, [1, 3]),
            (BOTTOM, false, [2, 3]),
            (TOP, false, [2, 2]),
            (HOLE[0], true, [1, 2]),
            (HOLE[0], true, [2, 2]),
            (CUT, false, bridge),
        ]
    };
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind_line_beside_a_hole(form, line, &pieces([2, 2]));
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile
        else {
            panic!("no regions: {:?}", bound.losses);
        };
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("not one trimmed region");
        };
        let names = |uses: &[SketchProfileBoundaryUse]| {
            uses.iter()
                .map(|use_| use_.entity.clone())
                .collect::<BTreeSet<_>>()
        };
        let curves = |ids: &[u64]| {
            ids.iter()
                .map(|id| neutral_sketch_curve_id(&bound.sketch, *id, secondary(*id)))
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            names(outer_boundary.as_slice()),
            curves(&[BOTTOM, RIGHT, TOP, LEFT])
        );
        let [hole] = hole_boundaries.as_slice() else {
            panic!("not one hole");
        };
        assert_eq!(names(hole.as_slice()), curves(&HOLE));
        assert!(bound.inferred);
        let assumed = F3dLossCode::FeatureProfilePartsOutlineAssumed.kind();
        assert!(bound.losses.iter().any(|loss| loss.code == assumed));

        // The piece inside the hole joins nothing.
        bind_line_beside_a_hole(form, line, &pieces([1, 2])).assert_native();
    }
}

#[test]
fn a_line_from_a_hole_across_another_hole_keeps_the_native_profile() {
    let line: Segment = (CUT, (5.0, 5.0), (5.0, 0.0));
    let pieces = [
        (BOTTOM, false, [1, 3]),
        (BOTTOM, false, [2, 3]),
        (TOP, false, [2, 2]),
        (HOLE[0], true, [1, 2]),
        (HOLE[0], true, [2, 2]),
        (CUT, false, [2, 2]),
    ];
    for form in [Form::Nested, Form::CurveSelection] {
        let beside = bind_line_beside_holes(form, line, &pieces, Some((8.0, 1.5)));
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &beside.profile
        else {
            panic!("no regions: {:?}", beside.losses);
        };
        assert_eq!(regions.len(), 1);
        for across in [(4.5, 1.5), (4.5, 2.5), (4.5, 0.5), (5.0, 2.5)] {
            bind_line_beside_holes(form, line, &pieces, Some(across)).assert_native();
        }
    }
}

/// A line that the ring lists once and that does not end at the hole can divide
/// the part.
#[test]
fn a_line_beside_a_hole_keeps_the_native_profile() {
    let pieces = [
        (BOTTOM, false, [1, 3]),
        (BOTTOM, false, [2, 3]),
        (TOP, false, [2, 3]),
        (TOP, false, [3, 3]),
        (HOLE[0], true, [1, 1]),
        (CUT, false, [1, 1]),
    ];
    let line: Segment = (CUT, (2.0, 10.0), (2.0, 0.0));
    for form in [Form::Nested, Form::CurveSelection] {
        bind_line_beside_a_hole(form, line, &pieces).assert_native();
    }
}

/// The outline does not hold the third part, whose ring has no curve of
/// another one.
#[test]
fn a_ring_of_its_own_is_no_cut() {
    let right = right_part((DIVIDER, true, [1, 1]));
    let apart: [Stored; 2] = [(CUT, false, [1, 1]), (BACK, false, [1, 1])];
    for form in [Form::Nested, Form::CurveSelection] {
        bind(Case {
            form,
            loops: &[(true, &OUTLINE)],
            parts: &[&LEFT_PART, &right, &apart],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
        .assert_native();
    }
}

/// The outline of two picked parts closes without `SECOND`, which the Sketch
/// lost with `DIVIDER`.
#[test]
fn an_outline_beside_a_lost_curve_needs_the_parts_to_share_their_other_lost_curve() {
    let lost: Stored = (SECOND, false, [1, 1]);
    let outline = [&OUTLINE[..], &[lost]].concat();
    for (against, shared) in [(true, true), (false, false)] {
        let right = [&right_part((DIVIDER, against, [1, 1]))[..], &[lost]].concat();
        for form in [Form::Nested, Form::CurveSelection] {
            let bound = bind(Case {
                form,
                loops: &[(true, &outline)],
                parts: &[&LEFT_PART, &right],
                tracked: Vec::new(),
                profile: &[],
                ..Case::default()
            });
            if shared {
                assert_eq!(bound.outline(), bound.curves(&WHOLE));
                bound.assert_assumed("without the curves", "{118}");
            } else {
                bound.assert_native();
            }
        }
    }
}

/// Two lines that cross, `P` and `Q`, and a side that closes each of the two
/// wedges between them. The Sketch lost the side `Y` of the left wedge and
/// holds `Y2` in its place.
const P: u64 = 301;
const Q: u64 = 302;
const X: u64 = 303;
const Y: u64 = 304;
const Y2: u64 = 305;

/// The table tracks the side of each wedge between `P` and `Q`. The right
/// wedge is stored too, so its side `X` was in the Sketch with `Y` and did not
/// take its place.
#[test]
fn a_tracked_curve_that_another_stored_ring_names_does_not_replace_a_lost_curve() {
    let segments: [Segment; 4] = [
        (P, (-10.0, -10.0), (10.0, 10.0)),
        (Q, (-10.0, 10.0), (10.0, -10.0)),
        (X, (10.0, 10.0), (10.0, -10.0)),
        (Y2, (-10.0, -10.0), (-10.0, 10.0)),
    ];
    let left: [Stored; 3] = [(Q, true, [1, 2]), (Y, true, [1, 1]), (P, false, [1, 2])];
    let right: [Stored; 3] = [(Q, false, [2, 2]), (X, true, [1, 1]), (P, true, [2, 2])];
    let loops: [(bool, &[Stored]); 1] = [(true, &left)];
    let tracked = vec![track(X, P, Q), track(Y, P, Q), track(Y2, P, Q)];
    let bound = bind(Case {
        segments: &segments,
        loops: &loops,
        second: &right,
        tracked: tracked.clone(),
        profile: &[P, Q, X, Y2],
        ..Case::default()
    });
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("no regions: {:?}", bound.losses);
    };
    assert_eq!(regions.as_slice().len(), 2);
    let curves = regions
        .iter()
        .flat_map(SketchProfileRegion::trimmed_uses)
        .map(|use_| use_.entity.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let expected = [P, Q, X, Y2]
        .map(|id| neutral_sketch_curve_id(&bound.sketch, id, 0))
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(curves, expected);
    bound.assert_assumed("{305}", "{304}");

    // Without the right wedge, the table alone does not part `X` from `Y2`.
    // `Y2` alone was drawn after `Y`.
    let bound = bind(Case {
        segments: &segments,
        loops: &loops,
        tracked,
        profile: &[P, Q, X, Y2],
        ..Case::default()
    });
    bound.assert_assumed("later curves {305}", "{304}");
}

#[test]
fn a_part_of_a_lost_curve_has_one_exterior_loop() {
    let hole: [Stored; 4] = [401, 402, 403, 404].map(|id| (id, false, [1, 1]));
    let mut segments = RECTANGLE.to_vec();
    let corners = [(2.0, 2.0), (2.0, 4.0), (4.0, 4.0), (4.0, 2.0)];
    segments.extend((0..4).map(|k| (hole[k].0, corners[k], corners[(k + 1) % 4])));
    let bind_hole = |outer| {
        bind(Case {
            segments: &segments,
            loops: &[(true, &LEFT_PART), (outer, &hole)],
            ..Case::default()
        })
    };
    let with_hole = bind_hole(false);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &with_hole.profile
    else {
        panic!("no regions: {:?}", with_hole.losses);
    };
    assert!(matches!(
        regions.as_slice(),
        [SketchProfileRegion::Trimmed { hole_boundaries, .. }] if hole_boundaries.len() == 1
    ));
    bind_hole(true).assert_native();
}

#[test]
fn parts_that_leave_out_a_curve_of_their_region_keep_the_native_profile() {
    let mut segments = RECTANGLE.to_vec();
    segments.push((SECOND, (30.0, 0.0), (30.0, 10.0)));
    let first = |last: u64| {
        [
            LEFT_PART[0],
            LEFT_PART[1],
            LEFT_PART[2],
            (last, false, [1, 1]),
        ]
    };
    let of_first = |first: &[Stored]| {
        bind(Case {
            segments: &segments,
            loops: &[(true, first)],
            parts: &[&LEFT_PART],
            ..Case::default()
        })
    };
    let bound = of_first(&first(LEFT));
    assert_eq!(bound.outline(), bound.curves(&WHOLE));
    of_first(&first(SECOND)).assert_native();
}

/// A loop of a line at height 0, a line at height -4, and two arcs of radius 5
/// between them, which cross the lower line at x 8 and x 12. The curves end
/// there, or they run on to a joint past the other crossing.
fn bind_between_arcs(run_past: bool) -> Bound {
    let dip = (4.0_f64 / 5.0).asin();
    let stored: [Stored; 4] = [
        (TOP, true, [1, 1]),
        (LEFT, false, [1, 1]),
        (BOTTOM, run_past, [1, 1]),
        (RIGHT, false, [1, 1]),
    ];
    let ([near, far], left_end, right_start) = if run_past {
        ([6.0, 14.0], TAU - dip, PI + dip)
    } else {
        ([8.0, 12.0], PI + dip, TAU - dip)
    };
    bind(Case {
        segments: &[
            (TOP, (6.0, 0.0), (14.0, 0.0)),
            (BOTTOM, (near, -4.0), (far, -4.0)),
        ],
        arcs: &[
            (LEFT, (11.0, 0.0), 5.0, [PI, left_end]),
            (RIGHT, (9.0, 0.0), 5.0, [right_start, TAU]),
        ],
        loops: &[(true, &stored)],
        tracked: Vec::new(),
        profile: &[TOP, LEFT, BOTTOM, RIGHT],
        ..Case::default()
    })
}

#[test]
fn a_whole_loop_ends_where_its_curves_cross() {
    let bound = bind_between_arcs(true);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("no regions: {:?}", bound.losses);
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("not one trimmed region");
    };
    assert!(hole_boundaries.is_empty());
    let sweep = |id: u64| {
        let entity = neutral_sketch_curve_id(&bound.sketch, id, secondary(id));
        let mut parts = outer_boundary.iter().filter(|use_| use_.entity == entity);
        let part = parts.next().unwrap();
        assert!(parts.next().is_none(), "one piece of {id}");
        let [from, to] = part.parameter_range.endpoints();
        [from.min(to), from.max(to)]
    };
    assert_eq!(outer_boundary.len(), 4);
    let dip = (4.0_f64 / 5.0).asin();
    for (id, expected) in [(LEFT, [PI, PI + dip]), (RIGHT, [TAU - dip, TAU])] {
        for (actual, expected) in sweep(id).into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1.0e-9,
                "{id}: {actual} {expected}"
            );
        }
    }
    assert!(bound.inferred);
    let codes = bound.losses.iter().map(|loss| loss.code.clone());
    assert_eq!(
        codes.collect::<Vec<_>>(),
        [F3dLossCode::FeatureProfileChangedCurveAssumed.kind()]
    );
}

#[test]
fn a_whole_loop_whose_curves_meet_at_their_ends_stays_whole() {
    let bound = bind_between_arcs(false);
    bound.assert_settled();
}

/// Two crossing sides divide the loop into two areas, and neither has all of
/// its curves.
#[test]
fn a_crossing_loop_without_one_area_of_all_its_curves_stays_whole() {
    let segments: [Segment; 4] = [
        (BOTTOM, (0.0, 0.0), (20.0, 10.0)),
        (RIGHT, (20.0, 10.0), (20.0, 0.0)),
        (TOP, (20.0, 0.0), (0.0, 10.0)),
        (SECOND, (0.0, 10.0), (0.0, 0.0)),
    ];
    let stored = segments.map(|(id, ..)| (id, false, [1, 1]));
    let bound = bind(Case {
        segments: &segments,
        loops: &[(true, &stored)],
        tracked: Vec::new(),
        profile: &[BOTTOM, RIGHT, TOP, SECOND],
        ..Case::default()
    });
    bound.assert_settled();
    assert!(matches!(
        &bound.profile,
        ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. })
            if matches!(regions.as_slice(), [SketchProfileRegion::Loops { .. }])
    ));
}

/// Half an ellipse lies over the rectangle in the place of its upper side, and
/// a whole one is a hole of it.
#[test]
fn a_ring_beside_an_ellipse_closes_without_its_lost_curve() {
    const ARCH: u64 = 121;
    const HOLE: u64 = 124;
    const LOST: u64 = 127;
    let sides = [RECTANGLE[0], RECTANGLE[1], RECTANGLE[3]];
    let arch: Ellipse = (ARCH, (10.0, 10.0), [10.0, 4.0], Some([0.0, PI]));
    let hole: Ellipse = (HOLE, (10.0, 5.0), [3.0, 2.0], None);
    let outer = [BOTTOM, RIGHT, ARCH, LOST, LEFT].map(|id| (id, false, [1, 1]));
    let inner = [(HOLE, true, [1, 1])];
    let bound = |ellipses: &[Ellipse], segments: &[Segment], outer: &[Stored]| {
        bind(Case {
            segments,
            ellipses,
            loops: &[(true, outer), (false, &inner)],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
    };
    let read = bound(&[arch, hole], &sides, &outer);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &read.profile else {
        panic!("no regions: {:?}", read.losses);
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("not one trimmed region");
    };
    let curves = |ring: &[SketchProfileBoundaryUse]| {
        ring.iter()
            .map(|use_| use_.entity.clone())
            .collect::<BTreeSet<_>>()
    };
    let named = |ids: &[u64]| {
        ids.iter()
            .map(|id| neutral_sketch_curve_id(&read.sketch, *id, secondary(*id)))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        curves(outer_boundary.as_slice()),
        named(&[BOTTOM, RIGHT, ARCH, LEFT])
    );
    let [hole_boundary] = hole_boundaries.as_slice() else {
        panic!("one hole");
    };
    assert_eq!(curves(hole_boundary.as_slice()), named(&[HOLE]));
    read.assert_assumed("without the curves {127}", "{127}");

    let gap: Segment = (LEFT, (0.0, 9.0), (0.0, 0.0));
    bound(&[arch, hole], &[sides[0], sides[1], gap], &outer).assert_native();
    let mut divided = outer;
    divided[2].2 = [1, 2];
    bound(&[arch, hole], &sides, &divided).assert_native();
}
