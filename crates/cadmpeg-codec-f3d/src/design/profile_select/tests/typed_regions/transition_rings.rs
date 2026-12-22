// SPDX-License-Identifier: Apache-2.0
//! Region selections whose Extrude also has a group that shows whole loops.

use super::*;
use crate::design::profile_select::{
    bind_extrude_profile_selections, ExtrudeBindInputs, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use crate::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

const BOTTOM: u64 = 103;
const RIGHT: u64 = 106;
const TOP: u64 = 109;
const LEFT: u64 = 112;
const DIVIDER: u64 = 115;
const UNLISTED: u64 = 118;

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

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Bound {
    fn holds(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }
}

/// Bind an Extrude that stores one region of `members` in a Sketch of
/// `segments`.
fn bind(segments: &[Segment], members: &[Member]) -> Bound {
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = (1..)
        .zip(segments)
        .map(|(record, (id, ..))| curve(record, *id, secondary(*id)))
        .collect::<Vec<_>>();
    let entities = segments
        .iter()
        .map(|(id, start, end)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
                sketch_id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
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
        profiles: vec![RECTANGLE
            .iter()
            .map(|(id, ..)| SketchEntityUse {
                entity: neutral_sketch_curve_id(&sketch_id, *id, secondary(*id)),
                reversed: false,
            })
            .collect()],
    }];
    let members = members
        .iter()
        .map(|(id, [piece, pieces])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id,
                "curve_primary_id_offset": 4,
                "incidence_words": [0, secondary(*id), 0, 0, piece, pieces, 0, 0],
                "incidence_words_offset": 8,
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
            "regions": [{"member_count_offset": 340, "members": members}],
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    let scope = DesignParameterScope::empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..Default::default()
        })),
        7,
    );
    let selection_groups = [DesignExtrudeSelectionGroup::try_from(selection_group()).unwrap()];
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)),
    );
    let losses = crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &selection_groups,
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
                    histories: &[],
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

/// The unlisted line leaves the stored ring without a face of the Sketch. The
/// ring states the picked part, and the whole loop is another area.
#[test]
fn a_closed_ring_replaces_the_whole_loop_of_the_transition() {
    let mut segments = RECTANGLE.to_vec();
    segments.extend([DIVIDED, ACROSS]);
    let bound = bind(&segments, &LEFT_PART);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("regions: {:?}", bound.losses);
    };
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = regions.as_slice() else {
        panic!("one trimmed region");
    };
    let divider = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), DIVIDER, 0);
    assert!(outer_boundary.iter().any(|use_| use_.entity == divider));
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
    assert!(!bound.inferred);
}

/// The Sketch lost the divider, and the loop holds every other stored curve.
#[test]
fn a_whole_loop_that_no_stored_curve_contradicts_is_an_assumption() {
    let bound = bind(&RECTANGLE, &LEFT_PART);
    let ProfileRef::Planar(PlanarProfileRef::SketchProfiles { profiles, .. }) = &bound.profile
    else {
        panic!("the loop of the Sketch: {:?}", bound.losses);
    };
    assert_eq!(profiles.as_ref(), [0]);
    assert!(bound.holds(F3dLossCode::FeatureProfileTransitionRegionAssumed));
    assert!(bound.inferred);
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
