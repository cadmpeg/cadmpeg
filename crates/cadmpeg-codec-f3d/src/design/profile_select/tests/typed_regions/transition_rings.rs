// SPDX-License-Identifier: Apache-2.0
//! Region selections whose Extrude also has a group that shows whole loops.

use super::*;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::cap_regions::material::tests::{body, Block};
use crate::design::profile_select::tests::after_state_picks::rectangle_cap;
use crate::design::profile_select::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::design::sketch_curves::SketchCurveIndex;
use crate::loss::F3dLossCode;
use crate::test_support::history::plane_faces;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroupWire, DesignExtrudeSelectionMemberDraft,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
const DIVIDER: u64 = 115;
const UNLISTED: u64 = 118;
const CONSTRUCTION: u64 = 121;
/// The identity of a curve with tail marker 1.
const MARKED: u64 = 97;
const ELLIPSE: u64 = 133;

type Segment = (u64, (f64, f64), (f64, f64));
type Member = (u64, [u32; 2]);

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
const DIVIDED: Segment = (DIVIDER, (8.0, 0.0), (8.0, 10.0));
const ACROSS: Segment = (UNLISTED, (0.0, 5.0), (8.0, 5.0));

const LEFT_PART: [Member; 4] = [
    (BOTTOM, [1, 2]),
    (DIVIDER, [1, 1]),
    (TOP, [2, 2]),
    (LEFT, [1, 1]),
];

const SQUARE: [Segment; 4] = [
    (201, (8.0, 3.0), (12.0, 3.0)),
    (202, (12.0, 3.0), (12.0, 7.0)),
    (203, (12.0, 7.0), (8.0, 7.0)),
    (204, (8.0, 7.0), (8.0, 3.0)),
];

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Counted,
    Group,
}

#[derive(Clone, Copy, PartialEq)]
enum After {
    Nothing,
    Cap,
    InsertedCap,
    /// A Cut takes the material between x 8 and 12 out of a body.
    CutAway,
    /// As `CutAway`, and a block between x 9.5 and 10.5 and y 4 and 6 stays.
    CutAround,
    /// A Cut takes the material between x 8 and 12 out of a body that begins
    /// at x 8.
    CutBesideAir,
    /// A Cut takes the material beyond x 8 out of a body, and an ellipse whose
    /// center lies at this x is no curve of the arrangement.
    CutAtEllipse(f64),
    /// A new body over `RECTANGLE`, whose Sketch lies in another component.
    PlacedBody,
    /// Material between x 8 and 12 in an empty state.
    Added(DesignExtrudeOperation),
}

type Stored<'a> = &'a [(u32, bool, &'a [Member])];

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl After {
    fn cuts(self) -> bool {
        matches!(
            self,
            Self::CutAway | Self::CutAround | Self::CutBesideAir | Self::CutAtEllipse(_)
        )
    }
}

impl Bound {
    fn regions(&self) -> &[SketchProfileRegion] {
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &self.profile
        else {
            panic!("regions: {:?} {:?}", self.profile, self.losses);
        };
        regions.as_slice()
    }

    fn holds(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }
}

fn bind_form(
    form: Form,
    segments: &[Segment],
    loops: &[&[Segment]],
    stored: Stored<'_>,
    picks: &[u64],
) -> Bound {
    let work = ProfileGeometryWork::new();
    bind_with_work(
        &work,
        form,
        segments,
        loops,
        stored,
        (Some(picks), After::Nothing),
    )
}

fn bind_with_work(
    work: &ProfileGeometryWork,
    form: Form,
    segments: &[Segment],
    loops: &[&[Segment]],
    stored: Stored<'_>,
    (picks, after): (Option<&[u64]>, After),
) -> Bound {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = (1..)
        .zip(segments)
        .map(|(record, (id, ..))| {
            let mut curve = stream_sketch_curve(record, *id, secondary(*id));
            curve.tail_marker = (*id == MARKED).then_some(1);
            curve
        })
        .collect::<Vec<_>>();
    let index = SketchCurveIndex::new(&curves);
    let entity_ids = curves
        .iter()
        .map(|curve| index.entity_id(&sketch_id, curve))
        .collect::<Vec<_>>();
    let mut entities = segments
        .iter()
        .zip(&entity_ids)
        .map(|((id, start, end), entity_id)| {
            let mut entity = SketchEntity::new(
                entity_id.clone(),
                sketch_id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            );
            entity.construction = *id == CONSTRUCTION;
            entity
        })
        .collect::<Vec<_>>();
    if let After::CutAtEllipse(x) = after {
        entities.push(SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, ELLIPSE, 0),
            sketch_id.clone(),
            SketchGeometry::Curve(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(x, 5.0)).unwrap(),
                major: UnitVector2::new([1.0, 0.0]).unwrap(),
                radii: [3.0, 2.0].map(|radius| PositiveLength::new(radius).unwrap()),
                range: None,
            }),
        ));
    }
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: loops
            .iter()
            .map(|boundary| {
                boundary
                    .iter()
                    .map(|side| SketchEntityUse {
                        entity: segments
                            .iter()
                            .position(|segment| segment == side)
                            .map_or_else(
                                || neutral_sketch_curve_id(&sketch_id, side.0, secondary(side.0)),
                                |position| entity_ids[position].clone(),
                            ),
                        reversed: false,
                    })
                    .collect()
            })
            .collect(),
    }];
    let kind = 3;
    let regions = stored
        .iter()
        .map(|(region, hole, members)| {
            let direction = u32::from(*hole);
            let members = members
                .iter()
                .map(|(id, [piece, pieces])| {
                    json!({
                        "kind": kind, "kind_offset": 0, "curve_primary_id": id,
                        "curve_primary_id_offset": 4,
                        "incidence_words": [0, secondary(*id), 0, direction, piece, pieces, 0, 0],
                        "incidence_words_offset": 8,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "region_ordinal": region, "hole": hole, "member_count_offset": 340,
                "members": members,
            })
        })
        .collect::<Vec<_>>();
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": regions,
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    let mut scope = DesignParameterScope::try_empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: (form != Form::Group).then_some(operand),
            ..Default::default()
        })),
        7,
    )
    .unwrap();
    let (groups, selections) = if form == Form::Group {
        let (group, selection) = profile_group(stored);
        (vec![group], vec![selection])
    } else {
        (Vec::new(), Vec::new())
    };
    let histories = if after == After::Nothing {
        Vec::new()
    } else {
        scope
            .try_edit(|draft| {
                draft.frame_length = 124;
                draft.paired_byte_offset = 124;
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.previous_history_state_id_offset = Some(78);
            })
            .unwrap();
        let topology = if after == After::PlacedBody {
            let section = RECTANGLE.map(|(_, (u, v), _)| (u + 3.0, v + 2.0)).to_vec();
            plane_faces(&[(1, 0.0, vec![section.clone()]), (2, 1.0, vec![section])])
        } else {
            let mut topology = AsmHistoricalTopology::default();
            rectangle_cap(&mut topology, 100, 0.0, 2.0);
            topology
        };
        let block = |slot, x| Block {
            slot,
            x,
            y: [0.0, 10.0],
            bottom: -1.0,
            tops: [2.0, 2.0],
        };
        let topology = match after {
            After::CutAway => body(&[block(11, [0.0, 8.0]), block(12, [12.0, 20.0])]),
            After::CutAround => body(&[
                block(11, [0.0, 8.0]),
                block(12, [12.0, 20.0]),
                Block {
                    y: [4.0, 6.0],
                    ..block(13, [9.5, 10.5])
                },
            ]),
            After::CutBesideAir => body(&[block(12, [12.0, 20.0])]),
            After::CutAtEllipse(_) => body(&[block(11, [0.0, 8.0])]),
            After::Added(_) => body(&[Block {
                bottom: 0.0,
                tops: [1.0, 1.0],
                ..block(11, [8.0, 12.0])
            }]),
            _ => topology,
        };
        let inserted = after != After::Cap;
        let mut state = crate::test_support::history::linked_state(2, inserted.then_some(1));
        state.1 = Some(topology);
        let mut states = vec![state];
        if inserted {
            let mut older = crate::test_support::history::linked_state(1, None);
            if after.cuts() {
                let low = if after == After::CutBesideAir {
                    8.0
                } else {
                    0.0
                };
                older.1 = Some(body(&[block(10, [low, 20.0])]));
            }
            states.push(older);
        }
        vec![crate::test_support::history::history(
            "stream:history".into(),
            0,
            None,
            false,
            states,
        )]
    };
    let with_group = picks.is_some();
    let picks = picks.unwrap_or_default();
    let mut selection_group = selection_group();
    let mut picked = Vec::new();
    if !picks.is_empty() {
        selection_group.members = (20..).zip(picks).map(|(record, _)| record).collect();
        selection_group.member_offsets = (0..).zip(picks).map(|(at, _)| 37 + 11 * at).collect();
        let run = selection_group.member_offsets[picks.len() - 1] - 37;
        selection_group.opaque_index_offset += run;
        selection_group.opaque_scalar_offset += run;
        selection_group.paired_byte_offset += run;
        picked = (0..).zip(picks).map(|(at, id)| pick(at, *id)).collect();
    }
    let selection_groups = [DesignExtrudeSelectionGroup::try_from(selection_group).unwrap()];
    let initial = match groups.first() {
        Some(group) if after.cuts() || (after == After::Nothing && !with_group) => {
            PlanarProfileRef::Native(group.id.clone())
        }
        _ => PlanarProfileRef::Sketch(sketch_id),
    };
    let mut extrusion =
        crate::test_support::extrusion::new_body(&scope, ProfileRef::Planar(initial));
    if after.cuts() {
        extrusion.travel = crate::test_support::extrusion::travel(
            DesignExtrudeOperation::Cut,
            TravelSides::One(TravelEnd::ThroughAll),
        );
    }
    if let After::Added(operation) = after {
        extrusion.travel.operation = operation;
    }
    extrusion.profile_places = (after == After::PlacedBody).then(super::placed_profile::moved);
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: if with_group {
                    &selection_groups[..]
                } else {
                    &[]
                },
                members: &picked,
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &crate::design::scope_members::ScopeGroups::of(&groups),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &selections,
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
    }
}

fn profile_group(
    stored: Stored<'_>,
) -> (DesignConstructionOperandGroup, DesignProfileCurveSelection) {
    let mut group = group();
    group
        .try_set_members(group.members()[..1].to_vec())
        .unwrap();
    group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    let mut selection = loop_selection(10, 0, &[0], true);
    let mut offset = 580;
    selection.groups = stored
        .chunk_by(|left, right| left.0 == right.0)
        .map(|loops| {
            offset += 8;
            let region = loops
                .iter()
                .map(|(_, hole, members)| {
                    let entries = members
                        .iter()
                        .map(|(id, [piece, pieces])| {
                            let entry = DesignProfileCurveEntry {
                                primary_id: *id,
                                primary_id_offset: offset,
                                secondary_id: secondary(*id),
                                entry_fields: [u32::from(*hole), *piece, *pieces],
                                assumed_kind: None,
                            };
                            offset += 40;
                            entry
                        })
                        .collect();
                    offset += 5;
                    DesignProfileCurveLoop {
                        entries,
                        outer: !hole,
                    }
                })
                .collect();
            DesignProfileRegionGroup {
                region,
                ..DesignProfileRegionGroup::default()
            }
        })
        .collect();
    selection.identity_end_offset = selection.lists_end().unwrap();
    (group, selection)
}

fn pick(ordinal: u32, primary_id: u64) -> DesignExtrudeSelectionMember {
    let record_index = 20 + ordinal;
    let guid = |text: &str| {
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(text.to_owned()).unwrap()
    };
    DesignExtrudeSelectionMember::try_new(DesignExtrudeSelectionMemberDraft {
        id: format!("stream:selection-member#{record_index}"),
        group_record_index: 19,
        group_member_ordinal: ordinal,
        record_index,
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "278".to_owned(),
        )
        .unwrap(),
        local_id: primary_id,
        local_id_offset: 21,
        asset_id: guid("0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"),
        asset_id_offset: 33,
        context_id: guid("1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"),
        context_id_offset: 109,
        tail_slot_present: false,
        tail_slot_offset: 0,
        resolved_geometry: Some(SketchRelationOperand::Curve {
            record_index: 0,
            primary_id,
            secondary_id: secondary(primary_id),
        }),
        operand_identity_ids: Vec::new(),
        historical: None,
        scope_tail: None,
        next_record_index: record_index + 1,
        next_byte_offset: 190,
    })
    .unwrap()
}

fn selection_group() -> DesignExtrudeSelectionGroupWire {
    DesignExtrudeSelectionGroupWire {
        id: "stream:selection-group#19".into(),
        scope_record_index: 7,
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

const PART_TWICE: Stored<'static> = &[(0, false, &LEFT_PART), (1, false, &LEFT_PART)];

#[test]
fn a_closed_ring_replaces_the_whole_loop_of_the_transition() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, ACROSS]);
    let bound = bind_form(Form::Counted, &segments, &[&RECTANGLE], PART_TWICE, &[]);
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = bound.regions() else {
        panic!("one trimmed region: {:?}", bound.profile);
    };
    let divider = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), DIVIDER, 0);
    assert!(outer_boundary.iter().any(|use_| use_.entity == divider));
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
    assert!(!bound.inferred);
}

#[test]
fn a_closed_ring_replaces_the_whole_loop_without_shared_work() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, ACROSS]);
    let work = ProfileGeometryWork::with_arrangement_work(1);
    let bound = bind_with_work(
        &work,
        Form::Counted,
        &segments,
        &[&RECTANGLE],
        &[(0, false, &LEFT_PART)],
        (Some(&[]), After::Nothing),
    );
    assert!(matches!(
        bound.regions(),
        [SketchProfileRegion::Trimmed { .. }]
    ));
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
}

#[test]
fn a_ring_that_reaches_its_own_cap_keeps_the_regions_of_the_transition() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, ACROSS]);
    let mut work = ProfileGeometryWork::new();
    work.isolated_limit = 0;
    let bound = bind_with_work(
        &work,
        Form::Counted,
        &segments,
        &[&RECTANGLE],
        PART_TWICE,
        (Some(&[]), After::Nothing),
    );
    let ProfileRef::Planar(PlanarProfileRef::SketchProfiles { profiles, .. }) = &bound.profile
    else {
        panic!("the loop of the transition: {:?}", bound.profile);
    };
    assert_eq!(profiles.as_slice(), [0]);
    assert!(bound.inferred);
    assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    assert!(work
        .losses()
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileArrangementCapped.kind()));
}

const CAPPED_PART: [Segment; 6] = [
    (BOTTOM, (0.0, 0.0), (4.0, 0.0)),
    (RIGHT, (4.0, 0.0), (4.0, 3.0)),
    (TOP, (4.0, 3.0), (0.0, 3.0)),
    (LEFT, (0.0, 3.0), (0.0, 0.0)),
    (DIVIDER, (2.0, 0.0), (2.0, 3.0)),
    (UNLISTED, (0.0, 1.5), (2.0, 1.5)),
];

#[test]
fn a_ring_that_contradicts_the_transition_takes_no_cap() {
    let lost = 301;
    let mut members = LEFT_PART.to_vec();
    members.push((lost, [1, 1]));
    for (picks, by_cap) in [(None::<&[u64]>, true), (Some(&[][..]), false)] {
        let work = ProfileGeometryWork::new();
        let bound = bind_with_work(
            &work,
            Form::Counted,
            &CAPPED_PART,
            &[&CAPPED_PART[..4]],
            &[(0, false, &members)],
            (picks, After::Cap),
        );
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileAfterStateCapAssumed),
            by_cap,
            "{:?}",
            bound.losses
        );
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileRegionUnresolved),
            !by_cap,
            "{:?}",
            bound.losses
        );
    }
}

#[test]
fn a_part_without_a_neutral_region_records_no_assumed_source() {
    const SHORT: u64 = 124;
    let bend = (0.0, 5.0e-6);
    let segments = [
        CAPPED_PART[0],
        CAPPED_PART[1],
        CAPPED_PART[2],
        (LEFT, (0.0, 3.0), bend),
        (SHORT, bend, (0.0, 0.0)),
        CAPPED_PART[4],
    ];
    let mut members = LEFT_PART.to_vec();
    members.push((301, [1, 1]));
    let bound = bind_with_work(
        &ProfileGeometryWork::new(),
        Form::Counted,
        &segments,
        &[&segments[..5]],
        &[(0, false, &members)],
        (Some(&[]), After::InsertedCap),
    );
    assert!(matches!(
        bound.regions(),
        [SketchProfileRegion::Trimmed { .. }]
    ));
    assert!(bound.inferred);
    for (code, held) in [
        (F3dLossCode::FeatureProfileArrangementRegionAssumed, false),
        (F3dLossCode::FeatureProfileAfterStateCapAssumed, false),
        (F3dLossCode::FeatureProfileTransitionRegionAssumed, false),
        (F3dLossCode::FeatureProfileRegionUnresolved, true),
    ] {
        assert_eq!(bound.holds(code), held, "{:?}", bound.losses);
    }

    let bound = bind_with_work(
        &ProfileGeometryWork::new(),
        Form::Counted,
        &CAPPED_PART,
        &[&CAPPED_PART[..4]],
        &[(0, false, &members)],
        (Some(&[]), After::InsertedCap),
    );
    assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    assert!(!bound.holds(F3dLossCode::FeatureProfileAfterStateCapAssumed));
    assert!(!bound.holds(F3dLossCode::FeatureProfileRegionUnresolved));
}

/// The transition shows the picked part with the foot of its left side on a
/// line that is too short for a neutral region. The stored rings close with
/// the whole left side and without the curve that the Sketch lost.
#[test]
fn stored_rings_state_a_part_that_the_transition_shows_without_a_neutral_region() {
    const SHORT: u64 = 124;
    let segments = [
        (SHORT, (0.0, 5.0e-6), (0.0, 0.0)),
        CAPPED_PART[0],
        CAPPED_PART[1],
        CAPPED_PART[2],
        CAPPED_PART[3],
        CAPPED_PART[4],
    ];
    let mut members = LEFT_PART.to_vec();
    members.push((301, [1, 1]));
    let bound = bind_with_work(
        &ProfileGeometryWork::new(),
        Form::Counted,
        &segments,
        &[&segments[1..5]],
        &[(0, false, &members)],
        (Some(&[]), After::InsertedCap),
    );
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = bound.regions()
    else {
        panic!("not one trimmed region: {:?}", bound.losses);
    };
    assert!(hole_boundaries.is_empty());
    let sketch_id = neutral_sketch_id(&placement());
    let mut curves = outer_boundary
        .iter()
        .map(|use_| use_.entity.clone())
        .collect::<Vec<_>>();
    curves.sort();
    let mut expected =
        LEFT_PART.map(|(id, _)| neutral_sketch_curve_id(&sketch_id, id, secondary(id)));
    expected.sort();
    assert_eq!(curves, expected);
    for (code, held) in [
        (F3dLossCode::FeatureProfileRegionIdentitiesStale, true),
        (F3dLossCode::FeatureProfileTransitionRegionAssumed, false),
        (F3dLossCode::FeatureProfileAfterStateCapAssumed, false),
        (F3dLossCode::FeatureProfileRegionUnresolved, false),
    ] {
        assert_eq!(bound.holds(code), held, "{:?}", bound.losses);
    }
}

#[test]
fn a_part_that_closes_against_a_flag_is_not_left_out_of_the_profile() {
    const SECOND: u64 = 124;
    let segments = [
        CAPPED_PART[0],
        CAPPED_PART[1],
        CAPPED_PART[2],
        CAPPED_PART[3],
        (DIVIDER, (2.0, 3.0), (2.0, 0.0)),
        (SECOND, (3.0, 3.0), (3.0, 0.0)),
    ];
    let mut left = LEFT_PART.to_vec();
    left.push((301, [1, 1]));
    let right = [
        (BOTTOM, [2, 2]),
        (RIGHT, [1, 1]),
        (TOP, [1, 2]),
        (SECOND, [1, 1]),
    ];
    let middle = [
        (BOTTOM, [2, 3]),
        (SECOND, [1, 1]),
        (TOP, [2, 3]),
        (DIVIDER, [1, 1]),
    ];
    let parts: [(u32, bool, &[Member]); 3] =
        [(0, false, &left), (1, false, &right), (2, false, &middle)];
    for (stored, assumed) in [(&parts[..2], true), (&parts[..], false)] {
        let bound = bind_with_work(
            &ProfileGeometryWork::new(),
            Form::Counted,
            &segments,
            &[&segments[..4]],
            stored,
            (Some(&[]), After::InsertedCap),
        );
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
            assumed,
            "{:?}",
            bound.losses
        );
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileRegionUnresolved),
            !assumed,
            "{:?}",
            bound.losses
        );
        if assumed {
            assert_eq!(bound.regions().len(), 2);
        }
    }
}

#[test]
fn a_whole_loop_beside_a_loop_that_touches_it_stays_native() {
    let near = [
        (201, (20.0, 0.0), (30.0, 0.0)),
        (202, (30.0, 0.0), (30.0, 10.0)),
        (203, (30.0, 10.0), (20.0, 10.0)),
        (204, (20.0, 10.0), (20.0, 0.0)),
    ];
    let mut apart = SQUARE;
    for (_, start, end) in &mut apart {
        start.0 += 30.0;
        end.0 += 30.0;
    }
    for form in [Form::Counted, Form::Group] {
        for (other, assumed) in [(&apart, true), (&near, false)] {
            let mut segments = RECTANGLE.to_vec();
            segments.extend(other);
            let bound = bind_form(
                form,
                &segments,
                &[&RECTANGLE, other],
                &[(0, false, &LEFT_PART)],
                &[BOTTOM],
            );
            assert_eq!(
                bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
                assumed,
                "{:?}",
                bound.losses
            );
            assert_eq!(
                bound.holds(F3dLossCode::FeatureProfileRegionUnresolved),
                !assumed,
                "{:?}",
                bound.losses
            );
        }
    }
}

#[test]
fn a_stored_curve_that_left_the_profile_contradicts_no_whole_loop() {
    let crossing = (8.0, 0.0);
    for (id, start, end, assumed) in [
        (CONSTRUCTION, crossing, (8.0, 10.0), true),
        (UNLISTED, (30.0, 0.0), (30.0, 10.0), true),
        (UNLISTED, crossing, (8.0, 10.0), false),
    ] {
        let mut segments = RECTANGLE.to_vec();
        segments.push((id, start, end));
        let mut members = RECTANGLE.map(|(id, ..)| (id, [1, 1])).to_vec();
        members.push((id, [1, 1]));
        for form in [Form::Counted, Form::Group] {
            let bound = bind_form(form, &segments, &[&RECTANGLE], &[(0, false, &members)], &[]);
            assert_eq!(
                bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
                assumed,
                "{id} {start:?} {:?}",
                bound.losses
            );
            if assumed {
                assert_eq!(
                    bound.regions(),
                    [SketchProfileRegion::loops(0, Vec::new()).unwrap()]
                );
            }
        }
    }
}

fn bind_with_hole(picks: &[u64]) -> Bound {
    let mut segments = RECTANGLE.to_vec();
    segments.extend(SQUARE);
    segments.push((UNLISTED, (0.0, 5.0), (20.0, 5.0)));
    let outer = RECTANGLE.map(|(id, ..)| (id, [1, 1]));
    let hole = SQUARE.map(|(id, ..)| (id, [1, 1]));
    bind_form(
        Form::Counted,
        &segments,
        &[&RECTANGLE, &SQUARE],
        &[
            (0, false, &outer),
            (0, true, &hole),
            (1, false, &outer),
            (1, true, &hole),
        ],
        picks,
    )
}

#[test]
fn closed_rings_replace_a_transition_that_also_covers_their_hole() {
    let bound = bind_with_hole(&[BOTTOM, SQUARE[0].0]);
    assert_eq!(
        bound.regions(),
        [SketchProfileRegion::loops(0, vec![1]).unwrap()]
    );
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
}

/// One stored region lost a curve and the transition shows it. The other one
/// is not shown, and a longer line runs along one side of its ring. Its ring
/// closes when the traversal flags of the coincident curves are assumed, so
/// it joins the open region, and the assumption is noted.
#[test]
fn a_region_of_coincident_curves_that_is_not_shown_joins_an_open_one() {
    let right = |(u, v): (f64, f64)| (u + 30.0, v);
    let mut segments = RECTANGLE.to_vec();
    segments.extend(SQUARE.map(|(id, start, end)| (id, right(start), right(end))));
    // A line along the bottom side of the square, beyond both of its ends.
    segments.push((205, right((6.0, 3.0)), right((14.0, 3.0))));
    let mut square = SQUARE.map(|(id, ..)| (id, [1, 1])).to_vec();
    square.push((205, [2, 3]));
    for form in [Form::Counted, Form::Group] {
        let bound = bind_form(
            form,
            &segments,
            &[&RECTANGLE],
            &[(0, false, &LEFT_PART), (1, false, &square)],
            &[],
        );
        let [SketchProfileRegion::Loops { .. }, SketchProfileRegion::Trimmed { .. }] =
            bound.regions()
        else {
            panic!("the loop and the square: {:?}", bound.profile);
        };
        assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert!(bound.holds(F3dLossCode::FeatureProfileCoincidentDirectionAssumed));
    }
}

/// A region whose one hole ring lists two separate holes closes only in the
/// second reading, but no curves of it are coincident. It does not join the
/// open region, and no coincident curve is noted.
#[test]
fn a_region_with_two_holes_in_one_ring_does_not_count_as_coincident() {
    let at = |first: u64, (left, bottom): (f64, f64), size: f64| -> [Segment; 4] {
        let (right, top) = (left + size, bottom + size);
        [
            (first, (left, bottom), (right, bottom)),
            (first + 1, (right, bottom), (right, top)),
            (first + 2, (right, top), (left, top)),
            (first + 3, (left, top), (left, bottom)),
        ]
    };
    let outer = at(301, (40.0, 0.0), 20.0);
    let holes = [at(311, (43.0, 8.0), 4.0), at(321, (53.0, 8.0), 4.0)].concat();
    let whole = |segments: &[Segment]| -> Vec<Member> {
        segments.iter().map(|(id, ..)| (*id, [1, 1])).collect()
    };
    let mut segments = RECTANGLE.to_vec();
    segments.extend(outer);
    segments.extend(&holes);
    let (outer, holes) = (whole(&outer), whole(&holes));
    for form in [Form::Counted, Form::Group] {
        let bound = bind_form(
            form,
            &segments,
            &[&RECTANGLE],
            &[
                (0, false, &LEFT_PART),
                (1, false, &outer),
                (1, true, &holes),
            ],
            &[],
        );
        assert!(
            !matches!(
                bound.profile,
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
            ),
            "{:?}",
            bound.profile
        );
        assert!(!bound.holds(F3dLossCode::FeatureProfileCoincidentDirectionAssumed));
    }
}

/// The same square beside a part whose ring closes. Every ring closes, the
/// square only when the flags of its coincident curves are assumed. The
/// comparison takes no such region then, and the rings state the profile by
/// themselves.
#[test]
fn rings_that_all_close_with_coincident_curves_state_the_profile() {
    let right = |(u, v): (f64, f64)| (u + 30.0, v);
    let mut segments = RECTANGLE.to_vec();
    segments.push(DIVIDED);
    segments.extend(SQUARE.map(|(id, start, end)| (id, right(start), right(end))));
    segments.push((205, right((6.0, 3.0)), right((14.0, 3.0))));
    let mut square = SQUARE.map(|(id, ..)| (id, [1, 1])).to_vec();
    square.push((205, [2, 3]));
    for form in [Form::Counted, Form::Group] {
        let bound = bind_form(
            form,
            &segments,
            &[&RECTANGLE],
            &[(0, false, &LEFT_PART), (1, false, &square)],
            &[],
        );
        let [SketchProfileRegion::Trimmed { .. }, SketchProfileRegion::Trimmed { .. }] =
            bound.regions()
        else {
            panic!("the part and the square: {:?}", bound.profile);
        };
        assert!(!bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    }
}

#[test]
fn an_unlisted_loop_is_the_hole_of_an_open_ring_that_lost_its_hole() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend(SQUARE);
    let outer = RECTANGLE.map(|(id, ..)| (id, [1, 1]));
    let whole = |outer, holes| SketchProfileRegion::loops(outer, holes).unwrap();
    let divided = [whole(0, vec![1]), whole(1, Vec::new())];
    for form in [Form::Counted, Form::Group] {
        let lost_side = bind_form(
            form,
            &segments,
            &[&RECTANGLE, &SQUARE],
            &[(0, false, &LEFT_PART)],
            &[BOTTOM],
        );
        assert_eq!(lost_side.regions(), divided);
        assert!(lost_side.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert!(lost_side.holds(F3dLossCode::FeatureProfileRegionDivisionAssumed));

        let lost_hole = bind_form(
            form,
            &segments,
            &[&RECTANGLE, &SQUARE],
            &[(0, false, &outer), (0, true, &[(DIVIDER, [1, 1])])],
            &[BOTTOM],
        );
        assert_eq!(lost_hole.regions(), &divided[..1]);
        assert!(lost_hole.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert!(!lost_hole.holds(F3dLossCode::FeatureProfileRegionDivisionAssumed));
    }
}

const SECOND: Segment = (UNLISTED, (12.0, 0.0), (12.0, 10.0));
const LOST: u64 = 130;

/// The middle part of the rectangle, whose second divider the Sketch lost.
const MIDDLE_PART: [Member; 4] = [
    (BOTTOM, [2, 3]),
    (LOST, [1, 1]),
    (TOP, [2, 3]),
    (DIVIDER, [1, 1]),
];

fn cut_away(form: Form, members: &[Member]) -> Bound {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, SECOND]);
    cut_away_over(form, &segments, members)
}

fn cut_away_over(form: Form, segments: &[Segment], members: &[Member]) -> Bound {
    bind_with_work(
        &ProfileGeometryWork::new(),
        form,
        segments,
        &[&RECTANGLE],
        &[(0, false, members)],
        (None, After::CutAway),
    )
}

#[test]
fn a_ring_with_a_lost_curve_takes_the_region_whose_material_a_cut_removes() {
    for form in [Form::Counted, Form::Group] {
        let bound = cut_away(form, &MIDDLE_PART);
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = bound.regions()
        else {
            panic!("one trimmed region: {:?}", bound.profile);
        };
        assert!(hole_boundaries.is_empty());
        let sketch = neutral_sketch_id(&placement());
        let curves = outer_boundary
            .iter()
            .map(|use_| &use_.entity)
            .collect::<HashSet<_>>();
        for curve in [BOTTOM, UNLISTED, TOP, DIVIDER] {
            assert!(curves.contains(&neutral_sketch_curve_id(&sketch, curve, 0)));
        }
        assert_eq!(curves.len(), 4);
        assert!(bound.inferred);
        assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert!(!bound.holds(F3dLossCode::FeatureProfileRegionUnresolved));
    }
}

/// The Cut of `MIDDLE_PART` beside air over the left part, whose outer side
/// is `left`.
fn cut_beside_air(form: Form, left: &[Segment], members: &[Member]) -> Bound {
    cut_beside_air_at(DIVIDED, form, left, members)
}

fn cut_beside_air_at(divider: Segment, form: Form, left: &[Segment], members: &[Member]) -> Bound {
    let mut rectangle = RECTANGLE[..3].to_vec();
    rectangle.extend(left);
    let mut segments = rectangle.clone();
    segments.extend([divider, SECOND]);
    bind_with_work(
        &ProfileGeometryWork::new(),
        form,
        &segments,
        &[&rectangle],
        &[(0, false, members)],
        (None, After::CutBesideAir),
    )
}

/// The ring also names the outer side of the left part, with the area beyond it.
/// The long sides can have another number of pieces now than the ring counts.
#[test]
fn a_part_over_air_is_left_out_when_the_rings_give_the_area_to_its_other_sides() {
    let segments = [
        RECTANGLE[0],
        RECTANGLE[1],
        RECTANGLE[2],
        (LEFT, (0.0, 0.0), (0.0, 10.0)),
        (DIVIDER, (8.0, 10.0), (8.0, 0.0)),
        SECOND,
    ];
    for pieces in [3, 4] {
        let members = [
            (BOTTOM, [2, pieces]),
            (UNLISTED, [1, 1]),
            (TOP, [2, pieces]),
            (DIVIDER, [1, 1]),
            (LEFT, [1, 1]),
        ];
        for form in [Form::Counted, Form::Group] {
            let bound = bind_with_work(
                &ProfileGeometryWork::new(),
                form,
                &segments,
                &[],
                &[(0, false, &members)],
                (None, After::CutBesideAir),
            );
            assert_middle_part_without_a_ring_curve(&bound);
        }
    }
}

#[test]
fn a_part_over_air_is_left_out_when_the_rings_omit_an_older_side_of_it() {
    const LATER: u64 = LOST + 6;
    for form in [Form::Counted, Form::Group] {
        let bound = cut_beside_air(form, &RECTANGLE[3..], &MIDDLE_PART);
        assert_eq!(bound.regions().len(), 1);
        let loss = bound
            .losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::FeatureProfileTransitionRegionAssumed.kind())
            .unwrap();
        assert!(loss.message.contains("1 further region"), "{loss:?}");

        let mut named = MIDDLE_PART.to_vec();
        named.push((LEFT, [1, 1]));
        for (left, members) in [
            (LATER, MIDDLE_PART.to_vec()),
            (MARKED, MIDDLE_PART.to_vec()),
            (LEFT, named),
        ] {
            let (_, start, end) = RECTANGLE[3];
            let bound = cut_beside_air(form, &[(left, start, end)], &members);
            assert!(!matches!(
                &bound.profile,
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
            ));
        }
    }
}

/// The divider runs down, so its ring gives the area to the middle part. No side
/// counts for the pick of the part over air. Where the rings name its outer side,
/// a lost curve can have divided the part.
#[test]
fn a_part_over_air_with_a_later_side_is_assumed_to_be_out_of_the_profile() {
    const LATER: u64 = LOST + 6;
    let (_, start, end) = RECTANGLE[3];
    let divider = (DIVIDER, (8.0, 10.0), (8.0, 0.0));
    let mut named = MIDDLE_PART.to_vec();
    named.push((LEFT, [1, 1]));
    for form in [Form::Counted, Form::Group] {
        for (left, members, assumed) in [
            (LATER, &MIDDLE_PART[..], true),
            (MARKED, &MIDDLE_PART, true),
            (LEFT, &named, false),
        ] {
            let bound = cut_beside_air_at(divider, form, &[(left, start, end)], members);
            let regions = match &bound.profile {
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) => {
                    regions.as_slice().len()
                }
                _ => 0,
            };
            assert_eq!(regions, usize::from(assumed), "{left}");
            assert_eq!(
                bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
                assumed,
                "{left}"
            );
        }
    }
}

/// A name that several curve records share stands for each of their curves.
#[test]
fn a_shared_name_counts_for_the_curves_of_all_its_records() {
    const OLDER: u64 = 100;
    let halves = [
        (LEFT, (0.0, 10.0), (0.0, 5.0)),
        (LEFT, (0.0, 5.0), (0.0, 0.0)),
    ];
    let around_older = [
        (LEFT, (0.0, 10.0), (0.0, 6.0)),
        (OLDER, (0.0, 6.0), (0.0, 4.0)),
        (LEFT, (0.0, 4.0), (0.0, 0.0)),
    ];
    let mut named = MIDDLE_PART.to_vec();
    named.push((LEFT, [1, 1]));
    for form in [Form::Counted, Form::Group] {
        for left in [&halves[..], &around_older] {
            let bound = cut_beside_air(form, left, &MIDDLE_PART);
            assert_eq!(bound.regions().len(), 1);
            assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
            let bound = cut_beside_air(form, left, &named);
            assert!(!matches!(
                &bound.profile,
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
            ));
        }
    }
}

/// The flags of the ring put its area on the other side of each curve that the
/// Sketch holds: `DIVIDER` runs up along its left side, and the bottom and the
/// top side were drawn again in the other direction.
#[test]
fn the_removed_material_shows_the_side_of_curves_that_were_drawn_again() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, SECOND]);
    let turned = segments
        .iter()
        .map(|&(id, start, end)| match id {
            BOTTOM | TOP => (id, end, start),
            _ => (id, start, end),
        })
        .collect::<Vec<_>>();
    for form in [Form::Counted, Form::Group] {
        let drawn = cut_away_over(form, &segments, &MIDDLE_PART);
        let again = cut_away_over(form, &turned, &MIDDLE_PART);
        let curves = |bound: &Bound| {
            let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = bound.regions() else {
                panic!("one trimmed region: {:?}", bound.profile);
            };
            outer_boundary
                .iter()
                .map(|use_| use_.entity.clone())
                .collect::<HashSet<_>>()
        };
        assert_eq!(curves(&drawn), curves(&again));
        assert!(again.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    }
}

const RING_OFF_THE_MIDDLE: [Member; 5] = [
    (BOTTOM, [2, 3]),
    (LOST, [1, 1]),
    (TOP, [2, 3]),
    (LEFT, [1, 1]),
    (UNLISTED, [1, 1]),
];

#[test]
fn a_new_body_shows_its_profile_against_its_stored_rings() {
    let segments = [&RECTANGLE[..], &[DIVIDED, SECOND]].concat();
    for (operation, shown) in [
        (DesignExtrudeOperation::NewBody, true),
        (DesignExtrudeOperation::Join, false),
    ] {
        let bound = bind_with_work(
            &ProfileGeometryWork::new(),
            Form::Counted,
            &segments,
            &[&RECTANGLE],
            &[(0, false, &RING_OFF_THE_MIDDLE)],
            (None, After::Added(operation)),
        );
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
            shown,
            "{operation:?} {:?}",
            bound.losses
        );
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileRegionUnresolved),
            !shown,
            "{operation:?} {:?}",
            bound.losses
        );
        if shown {
            let [region] = bound.regions() else {
                panic!("one region: {:?}", bound.profile);
            };
            let sketch = neutral_sketch_id(&placement());
            let curves = region
                .trimmed_uses()
                .map(|use_| use_.entity.clone())
                .collect::<HashSet<_>>();
            assert_eq!(
                curves,
                [BOTTOM, UNLISTED, TOP, DIVIDER]
                    .map(|curve| neutral_sketch_curve_id(&sketch, curve, 0))
                    .into()
            );
        }
    }
}

#[test]
fn the_changed_material_settles_a_profile_whose_ring_lost_a_curve() {
    let segments = [
        (BOTTOM, (8.0, 0.0), (12.0, 0.0)),
        (RIGHT, (12.0, 0.0), (12.0, 10.0)),
        (TOP, (12.0, 10.0), (8.0, 10.0)),
        (LEFT, (8.0, 10.0), (8.0, 0.0)),
    ];
    let ring = [BOTTOM, LOST, TOP, LEFT].map(|id| (id, [1, 1]));
    let gone: [Member; 1] = [(301, [1, 1])];
    let rings: [(u32, bool, &[Member]); 2] = [(0, false, &ring), (1, false, &gone)];
    for (operation, stored, is_assumed) in [
        (DesignExtrudeOperation::NewBody, &rings[..1], false),
        (DesignExtrudeOperation::Join, &rings[..1], false),
        (DesignExtrudeOperation::NewBody, &rings[..], false),
        // The lost ring can be a part inside the older body.
        (DesignExtrudeOperation::Join, &rings[..], true),
    ] {
        let bound = bind_with_work(
            &ProfileGeometryWork::new(),
            Form::Counted,
            &segments,
            &[&segments],
            stored,
            (Some(&[]), After::Added(operation)),
        );
        assert!(
            matches!(
                &bound.profile,
                ProfileRef::Planar(
                    PlanarProfileRef::SketchRegions { .. }
                        | PlanarProfileRef::SketchProfiles { .. }
                )
            ),
            "{operation:?} {:?}",
            bound.profile
        );
        assert!(bound.inferred);
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
            is_assumed,
            "{operation:?} {} {:?}",
            stored.len(),
            bound.losses
        );
    }
}

#[test]
fn a_ring_that_names_a_curve_off_the_removed_material_keeps_its_native_pick() {
    for form in [Form::Counted, Form::Group] {
        let bound = cut_away(form, &RING_OFF_THE_MIDDLE);
        assert!(!bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert!(!matches!(
            &bound.profile,
            ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
        ));
    }
}

#[test]
fn a_profile_carries_the_assumptions_of_its_own_reading() {
    let members = [
        (BOTTOM, [2, 2]),
        (LOST, [1, 1]),
        (TOP, [1, 2]),
        (DIVIDER, [1, 1]),
    ];
    let mut segments = RECTANGLE.to_vec();
    segments.push(DIVIDED);
    // The cap that the Cut leaves is the part from x 0 to 8, which has each
    // stored curve. The ellipse meets the outline of this part, then the one of
    // the part that the Cut removes.
    for (x, assumptions) in [(0.0, 0), (20.0, 1)] {
        let work = ProfileGeometryWork::new();
        let bound = bind_with_work(
            &work,
            Form::Counted,
            &segments,
            &[&RECTANGLE],
            &[(0, false, &members)],
            (None, After::CutAtEllipse(x)),
        );
        assert_eq!(bound.regions().len(), 1);
        assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert_eq!(work.assumptions(), assumptions, "ellipse at {x}");
    }
}

#[test]
fn a_new_body_at_its_stored_place_is_read_after_the_shown_regions_are_refused() {
    let stored: [Member; 5] = [
        (BOTTOM, [1, 1]),
        (RIGHT, [1, 1]),
        (TOP, [1, 1]),
        (LEFT, [1, 1]),
        (124, [1, 1]),
    ];
    let segments = [RECTANGLE, SQUARE].concat();
    let read = |after: After| {
        let work = ProfileGeometryWork::new();
        bind_with_work(
            &work,
            Form::Counted,
            &segments,
            &[&RECTANGLE, &SQUARE],
            &[(0, false, &stored)],
            (Some(&[SQUARE[0].0]), after),
        )
    };
    assert!(read(After::Nothing).holds(F3dLossCode::FeatureProfileRegionUnresolved));
    let bound = read(After::PlacedBody);
    let [region] = bound.regions() else {
        panic!("one region: {:?}", bound.profile);
    };
    assert_eq!(region.trimmed_uses().count(), RECTANGLE.len());
    assert!(bound.holds(F3dLossCode::FeatureProfileAfterStateCapAssumed));
}

fn is_native(bound: &Bound) -> bool {
    !matches!(
        &bound.profile,
        ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
    )
}

/// The Cut takes the middle part. Its dividers met in a ring with the bottom
/// side when the ring was stored, and end at the top side now.
#[test]
fn an_unnamed_curve_joins_two_curves_of_a_ring_that_no_longer_meet() {
    let ring = [(BOTTOM, [2, 3]), (UNLISTED, [1, 1]), (DIVIDER, [1, 1])];
    for form in [Form::Counted, Form::Group] {
        let bound = cut_away(form, &ring);
        let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = bound.regions() else {
            panic!("one trimmed region: {:?}", bound.profile);
        };
        let top = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), TOP, 0);
        assert!(outer_boundary.iter().any(|use_| use_.entity == top));
        let loss = bound
            .losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::FeatureProfileTransitionRegionAssumed.kind())
            .unwrap();
        assert!(loss.message.contains("no longer meet"), "{loss:?}");
    }
}

/// The part that the Cut leaves beside the middle part has both curves too. Its
/// cap states the profile of a counted ring; a group names no curve for a cap.
#[test]
fn an_unnamed_curve_between_curves_that_meet_does_not_show_the_changed_material() {
    let ring = [(BOTTOM, [2, 3]), (DIVIDER, [1, 1])];
    for form in [Form::Counted, Form::Group] {
        let bound = cut_away(form, &ring);
        assert!(!bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        assert_eq!(
            bound.holds(F3dLossCode::FeatureProfileAfterStateCapAssumed),
            form == Form::Counted
        );
        assert_eq!(is_native(&bound), form == Form::Group);
    }
}

#[test]
fn an_unnamed_curve_between_curves_of_two_rings_keeps_the_native_pick() {
    let left = [(BOTTOM, [2, 3]), (DIVIDER, [1, 1])];
    let right = [(BOTTOM, [2, 3]), (UNLISTED, [1, 1])];
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, SECOND]);
    for form in [Form::Counted, Form::Group] {
        let bound = bind_with_work(
            &ProfileGeometryWork::new(),
            form,
            &segments,
            &[&RECTANGLE],
            &[(0, false, &left), (1, false, &right)],
            (None, After::CutAway),
        );
        assert!(is_native(&bound));
    }
}

const FORMER: u64 = 127;

/// The Cut of `cut_away` in a Sketch that also holds the lines `further`.
fn cut_beside(form: Form, further: &[Segment], stored: Stored<'_>) -> Bound {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, SECOND]);
    segments.extend(further);
    bind_with_work(
        &ProfileGeometryWork::new(),
        form,
        &segments,
        &[&RECTANGLE],
        stored,
        (None, After::CutAway),
    )
}

/// Asserts that the profile is the middle part, and that its loss names a curve
/// that left its ring.
fn assert_middle_part_without_a_ring_curve(bound: &Bound) {
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = bound.regions() else {
        panic!("one trimmed region: {:?}", bound.profile);
    };
    let sketch = neutral_sketch_id(&placement());
    let curves = outer_boundary.iter().map(|use_| use_.entity.clone());
    let expected =
        [BOTTOM, UNLISTED, TOP, DIVIDER].map(|curve| neutral_sketch_curve_id(&sketch, curve, 0));
    assert_eq!(
        curves.collect::<HashSet<_>>(),
        expected.into_iter().collect()
    );
    let loss = bound
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureProfileTransitionRegionAssumed.kind())
        .unwrap();
    assert!(loss.message.contains("left its ring"), "{loss:?}");
}

/// The line `FORMER` closed the ring over a corner beside the middle part. The
/// divider `UNLISTED` ended at `FORMER` and now runs on to the top side.
const CUT_CORNER: Segment = (FORMER, (12.0, 6.0), (16.0, 10.0));
const RING_OVER_CORNER: [Member; 5] = [
    (BOTTOM, [2, 3]),
    (UNLISTED, [1, 1]),
    (FORMER, [1, 1]),
    (TOP, [2, 3]),
    (DIVIDER, [1, 1]),
];

#[test]
fn a_ring_curve_that_a_lengthened_curve_of_the_ring_cuts_off_is_no_part_of_the_outline() {
    for form in [Form::Counted, Form::Group] {
        let bound = cut_beside(form, &[CUT_CORNER], &[(0, false, &RING_OVER_CORNER)]);
        assert_middle_part_without_a_ring_curve(&bound);
    }
}

/// The ring also names a line on from `UNLISTED` past the top side. It is on
/// the line of an outline curve, and off the outline. The ring names every
/// curve of the outline.
#[test]
fn ring_curves_off_an_outline_that_their_ring_names_left_the_ring() {
    const BEYOND: u64 = 124;
    let mut ring = RING_OVER_CORNER.to_vec();
    ring.push((BEYOND, [1, 1]));
    let further = [CUT_CORNER, (BEYOND, (12.0, 10.0), (12.0, 14.0))];
    for form in [Form::Counted, Form::Group] {
        let bound = cut_beside(form, &further, &[(0, false, &ring)]);
        assert_middle_part_without_a_ring_curve(&bound);
    }
}

/// The line `FORMER` ran along `DIVIDER` when the ring was stored, and runs
/// beside it now.
#[test]
fn a_ring_curve_beside_an_outline_curve_left_the_ring() {
    let beside: Segment = (FORMER, (8.5, 0.0), (8.5, 9.0));
    let ring = [
        (BOTTOM, [2, 3]),
        (UNLISTED, [1, 1]),
        (TOP, [2, 3]),
        (DIVIDER, [1, 1]),
        (FORMER, [1, 1]),
    ];
    for form in [Form::Counted, Form::Group] {
        let bound = cut_beside(form, &[beside], &[(0, false, &ring)]);
        assert_middle_part_without_a_ring_curve(&bound);
    }
}

#[test]
fn a_ring_curve_off_the_outline_without_a_sign_of_an_edit_keeps_the_native_pick() {
    let partly_named: [Member; 4] = [
        (UNLISTED, [1, 1]),
        (FORMER, [1, 1]),
        (TOP, [2, 3]),
        (LOST, [1, 1]),
    ];
    let closed: [Member; 6] = [
        (BOTTOM, [2, 3]),
        (UNLISTED, [1, 2]),
        (FORMER, [1, 1]),
        (TOP, [2, 4]),
        (TOP, [3, 4]),
        (DIVIDER, [1, 1]),
    ];
    let lost: [Member; 2] = [(BOTTOM, [2, 3]), (LOST, [1, 1])];
    let cases: [(Segment, Stored<'_>); 2] = [
        (CUT_CORNER, &[(0, false, &partly_named)]),
        (CUT_CORNER, &[(0, false, &closed), (1, false, &lost)]),
    ];
    for (index, (former, stored)) in cases.into_iter().enumerate() {
        for form in [Form::Counted, Form::Group] {
            let bound = cut_beside(form, &[former], stored);
            assert!(
                !bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
                "case {index}: {:?}",
                bound.losses
            );
            assert!(form == Form::Counted || is_native(&bound), "case {index}");
        }
    }
}

/// The line `FORMER` was the upper side of the ring. It now ends at the left
/// side of the rectangle, and the top side bounds the middle part.
#[test]
fn an_unnamed_curve_takes_the_place_of_a_ring_curve_that_no_longer_joins_its_neighbours() {
    let moved: Segment = (FORMER, (8.0, 6.0), (0.0, 6.0));
    let ring = [
        (BOTTOM, [2, 3]),
        (UNLISTED, [1, 1]),
        (FORMER, [1, 1]),
        (DIVIDER, [1, 1]),
    ];
    for form in [Form::Counted, Form::Group] {
        let bound = cut_beside(form, &[moved], &[(0, false, &ring)]);
        assert_middle_part_without_a_ring_curve(&bound);
    }

    let mut two_off = ring.to_vec();
    two_off.push((RIGHT, [1, 1]));
    for form in [Form::Counted, Form::Group] {
        let bound = cut_beside(form, &[moved], &[(0, false, &two_off)]);
        assert!(!bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    }
}

/// A rectangle in the middle part, between two lines that join it to `HOLE`.
const FRAME: [Segment; 6] = [
    (241, (9.0, 5.0), (9.5, 5.0)),
    (242, (9.0, 3.0), (11.0, 3.0)),
    (243, (11.0, 3.0), (11.0, 7.0)),
    (244, (11.0, 7.0), (9.0, 7.0)),
    (245, (9.0, 7.0), (9.0, 3.0)),
    (246, (10.5, 5.0), (11.0, 5.0)),
];
const HOLE: [Segment; 4] = [
    (251, (9.5, 4.0), (10.5, 4.0)),
    (252, (10.5, 4.0), (10.5, 6.0)),
    (253, (10.5, 6.0), (9.5, 6.0)),
    (254, (9.5, 6.0), (9.5, 4.0)),
];

fn cut_around(form: Form, hole: &[Segment]) -> Bound {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, SECOND]);
    segments.extend(FRAME);
    segments.extend(HOLE);
    let hole = hole
        .iter()
        .map(|(id, ..)| (*id, [1, 1]))
        .collect::<Vec<_>>();
    bind_with_work(
        &ProfileGeometryWork::new(),
        form,
        &segments,
        &[&RECTANGLE],
        &[(0, false, &MIDDLE_PART), (0, true, &hole)],
        (None, After::CutAround),
    )
}

#[test]
fn the_parts_around_a_stored_hole_that_touch_it_are_regions_of_the_profile() {
    for form in [Form::Counted, Form::Group] {
        let bound = cut_around(form, &HOLE);
        let holes = bound
            .regions()
            .iter()
            .map(|region| match region {
                SketchProfileRegion::Trimmed {
                    hole_boundaries, ..
                } => hole_boundaries.len(),
                SketchProfileRegion::Loops { .. } => panic!("trimmed: {region:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(holes.len(), 3);
        assert_eq!(holes.iter().sum::<usize>(), 1);
        assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    }
}

#[test]
fn changed_parts_inside_a_stored_hole_keep_the_native_pick() {
    for form in [Form::Counted, Form::Group] {
        assert!(is_native(&cut_around(form, &FRAME[1..5])));
        let mut open = HOLE.to_vec();
        open.push((LOST, (0.0, 0.0), (0.0, 0.0)));
        assert!(is_native(&cut_around(form, &open)));
    }
}

/// `RECTANGLE` with a line that divides it and that no ring names.
fn beside_a_lost_curve(form: Form, further: &[Segment], stored: Stored<'_>) -> Bound {
    let mut segments = RECTANGLE.to_vec();
    segments.push(DIVIDED);
    segments.extend(further);
    segments.extend(SQUARE.map(|(id, (u0, v0), (u1, v1))| (id, (u0 + 4.0, v0), (u1 + 4.0, v1))));
    bind_with_work(
        &ProfileGeometryWork::new(),
        form,
        &segments,
        &[],
        stored,
        (None, After::Nothing),
    )
}

/// The curves around the one region of `bound`, and the number of its holes.
fn sole_outline(bound: &Bound) -> (HashSet<SketchEntityId>, usize) {
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = bound.regions()
    else {
        panic!("one trimmed region: {:?}", bound.profile);
    };
    let curves = outer_boundary.iter().map(|use_| use_.entity.clone());
    (curves.collect(), hole_boundaries.len())
}

#[test]
fn a_ring_closes_without_a_lost_curve_beside_its_other_curves() {
    let sketch = neutral_sketch_id(&placement());
    let expected = [BOTTOM, RIGHT, TOP, LEFT]
        .map(|id| neutral_sketch_curve_id(&sketch, id, secondary(id)))
        .into_iter()
        .collect::<HashSet<_>>();
    let sides = [(BOTTOM, [1, 1]), (RIGHT, [1, 1]), (LEFT, [1, 1])];
    let tops: [&[Member]; 2] = [
        &[(TOP, [1, 1]), (LOST, [1, 1])],
        &[(TOP, [1, 3]), (TOP, [2, 3]), (LOST, [1, 1]), (TOP, [3, 3])],
    ];
    for form in [Form::Counted, Form::Group] {
        for top in tops {
            let ring = [&sides[..], top].concat();
            let bound = beside_a_lost_curve(form, &[], &[(0, false, &ring)]);
            assert_eq!(sole_outline(&bound), (expected.clone(), 0));
            assert!(bound.inferred);
            assert!(bound.holds(F3dLossCode::FeatureProfileRegionIdentitiesStale));
            assert!(!bound.holds(F3dLossCode::FeatureProfileRegionUnresolved));
        }
    }
}

#[test]
fn a_ring_that_needs_its_lost_curve_keeps_its_native_pick() {
    let rings: [&[Member]; 3] = [
        &[
            (BOTTOM, [1, 1]),
            (RIGHT, [1, 1]),
            (LEFT, [1, 1]),
            (LOST, [1, 1]),
        ],
        &[
            (BOTTOM, [1, 1]),
            (RIGHT, [1, 1]),
            (LEFT, [1, 1]),
            (TOP, [2, 3]),
            (LOST, [1, 1]),
        ],
        &[(LOST, [1, 1])],
    ];
    for form in [Form::Counted, Form::Group] {
        for ring in rings {
            assert!(is_native(&beside_a_lost_curve(
                form,
                &[],
                &[(0, false, ring)]
            )));
        }
    }
}

/// `AGAINST` runs from the end of `TOP` to its start.
#[test]
fn one_entry_of_each_edge_runs_with_a_ring_beside_a_lost_curve() {
    const AGAINST: u64 = 127;
    let further = [(AGAINST, (0.0, 10.0), (20.0, 10.0))];
    let mut ring = vec![
        (BOTTOM, [1, 1]),
        (RIGHT, [1, 1]),
        (AGAINST, [1, 1]),
        (LOST, [1, 1]),
        (LEFT, [1, 1]),
    ];
    for form in [Form::Counted, Form::Group] {
        assert!(is_native(&beside_a_lost_curve(
            form,
            &further,
            &[(0, false, &ring)]
        )));
    }
    ring.push((TOP, [1, 1]));
    for form in [Form::Counted, Form::Group] {
        let bound = beside_a_lost_curve(form, &further, &[(0, false, &ring)]);
        assert_eq!(bound.regions().len(), 1);
        assert!(bound.holds(F3dLossCode::FeatureProfileRegionIdentitiesStale));
    }
}

/// The transition shows the half of the area beside a divider that no ring
/// names.
#[test]
fn a_transition_that_shows_a_part_of_the_rings_leaves_their_area() {
    let members = [
        (BOTTOM, [1, 1]),
        (RIGHT, [1, 1]),
        (TOP, [1, 1]),
        (LEFT, [1, 1]),
        (LOST, [1, 1]),
    ];
    let bound = bind_with_work(
        &ProfileGeometryWork::new(),
        Form::Counted,
        &CAPPED_PART,
        &[&CAPPED_PART[..4]],
        &[(0, false, &members)],
        (Some(&[]), After::InsertedCap),
    );
    let (curves, holes) = sole_outline(&bound);
    let sketch = neutral_sketch_id(&placement());
    let expected = [BOTTOM, RIGHT, TOP, LEFT]
        .map(|id| neutral_sketch_curve_id(&sketch, id, secondary(id)))
        .into_iter()
        .collect::<HashSet<_>>();
    assert_eq!((curves, holes), (expected, 0));
    let loss = bound
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::FeatureProfileRegionIdentitiesStale.kind())
        .unwrap();
    assert!(loss.message.contains("stored transition"), "{loss:?}");
}

#[test]
fn a_hole_ring_closes_beside_a_lost_curve_or_keeps_the_native_pick() {
    let outer = [
        (BOTTOM, [1, 1]),
        (RIGHT, [1, 1]),
        (TOP, [1, 1]),
        (LEFT, [1, 1]),
    ];
    let mut hole = SQUARE.map(|(id, ..)| (id, [1, 1])).to_vec();
    hole.push((LOST, [1, 1]));
    for form in [Form::Counted, Form::Group] {
        let bound = beside_a_lost_curve(form, &[], &[(0, false, &outer), (0, true, &hole)]);
        assert_eq!(sole_outline(&bound).1, 1);
        let lost = [(LOST, [1, 1])];
        let bound = beside_a_lost_curve(form, &[], &[(0, false, &outer), (0, true, &lost)]);
        assert!(is_native(&bound));
    }
}
