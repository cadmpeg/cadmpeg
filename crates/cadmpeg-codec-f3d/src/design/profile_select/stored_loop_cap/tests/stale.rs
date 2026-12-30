// SPDX-License-Identifier: Apache-2.0

use super::super::super::cap_regions::compact::tests::prism_over;
use super::super::super::{EntitySelectionPathResolution, ScopedExtrudeProfileResolution};
use super::{divided_rectangle, xy_sketch, TOLERANCE};
use crate::design::extrude_travel::{ExtrudeTravel, TravelEnd, TravelSides, TravelStart};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::tests::placement;
use crate::design::profiles::PlanarProfileRef;
use crate::design::scope_members::Operands;
use crate::loss::F3dLossCode;
use crate::test_support::stream_sketch_curve;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
    DesignProfileRegionGroup,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

pub(super) fn group() -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
            paired_class_tag: "277".to_owned().try_into().unwrap(),
            ..crate::design::test_support::operand_group_draft(
                "stream:group".into(),
                7,
                9,
                crate::design::test_support::located_members(&[10, 11], 0),
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
                    DesignOperandRole::ROLE_0X5,
                ),
            )
        },
    )
    .unwrap()
}

pub(super) fn selection() -> DesignProfileCurveSelection {
    let mut selection = DesignProfileCurveSelection {
        id: "stream:selection".into(),
        scope_record_index: 7,
        group_record_index: 9,
        group_member_ordinal: 0,
        record_index: 10,
        byte_offset: 100,
        owner_text: "42".into(),
        owner_text_offset: 200,
        sketch_scope_record_index: 7,
        sketch_scope_offset: 300,
        scope_sketch_containers: Vec::new(),
        identity_record_offset: 500,
        identity_end_offset: 0,
        lost_reference_records: Vec::new(),
        groups: vec![DesignProfileRegionGroup {
            further: Vec::new(),
            region: vec![DesignProfileCurveLoop {
                outer: true,
                entries: [1, 2, 3, 4, 999]
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| DesignProfileCurveEntry {
                        primary_id: id,
                        secondary_id: 0,
                        primary_id_offset: 588 + u64::try_from(i).unwrap() * 40,
                        entry_fields: [0, 1, 1],
                        assumed_kind: None,
                    })
                    .collect(),
            }],
        }],
    };
    selection.identity_end_offset = selection.lists_end().unwrap();
    assert!(selection.valid_layout());
    assert!(!selection.compact_references());
    selection
}

fn join(length: f64, drafted: bool) -> TravelSides {
    TravelSides::One(TravelEnd::Distance { length, drafted })
}

fn select(
    mutate: impl FnOnce(&mut DesignProfileCurveSelection, &mut Vec<SketchCurveIdentity>),
    width: f64,
) -> Option<(PlanarProfileRef, Vec<F3dLossCode>)> {
    select_through(
        mutate,
        added(prism_over(width)),
        DesignExtrudeOperation::Join,
        &join(2.0, false),
    )
}

pub(in crate::design::profile_select) type Versioned =
    (AsmHistoricalTopology, Vec<AsmEntityVersion>);

pub(in crate::design::profile_select) fn added(
    after: AsmHistoricalTopology,
) -> (Versioned, Versioned) {
    (
        (AsmHistoricalTopology::default(), Vec::new()),
        (after, Vec::new()),
    )
}

pub(in crate::design::profile_select) fn cut() -> (Versioned, Versioned) {
    let versions = |faces: &[(i64, i64)]| {
        faces
            .iter()
            .map(|&(entity_ref, record_ref)| AsmEntityVersion {
                entity_ref,
                record_ref,
            })
            .collect::<Vec<_>>()
    };
    let before = prism_over(4.0);
    let mut after = prism_over(2.0);
    let offset = cadmpeg_ir::math::Vector3::new(2.0, 0.0, 0.0);
    for row in &mut after.point_positions {
        row.position = row.position.translated(offset, 1.0);
    }
    for row in &mut after.surface_planes {
        row.origin = row.origin.translated(offset, 1.0);
    }
    for row in &mut after.curve_axes {
        row.origin = row.origin.translated(offset, 1.0);
    }
    for face in &mut after.faces {
        if *face == 5 {
            *face = 6;
        }
    }
    for row in &mut after.face_surfaces {
        if row.entity == 5 {
            row.entity = 6;
        }
    }
    for row in &mut after.face_loops {
        if row.owner_ref == 5 {
            row.owner_ref = 6;
        }
    }
    (
        (
            before,
            versions(&[(0, 1), (1, 1), (2, 1), (3, 1), (4, 1), (5, 1)]),
        ),
        (
            after,
            versions(&[(0, 2), (1, 2), (2, 2), (3, 1), (4, 2), (6, 1)]),
        ),
    )
}

/// The history that goes from the first of `states` to the second one.
pub(in crate::design::profile_select) fn history_of(states: (Versioned, Versioned)) -> AsmHistory {
    let states = [(2, states.1), (1, states.0)]
        .into_iter()
        .map(|(state_id, (topology, versions))| {
            (
                AsmDeltaState {
                    id: format!("synthetic:test:state#{state_id}"),
                    parent: "synthetic:test:history#stale".into(),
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
    crate::test_support::history::history(
        "synthetic:test:history#stale".into(),
        0,
        None,
        false,
        states,
    )
}

fn select_through(
    mutate: impl FnOnce(&mut DesignProfileCurveSelection, &mut Vec<SketchCurveIdentity>),
    states: (Versioned, Versioned),
    operation: DesignExtrudeOperation,
    extent: &TravelSides,
) -> Option<(PlanarProfileRef, Vec<F3dLossCode>)> {
    let mut group = group();
    group
        .try_set_members(vec![cadmpeg_f3d_native::records::identity::Located {
            value: 10,
            offset: 0,
        }])
        .unwrap();
    let placements = [placement()];
    let mut sketch = xy_sketch();
    sketch.id = crate::record_ids::neutral_sketch_id(&placements[0]);
    let source_entities = divided_rectangle();
    let mut curves = source_entities
        .iter()
        .enumerate()
        .map(|(i, _)| {
            stream_sketch_curve(
                u32::try_from(i + 1).unwrap(),
                u64::try_from(i + 1).unwrap(),
                0,
            )
        })
        .collect::<Vec<_>>();
    let mut selection = selection();
    mutate(&mut selection, &mut curves);
    selection.identity_end_offset = selection.lists_end().unwrap();
    let entities = curves
        .iter()
        .map(|curve| {
            let shared = curves
                .iter()
                .filter(|other| {
                    other.primary_id == curve.primary_id && other.secondary_id == curve.secondary_id
                })
                .count()
                > 1;
            let id = if shared {
                cadmpeg_f3d_native::ids::neutral_sketch_record_id(&sketch.id, curve.record_index)
            } else {
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
                    &sketch.id,
                    curve.primary_id.get(),
                    curve.secondary_id,
                )
            };
            crate::design::sketches::SketchEntity::new(
                id,
                sketch.id.clone(),
                source_entities[usize::try_from(curve.primary_id.get() - 1).unwrap()]
                    .geometry
                    .clone(),
            )
        })
        .collect::<Vec<_>>();
    let history = history_of(states);
    let sketches = [sketch];
    let selections = [selection];
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let resolution = EntitySelectionPathResolution {
            operands: Operands::held(&[]),
            profile_curves: &selections,
            placements: &placements,
            curve_identities: &curves,
            sketches: &sketches,
            sketch_entities: &entities,
            spatial_sketches: &[],
            spatial_sketch_entities: &[],
        };
        super::super::resolve_stale(
            &group,
            &resolution,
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
                operation,
                reversed: Some(false),
                start: TravelStart::ProfilePlane,
                sides: extent.clone(),
            },
        )
    })
    .unwrap()
}

#[test]
fn surviving_typed_members_require_the_complete_certified_union_boundary() {
    let (selected, losses) = select(|_, _| {}, 2.0).expect("certified union");
    assert_eq!(
        losses,
        vec![F3dLossCode::FeatureProfileRegionIdentitiesStale]
    );
    let PlanarProfileRef::SketchRegions { regions, .. } = selected else {
        panic!("trimmed regions")
    };
    assert_eq!(regions.len(), 2);
    assert!(select(|_, _| {}, 1.0).is_none());
}

#[test]
fn several_live_records_for_one_identity_keep_the_selection_native() {
    assert!(select(|_, curves| curves.push(stream_sketch_curve(99, 1, 0)), 2.0).is_none());
}

#[test]
fn a_missing_hole_keeps_the_selection_native() {
    assert!(select(
        |selection, _| {
            selection.groups[0].region.push(DesignProfileCurveLoop {
                outer: false,
                entries: vec![DesignProfileCurveEntry {
                    primary_id: 998,
                    secondary_id: 0,
                    primary_id_offset: 793,
                    entry_fields: [0, 1, 1],
                    assumed_kind: None,
                }],
            });
        },
        2.0
    )
    .is_none());
}

#[test]
fn surviving_typed_members_certify_a_new_body_and_a_cut() {
    for (states, operation) in [
        (added(prism_over(2.0)), DesignExtrudeOperation::NewBody),
        (cut(), DesignExtrudeOperation::Cut),
    ] {
        let (selected, losses) = select_through(|_, _| {}, states, operation, &join(2.0, false))
            .unwrap_or_else(|| panic!("{operation:?} certifies the union"));
        assert_eq!(
            losses,
            vec![F3dLossCode::FeatureProfileRegionIdentitiesStale]
        );
        let PlanarProfileRef::SketchRegions { regions, .. } = selected else {
            panic!("trimmed regions")
        };
        assert_eq!(regions.len(), 2);
    }
}
