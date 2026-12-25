// SPDX-License-Identifier: Apache-2.0
//! Stored rings with members of kind 0 that state no region, and the caps of
//! the transition.

use super::*;
use crate::design::extrude_travel::TravelSides;
use crate::design::profile_select::cap_regions::compact::tests::prism_over;
use crate::design::profile_select::{
    bind_extrude_profile_selections, ExtrudeBindInputs, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

type SketchPoint = (f64, f64);

const MOVED: u64 = 118;

/// A rectangle of 4 by 1, its divider, and a line that was moved away from it.
const SEGMENTS: [(u64, SketchPoint, SketchPoint); 6] = [
    (103, (0.0, 0.0), (4.0, 0.0)),
    (106, (4.0, 0.0), (4.0, 1.0)),
    (109, (4.0, 1.0), (0.0, 1.0)),
    (112, (0.0, 1.0), (0.0, 0.0)),
    (115, (2.0, 0.0), (2.0, 1.0)),
    (MOVED, (6.0, 0.0), (6.0, 1.0)),
];

/// A new body of length 2 over the part left of the divider. Its scope stores
/// one ring of members of `kind`, which also names the moved line.
fn scope(kind: u32) -> DesignParameterScope {
    let members = [103, 115, 109, 112, MOVED].map(|id| {
        json!({
            "kind": kind, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
            "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
        })
    });
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": [{
                "region_ordinal": 0, "hole": false, "member_count_offset": 340,
                "members": members.to_vec(),
            }],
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

/// The profile of [`scope`], whether it is inferred, and the losses.
fn bind(kind: u32) -> (ProfileRef, bool, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = (1..)
        .zip(&SEGMENTS)
        .map(|(record, (id, ..))| stream_sketch_curve(record, *id, 0))
        .collect::<Vec<_>>();
    let entities = SEGMENTS.map(|(id, start, end)| {
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, id, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        )
    });
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![entities[..4]
            .iter()
            .map(|entity| SketchEntityUse {
                entity: entity.id().clone(),
                reversed: false,
            })
            .collect()],
    }];
    let mut after = crate::test_support::history::linked_state(2, Some(1));
    after.1 = Some(prism_over(2.0));
    let histories = [crate::test_support::history::history(
        "stream:history".into(),
        0,
        None,
        false,
        vec![after, crate::test_support::history::linked_state(1, None)],
    )];
    let scope = scope(kind);
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)),
    );
    extrusion.travel.sides = TravelSides::One(crate::test_support::extrusion::distance(2.0));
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
                    linear_tolerance: 1.0e-6,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
        )
    })
    .unwrap();
    (extrusion.profile, extrusion.inferred, losses)
}

#[test]
fn the_caps_of_the_transition_state_the_profile_of_open_rings_of_kind_zero() {
    let (profile, inferred, losses) = bind(0);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("regions: {profile:?} {losses:?}");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one region: {regions:?}");
    };
    assert!(hole_boundaries.is_empty());
    let sketch = neutral_sketch_id(&placement());
    let around = outer_boundary
        .iter()
        .map(|use_| use_.entity.clone())
        .collect::<HashSet<_>>();
    let left = [103, 115, 109, 112].map(|id| neutral_sketch_curve_id(&sketch, id, 0));
    assert_eq!(around, HashSet::from(left));
    assert!(inferred);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileTransitionRegionAssumed.kind()
    );
}

#[test]
fn open_rings_of_the_other_kinds_stay_native() {
    for kind in [2, 3] {
        let (profile, _, losses) = bind(kind);
        assert!(matches!(
            profile,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ));
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureProfileRegionUnresolved.kind()
        );
    }
}
