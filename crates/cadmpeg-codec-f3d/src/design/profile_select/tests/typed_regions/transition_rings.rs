// SPDX-License-Identifier: Apache-2.0
//! Region selections whose Extrude also has a group that shows whole loops.

use super::*;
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
use crate::records::topology::entity_selection::DesignProfileRegionGroup;
use crate::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroupWire, DesignExtrudeSelectionMemberDraft,
};
use crate::test_support::history::plane_faces;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
const DIVIDER: u64 = 115;
const UNLISTED: u64 = 118;
/// A curve that is construction geometry.
const CONSTRUCTION: u64 = 121;

type Segment = (u64, (f64, f64), (f64, f64));
/// A stored curve: its identity, its piece and the number of its pieces.
type Member = (u64, [u32; 2]);

/// The transition reading applies to a selection with a secondary identity.
fn secondary(primary: u64) -> u64 {
    if primary == LEFT {
        90
    } else {
        0
    }
}

/// A rectangle of 20 by 10, counterclockwise. It is the one loop of the
/// Sketch.
const RECTANGLE: [Segment; 4] = [
    (BOTTOM, (0.0, 0.0), (20.0, 0.0)),
    (RIGHT, (20.0, 0.0), (20.0, 10.0)),
    (TOP, (20.0, 10.0), (0.0, 10.0)),
    (LEFT, (0.0, 10.0), (0.0, 0.0)),
];
const DIVIDED: Segment = (DIVIDER, (8.0, 0.0), (8.0, 10.0));
/// A line across the part left of the divider.
const ACROSS: Segment = (UNLISTED, (0.0, 5.0), (8.0, 5.0));

/// The part left of the divider, with the pieces that it makes.
const LEFT_PART: [Member; 4] = [
    (BOTTOM, [1, 2]),
    (DIVIDER, [1, 1]),
    (TOP, [2, 2]),
    (LEFT, [1, 1]),
];

/// A square inside the rectangle.
const SQUARE: [Segment; 4] = [
    (201, (8.0, 3.0), (12.0, 3.0)),
    (202, (12.0, 3.0), (12.0, 7.0)),
    (203, (12.0, 7.0), (8.0, 7.0)),
    (204, (8.0, 7.0), (8.0, 3.0)),
];

/// How the scope stores its profile.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// The counted regions of the sketch-profile operand.
    Counted,
    /// The same regions with members of kind 0.
    CountedKindZero,
    /// A profile group with one curve selection.
    Group,
}

/// What the state after the Extrude holds.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Nothing,
    /// The cap of [`CAPPED_PART`]. The state before the Extrude is absent.
    Cap,
    /// The same cap, which the transition from an empty state inserts.
    InsertedCap,
    /// The same, with a face over the other part of the rectangle that lies
    /// beyond the length of the Extrude.
    InsertedCapBelowAFace,
    /// The cap alone, beyond the length of the Extrude.
    InsertedCapBeyondTheLength,
}

/// The stored loops of a selection, each with its region and whether it is a
/// hole. Every loop of the Sketch is counterclockwise, so a hole traverses its
/// curves against their direction.
type Stored<'a> = &'a [(u32, bool, &'a [Member])];

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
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

/// Bind an Extrude that stores one region of `members` in a Sketch of
/// `segments`.
fn bind(segments: &[Segment], members: &[Member]) -> Bound {
    bind_form(
        Form::Counted,
        segments,
        &[&RECTANGLE],
        &[(0, false, members)],
        &[],
    )
}

/// Bind an Extrude whose scope stores the loops `stored` in a Sketch of
/// `segments` with the given loops. The members of its selection group name
/// the curves `picks`.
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

/// [`bind_form`] with the work budget that the profiles of the design share.
/// Without `picks` the scope has no selection group.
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
        .map(|(record, (id, ..))| stream_sketch_curve(record, *id, secondary(*id)))
        .collect::<Vec<_>>();
    let entities = segments
        .iter()
        .map(|(id, start, end)| {
            let mut entity = SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
                sketch_id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            );
            entity.construction = *id == CONSTRUCTION;
            entity
        })
        .collect::<Vec<_>>();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: loops
            .iter()
            .map(|segments| {
                segments
                    .iter()
                    .map(|(id, ..)| SketchEntityUse {
                        entity: neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
                        reversed: false,
                    })
                    .collect()
            })
            .collect(),
    }];
    let kind = if form == Form::CountedKindZero { 0 } else { 3 };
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
    let mut scope = DesignParameterScope::empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: (form != Form::Group).then_some(operand),
            ..Default::default()
        })),
        7,
    );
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
        let part = |left, right| vec![vec![(left, 0.0), (right, 0.0), (right, 3.0), (left, 3.0)]];
        let topology = match after {
            After::InsertedCapBelowAFace => {
                plane_faces(&[(1, 1.0, part(0.0, 2.0)), (2, 5.0, part(2.0, 4.0))])
            }
            After::InsertedCapBeyondTheLength => plane_faces(&[(1, 5.0, part(0.0, 2.0))]),
            After::Nothing | After::Cap | After::InsertedCap => {
                let mut topology = AsmHistoricalTopology::default();
                rectangle_cap(&mut topology, 100, 0.0, 2.0);
                topology
            }
        };
        let inserted = after != After::Cap;
        let mut state = crate::test_support::history::linked_state(2, inserted.then_some(1));
        state.1 = Some(topology);
        let mut states = vec![state];
        if inserted {
            states.push(crate::test_support::history::linked_state(1, None));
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
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)),
    );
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
                    groups: &groups,
                    operands: &[],
                    profile_curves: &selections,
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
    }
}

/// The profile group of the scope and its one curve selection of the regions
/// `stored`.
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
                further: Vec::new(),
            }
        })
        .collect();
    selection.identity_end_offset = selection.lists_end().unwrap();
    (group, selection)
}

/// Member `ordinal` of the selection group. It names the curve `primary_id`.
fn pick(ordinal: u32, primary_id: u64) -> DesignExtrudeSelectionMember {
    let record_index = 20 + ordinal;
    let guid = |text: &str| {
        crate::records::mesh::DesignRelaxedGuidText::try_from(text.to_owned()).unwrap()
    };
    DesignExtrudeSelectionMember::try_new(DesignExtrudeSelectionMemberDraft {
        id: format!("stream:selection-member#{record_index}"),
        group_record_index: 19,
        group_member_ordinal: ordinal,
        record_index,
        byte_offset: 0,
        class_tag: crate::records::references::DesignClassTag::try_from("278".to_owned()).unwrap(),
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

/// A group whose one member names no curve. The one loop of the Sketch then
/// stands for the profile.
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

/// Two stored regions with the ring of one part. The union of Sketch faces
/// reads one exterior ring, so the transition is compared with the rings.
const PART_TWICE: Stored<'static> = &[(0, false, &LEFT_PART), (1, false, &LEFT_PART)];

/// The unlisted line leaves the stored ring without a face of the Sketch. The
/// ring states the picked part, and the whole loop is another area.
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

/// The profiles before this one can spend the shared budget. The stored rings
/// have their own, so the comparison stays the same.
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

/// The stored rings contradict the whole loop. When their own budget ends
/// before they are read, the regions of the transition stay.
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

/// The part of a rectangle of 4 by 3 left of its divider.
const CAPPED_PART: [Segment; 6] = [
    (BOTTOM, (0.0, 0.0), (4.0, 0.0)),
    (RIGHT, (4.0, 0.0), (4.0, 3.0)),
    (TOP, (4.0, 3.0), (0.0, 3.0)),
    (LEFT, (0.0, 3.0), (0.0, 0.0)),
    (DIVIDER, (2.0, 0.0), (2.0, 3.0)),
    (UNLISTED, (0.0, 1.5), (2.0, 1.5)),
];

/// A lost curve keeps the ring of the picked part open. The cap of the state
/// after the Extrude selects a part when nothing shows other regions. When a
/// group shows a whole loop that the ring contradicts, the pick stays native.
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

/// The transition shows the picked part, and one of its lines is too short for
/// a neutral region. The cap states the same part, so the profile stays a
/// native pick, and its loss names that cause in place of an assumption.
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

    // The part has a neutral region without the short line.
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

/// A Boolean can insert a face of a target body beyond the end of the Extrude.
/// The cap at the end shows the picked part, not the face farther away. A cap
/// alone shows it at each height: the Sketch can have moved since.
#[test]
fn a_face_beyond_the_length_of_the_extrude_is_no_cap_beside_one_within_it() {
    let mut members = LEFT_PART.to_vec();
    members.push((301, [1, 1]));
    let regions = [
        After::InsertedCap,
        After::InsertedCapBelowAFace,
        After::InsertedCapBeyondTheLength,
    ]
    .map(|after| {
        let bound = bind_with_work(
            &ProfileGeometryWork::new(),
            Form::Counted,
            &CAPPED_PART,
            &[&CAPPED_PART[..4]],
            &[(0, false, &members)],
            (Some(&[]), after),
        );
        assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
        bound.regions().to_vec()
    });
    let [near, below, beyond] = regions;
    assert_eq!(near, below);
    assert_eq!(near, beyond);
}

/// The cap shows the left one of three parts, and a lost curve keeps its ring
/// open. The ring of the right part closes. The ring of the middle part closes
/// against the flag of one line, and every line around it is also around one of
/// the other two parts.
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

/// The Sketch lost the divider, and the loop holds every other stored curve.
#[test]
fn a_whole_loop_that_no_stored_curve_contradicts_is_an_assumption() {
    let bound = bind(&RECTANGLE, &LEFT_PART);
    assert_eq!(
        bound.regions(),
        [SketchProfileRegion::loops(0, Vec::new()).unwrap()]
    );
    assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    assert!(bound.inferred);
}

/// The transition shows a loop by its index. Another loop of the Sketch lies
/// apart from it or shares a side with it.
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

/// The stored ring names a line that crosses the loop, and a lost curve keeps
/// it open.
#[test]
fn a_whole_loop_without_a_stored_curve_stays_native_with_a_loss() {
    let mut segments = RECTANGLE.to_vec();
    segments.push(DIVIDED);
    let mut members = LEFT_PART.to_vec();
    members.push((UNLISTED, [1, 1]));
    let bound = bind(&segments, &members);
    assert!(matches!(
        &bound.profile,
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. } | PlanarProfileRef::Native(_))
    ));
    assert!(bound.holds(F3dLossCode::FeatureProfileRegionUnresolved));
}

/// The stored ring holds each side in the direction of its line. In a loop
/// that runs clockwise the picked area is then outside the loop.
#[test]
fn a_whole_loop_on_the_other_side_of_the_stored_curves_stays_native() {
    let clockwise = [
        (LEFT, (0.0, 0.0), (0.0, 10.0)),
        (TOP, (0.0, 10.0), (20.0, 10.0)),
        (RIGHT, (20.0, 10.0), (20.0, 0.0)),
        (BOTTOM, (20.0, 0.0), (0.0, 0.0)),
    ];
    for form in [Form::Counted, Form::Group] {
        for (segments, assumed) in [(&RECTANGLE, true), (&clockwise, false)] {
            let bound = bind_form(form, segments, &[segments], &[(0, false, &LEFT_PART)], &[]);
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

/// One ring without a secondary identity is compared with the transition when
/// its members have kind 0.
#[test]
fn an_open_ring_of_kind_zero_is_compared_with_the_transition() {
    for (form, assumed) in [(Form::CountedKindZero, true), (Form::Counted, false)] {
        let bound = bind_form(
            form,
            &RECTANGLE,
            &[&RECTANGLE],
            &[(0, false, &LEFT_PART[..3])],
            &[],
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

/// A stored curve that is construction geometry now, or that was moved away
/// from its ring, bounds no profile. The whole loop holds every other one.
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

/// A ring that lost a curve cannot show which of its curves was moved away.
/// Construction geometry bounds no profile in such a ring too, and another
/// line that crosses the loop contradicts it.
#[test]
fn a_construction_curve_of_a_ring_that_lost_a_curve_contradicts_no_whole_loop() {
    for (id, assumed) in [(CONSTRUCTION, true), (UNLISTED, false)] {
        let mut segments = RECTANGLE.to_vec();
        segments.push((id, (8.0, 0.0), (8.0, 10.0)));
        let mut members = LEFT_PART.to_vec();
        members.push((id, [1, 1]));
        for form in [Form::Counted, Form::Group] {
            let bound = bind_form(form, &segments, &[&RECTANGLE], &[(0, false, &members)], &[]);
            assert_eq!(
                bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed),
                assumed,
                "{id} {:?}",
                bound.losses
            );
            assert_eq!(
                bound.holds(F3dLossCode::FeatureProfileRegionUnresolved),
                !assumed,
                "{id} {:?}",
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

/// Bind two stored regions that are both the rectangle without the square. A
/// line of no ring divides that area. The selection group names `picks`.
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

/// The transition shows both loops, so it also covers the square, and every
/// curve around it is stored.
#[test]
fn closed_rings_replace_a_transition_that_also_covers_their_hole() {
    let bound = bind_with_hole(&[BOTTOM, SQUARE[0].0]);
    assert_eq!(
        bound.regions(),
        [SketchProfileRegion::loops(0, vec![1]).unwrap()]
    );
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
}

/// The rings of a profile group meet the conditions of a counted selection.
#[test]
fn the_open_rings_of_a_profile_group_can_contradict_a_whole_loop() {
    let bound = bind_form(
        Form::Group,
        &RECTANGLE,
        &[&RECTANGLE],
        &[(0, false, &LEFT_PART)],
        &[],
    );
    assert_eq!(
        bound.regions(),
        [SketchProfileRegion::loops(0, Vec::new()).unwrap()]
    );
    assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));

    let mut segments = RECTANGLE.to_vec();
    segments.push(DIVIDED);
    let mut members = LEFT_PART.to_vec();
    members.push((UNLISTED, [1, 1]));
    let bound = bind_form(
        Form::Group,
        &segments,
        &[&RECTANGLE],
        &[(0, false, &members)],
        &[],
    );
    assert!(!matches!(
        &bound.profile,
        ProfileRef::Planar(
            PlanarProfileRef::SketchProfiles { .. } | PlanarProfileRef::SketchRegions { .. }
        )
    ));
    assert!(!bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    assert!(bound.holds(F3dLossCode::FeatureProfileRegionUnresolved));
}

/// The transition shows the rectangle. The profile states the square as its
/// hole, because an index of a loop states no hole.
#[test]
fn a_whole_loop_that_agrees_with_closed_rings_states_their_hole() {
    let bound = bind_with_hole(&[BOTTOM]);
    assert_eq!(
        bound.regions(),
        [SketchProfileRegion::loops(0, vec![1]).unwrap()]
    );
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
}

/// One stored region lost a curve and the transition shows it. The other one
/// closes and is not shown.
#[test]
fn a_closed_region_that_is_not_shown_joins_an_open_one() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend(SQUARE.map(|(id, start, end)| {
        let right = |(u, v): (f64, f64)| (u + 30.0, v);
        (id, right(start), right(end))
    }));
    // A line across the square leaves it no face of the Sketch.
    segments.push((UNLISTED, (38.0, 5.0), (42.0, 5.0)));
    let square = SQUARE.map(|(id, ..)| (id, [1, 1]));
    for form in [Form::Counted, Form::Group] {
        let bound = bind_form(
            form,
            &segments,
            &[&RECTANGLE],
            &[(0, false, &LEFT_PART), (1, false, &square)],
            &[],
        );
        let [SketchProfileRegion::Loops { .. }, SketchProfileRegion::Trimmed { outer_boundary, .. }] =
            bound.regions()
        else {
            panic!("the loop and the square: {:?}", bound.profile);
        };
        assert_eq!(outer_boundary.as_slice().len(), 4);
        assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    }
}

/// An unlisted square lies inside the rectangle. A lost curve of the exterior
/// ring leaves it a division of the area; a lost hole ring makes it the hole.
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

/// The transition shows the stored hole of an open ring, or the unlisted loop
/// that stands for a lost one, as a loop of its own.
#[test]
fn a_shown_hole_of_an_open_ring_stays_out_of_the_profile() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend(SQUARE);
    let outer = RECTANGLE.map(|(id, ..)| (id, [1, 1]));
    let held = SQUARE.map(|(id, ..)| (id, [1, 1]));
    let lost = [(DIVIDER, [1, 1])];
    for form in [Form::Counted, Form::Group] {
        for stored in [
            [(0, false, &LEFT_PART[..]), (0, true, &held[..])],
            [(0, false, &outer[..]), (0, true, &lost[..])],
        ] {
            let bound = bind_form(
                form,
                &segments,
                &[&RECTANGLE, &SQUARE],
                &stored,
                &[BOTTOM, SQUARE[0].0],
            );
            assert_eq!(
                bound.regions(),
                [SketchProfileRegion::loops(0, vec![1]).unwrap()]
            );
            assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
            assert!(!bound.holds(F3dLossCode::FeatureProfileRegionDivisionAssumed));
        }
    }
}

/// Two selected regions share a ring, as the hole of the one and around the
/// other. The Sketch lost the whole ring or one curve of it, and holds a square
/// in its place.
#[test]
fn a_picked_region_inside_an_open_region_stays_in_the_profile() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend(SQUARE);
    let outer = RECTANGLE.map(|(id, ..)| (id, [1, 1]));
    let lost = [(DIVIDER, [1, 1])];
    let mut open = SQUARE.map(|(id, ..)| (id, [1, 1]));
    open[3].0 = DIVIDER;
    let whole = |outer, holes| SketchProfileRegion::loops(outer, holes).unwrap();
    let both = [whole(0, vec![1]), whole(1, Vec::new())];
    for form in [Form::Counted, Form::Group] {
        for picks in [&[BOTTOM][..], &[BOTTOM, SQUARE[0].0]] {
            for (ring, divided) in [(&lost[..], true), (&open[..], false)] {
                let bound = bind_form(
                    form,
                    &segments,
                    &[&RECTANGLE, &SQUARE],
                    &[(0, false, &outer), (0, true, ring), (1, false, ring)],
                    picks,
                );
                assert_eq!(bound.regions(), both);
                assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
                assert_eq!(
                    bound.holds(F3dLossCode::FeatureProfileRegionDivisionAssumed),
                    divided
                );
            }
        }
    }
}
