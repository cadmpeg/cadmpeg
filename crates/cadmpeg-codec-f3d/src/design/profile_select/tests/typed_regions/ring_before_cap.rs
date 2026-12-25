// SPDX-License-Identifier: Apache-2.0
//! Stored rings of an Extrude whose later state has a cap on the same area.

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
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::loss::LossNote;

pub(super) type SketchPoint = (f64, f64);

/// A rectangle of 4 by 3, its divider, and a line across the part left of the
/// divider that no ring names.
pub(super) const SEGMENTS: [(u64, SketchPoint, SketchPoint); 6] = [
    (103, (0.0, 0.0), (4.0, 0.0)),
    (106, (4.0, 0.0), (4.0, 3.0)),
    (109, (4.0, 3.0), (0.0, 3.0)),
    (112, (0.0, 3.0), (0.0, 0.0)),
    (115, (2.0, 0.0), (2.0, 3.0)),
    (118, (0.0, 1.5), (2.0, 1.5)),
];

/// A member of a stored ring: its curve, its traversal flag, its piece, and the
/// number of pieces of its curve.
pub(super) type Member = (u64, u32, [u32; 2]);

/// The curves around the part left of the divider.
const LEFT_PART: [Member; 4] = [
    (103, 0, [1, 2]),
    (115, 0, [1, 1]),
    (109, 0, [2, 2]),
    (112, 0, [1, 1]),
];

/// The scope stores `ring` for two regions, so no reading of one exterior ring
/// in the complete Sketch takes it.
fn scope(ring: &[Member]) -> DesignParameterScope {
    let members = ring
        .iter()
        .map(|&(id, reversed, [piece, pieces])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, reversed, piece, pieces, 0, 0],
                "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    let regions = [0, 1].map(|region| {
        json!({
            "region_ordinal": region, "hole": false, "member_count_offset": 340,
            "members": members.clone(),
        })
    });
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": regions.to_vec(),
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    let mut scope = DesignParameterScope::empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..Default::default()
        })),
        7,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.previous_history_state_id_offset = Some(78);
        })
        .unwrap();
    scope
}

/// The bound profile and its losses.
pub(super) struct Bound {
    pub(super) profile: ProfileRef,
    pub(super) inferred: bool,
    pub(super) losses: Vec<LossNote>,
}

/// Bind an Extrude that stores `ring` in a Sketch of `shapes`, of which
/// `profile` is the profile loop. With `cap` the state after it has a cap on
/// the left half of a rectangle of 4 by 3.
pub(super) fn bind(
    shapes: &[(u64, SketchGeometry)],
    profile: &[u64],
    ring: &[Member],
    cap: bool,
) -> Bound {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = (1..)
        .zip(shapes)
        .map(|(record, (id, _))| stream_sketch_curve(record, *id, 0))
        .collect::<Vec<_>>();
    let entities = shapes
        .iter()
        .map(|(id, geometry)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, *id, 0),
                sketch_id.clone(),
                geometry.clone(),
            )
        })
        .collect::<Vec<_>>();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![profile
            .iter()
            .map(|id| SketchEntityUse {
                entity: neutral_sketch_curve_id(&sketch_id, *id, 0),
                reversed: false,
            })
            .collect()],
    }];
    let mut topology = AsmHistoricalTopology::default();
    if cap {
        rectangle_cap(&mut topology, 100, 0.0, 2.0);
    }
    let mut state = crate::test_support::history::linked_state(2, None);
    state.1 = Some(topology);
    let histories = [crate::test_support::history::history(
        "stream:history".into(),
        0,
        None,
        false,
        vec![state],
    )];
    let scope = scope(ring);
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)),
    );
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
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
                    profile_work: &work,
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

pub(super) fn line(start: SketchPoint, end: SketchPoint) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

/// The rings state the picked area, so the cap does not divide it and adds no
/// assumption.
#[test]
fn a_closed_ring_comes_before_the_cap_of_the_state_after_it() {
    let shapes = SEGMENTS.map(|(id, start, end)| (id, line(start, end)));
    let bound = bind(&shapes, &[103, 106, 109, 112], &LEFT_PART, true);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("regions: {:?} {:?}", bound.profile, bound.losses);
    };
    assert!(matches!(
        regions.as_slice(),
        [SketchProfileRegion::Trimmed { .. }]
    ));
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
}

/// The flag of the divider runs against the ring.
#[test]
fn a_ring_against_the_flag_of_a_line_comes_after_the_cap_with_a_loss() {
    let shapes = SEGMENTS.map(|(id, start, end)| (id, line(start, end)));
    let mut ring = LEFT_PART;
    ring[1].1 = 1;
    let direction = F3dLossCode::FeatureProfileLineDirectionAssumed.kind();
    let bound = bind(&shapes, &[103, 106, 109, 112], &ring, false);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("regions: {:?} {:?}", bound.profile, bound.losses);
    };
    assert_eq!(regions.len(), 1);
    assert!(bound.inferred);
    let codes = bound
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(codes, std::slice::from_ref(&direction));

    let bound = bind(&shapes, &[103, 106, 109, 112], &ring, true);
    assert!(bound
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileAfterStateCapAssumed.kind()));
    assert!(bound.losses.iter().all(|loss| loss.code != direction));
}

/// The ring also names a line that was moved away after the pick.
#[test]
fn a_ring_with_a_changed_curve_is_read_with_a_loss() {
    let mut shapes = SEGMENTS
        .map(|(id, start, end)| (id, line(start, end)))
        .to_vec();
    shapes.push((121, line((0.0, -5.0), (4.0, -5.0))));
    let mut ring = LEFT_PART.to_vec();
    ring.push((121, 0, [1, 3]));
    let bound = bind(&shapes, &[103, 106, 109, 112], &ring, false);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("regions: {:?} {:?}", bound.profile, bound.losses);
    };
    assert_eq!(regions.len(), 1);
    assert!(bound.inferred);
    let codes = bound
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [F3dLossCode::FeatureProfileChangedCurveAssumed.kind()]
    );
}
