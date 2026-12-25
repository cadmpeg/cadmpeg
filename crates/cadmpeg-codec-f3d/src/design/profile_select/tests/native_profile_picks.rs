// SPDX-License-Identifier: Apache-2.0
//! Loft section and sheet-metal Face profile selections that resolve to the
//! regions of their Sketch, and the loss of one that stays a native pick.

use super::super::{
    bind_face_source_profiles, bind_loft_and_revolve_sketch_selections, curve_group_reason,
    BoundSketchSelections, SketchCurveSelectionResolution, SketchProfileResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use crate::ids::{native_stream, neutral_sketch_curve_id};
use crate::loss::F3dLossCode;
use crate::record_ids::neutral_sketch_id;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::entity_selection::DesignProfileCurveSelection;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceSourceGroup;
use crate::test_support::stream_sketch_curve;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

/// Member rings of the circles with curve identities 11 and 12 that state no
/// hole, so that only the curve arrangement places 12 inside 11.
const ANNULUS: &[(u64, u64, bool)] = &[(11, 0, true), (12, 0, true)];

/// The same rings with 12 flagged as the hole of 11.
const FLAGGED_ANNULUS: &[(u64, u64, bool)] = &[(11, 0, true), (12, 0, false)];

/// The incidence words of a member whose curve bounds its region once.
const ONCE: [u32; 3] = [0, 1, 1];

/// The neutral records of the Sketch of each operand: circles of radius 9 and
/// 2 about one center, so that the radius-2 loop is a hole of the other.
struct Circles {
    placements: Vec<DesignSketchPlacement>,
    sketches: Vec<Sketch>,
    entities: Vec<SketchEntity>,
    curves: Vec<SketchCurveIdentity>,
}

impl Circles {
    fn new(count: u32) -> Self {
        let mut held = Self {
            placements: Vec::new(),
            sketches: Vec::new(),
            entities: Vec::new(),
            curves: Vec::new(),
        };
        for owner in (0..count).map(|ordinal| 172 + ordinal) {
            let placement = DesignSketchPlacement {
                display_name: None,
                frame: crate::records::sketch_placement::DesignSketchFrame::new(
                    0,
                    crate::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
                )
                .unwrap(),
                id: format!("{STREAM}:placement#{owner}"),
                scope_record_index: Some(7),
                entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{owner}"))
                    .unwrap(),
                visibility: None,
                class_tag: crate::records::references::DesignClassTag::try_from("277".to_owned())
                    .unwrap(),
                record_index: owner,
                paired_class_tag: crate::records::references::DesignClassTag::try_from(
                    "277".to_owned(),
                )
                .unwrap(),
            };
            let sketch = neutral_sketch_id(&placement);
            let mut profiles = Vec::new();
            for (primary, secondary, radius) in [(11, 115, 9.0), (12, 116, 2.0)] {
                let entity = SketchEntity::new(
                    neutral_sketch_curve_id(&sketch, primary, secondary),
                    sketch.clone(),
                    SketchGeometry::circle(
                        cadmpeg_ir::math::Point2::new(0.0, 0.0),
                        cadmpeg_ir::scalar::Length::new(radius).unwrap(),
                    )
                    .unwrap(),
                );
                profiles.push(vec![SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                }]);
                let record = owner * 10 + u32::try_from(primary).unwrap();
                let mut curve = stream_sketch_curve(record, primary, secondary);
                curve.id = format!("{STREAM}:curve-{record}");
                curve.owner_reference = Some(owner);
                held.curves.push(curve);
                held.entities.push(entity);
            }
            held.sketches.push(Sketch {
                id: sketch,
                name: None,
                visible: None,
                frame: crate::design::test_support::sketch_frame(),
                origin: None,
                profiles,
                native_ref: None,
            });
            held.placements.push(placement);
        }
        held
    }

    fn id(&self, ordinal: usize) -> &SketchId {
        &self.sketches[ordinal].id
    }

    fn resolution(&self) -> SketchProfileResolution<'_> {
        SketchProfileResolution {
            profile_curves: &[],
            entities: &[],
            entity_selection_operands: &[],
            placements: &self.placements,
            curve_identities: &self.curves,
            sketches: &self.sketches,
            sketch_entities: &self.entities,
            spatial_sketches: &[],
            spatial_sketch_entities: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
        }
    }
}

/// Sketch-profile operands 100, 200, ... whose region selections each hold
/// `rings`, and the Sketch of each.
fn operands(
    count: u32,
    rings: &[(u64, u64, bool)],
    incidence: [u32; 3],
) -> (
    Vec<u8>,
    Vec<crate::records::decal::DesignRecordHeader>,
    Vec<crate::records::entity_header::DesignEntityHeader>,
    Circles,
) {
    let (archive, _, headers, entities) =
        crate::test_support::multiple_profiles::fixture_with_curve_region_operands(
            count,
            Some(([0, 0], 93)),
            Some(rings),
            incidence,
        );
    (archive, headers, entities, Circles::new(count))
}

fn section(ordinal: u32) -> DesignConstructionOperandGroup {
    let record = (ordinal + 1) * 100;
    let mut group = super::group();
    group.id = format!("{STREAM}:construction-group#{}", record - 1);
    group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    group
        .try_set_members(vec![crate::records::identity::Located {
            value: record,
            offset: 0,
        }])
        .unwrap();
    group
}

/// The Loft scope 7 with a section group for each operand, bound.
fn bind_loft(
    count: u32,
    rings: &[(u64, u64, bool)],
    incidence: [u32; 3],
) -> (
    BoundSketchSelections,
    Vec<DesignConstructionOperandGroup>,
    Circles,
) {
    bind_loft_with(
        &super::super::ProfileGeometryWork::new(),
        count,
        rings,
        incidence,
    )
}

/// [`bind_loft`] with the caps and the counts of `work`.
fn bind_loft_with(
    work: &super::super::ProfileGeometryWork,
    count: u32,
    rings: &[(u64, u64, bool)],
    incidence: [u32; 3],
) -> (
    BoundSketchSelections,
    Vec<DesignConstructionOperandGroup>,
    Circles,
) {
    let (archive, headers, entities, sketches) = operands(count, rings, incidence);
    let mut groups = (0..count).map(section).collect::<Vec<_>>();
    let scopes = [DesignParameterScope::empty(
        &format!("{STREAM}:scope#7"),
        DesignScopePayload::Loft(None),
        7,
    )];
    let resolution = SketchProfileResolution {
        entities: &entities,
        ..sketches.resolution()
    };
    let bound = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            work,
            scan,
            &mut groups,
            &headers,
            &resolution,
            (&scopes, &mut []),
        )
        .unwrap()
    });
    (bound, groups, sketches)
}

/// A Face source carrier of scope 7 whose one source pair holds operand 100,
/// bound.
fn bind_face(
    rings: &[(u64, u64, bool)],
    incidence: [u32; 3],
) -> (BoundSketchSelections, DesignFaceSourceGroup, Circles) {
    let (archive, headers, entities, sketches) = operands(1, rings, incidence);
    let mut face: DesignFaceSourceGroup =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": format!("{STREAM}:face-source-group#90"),
            "scope_record_index": 7,
            "carrier_reference_ordinal": 2,
            "carrier_record_index": 90,
            "carrier_byte_offset": 0,
            "carrier_class_tag": "302",
            "carrier_frame_length": 100,
            "paired_record_index": 90,
            "paired_byte_offset": 100,
            "paired_class_tag": "303",
            "source_reference_offsets": [20],
            "source_members": [{
                "record_index": 99,
                "byte_offset": 500,
                "class_tag": "300",
                "persistent_identity": {
                    "local_id": 1,
                    "local_id_offset": 521,
                    "asset_id": "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE",
                    "asset_id_offset": 533,
                    "context_id": "11111111-2222-4333-8444-555555555555",
                    "context_id_offset": 609,
                    "tail_slot_present": false,
                    "tail_slot_offset": 685,
                    "next_record_index": 100,
                    "next_byte_offset": 690,
                },
            }],
        }))
        .unwrap();
    let resolution = SketchProfileResolution {
        entities: &entities,
        ..sketches.resolution()
    };
    let bound = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let stream = native_stream(&face.id).unwrap();
        let entry = scan
            .design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
            .unwrap();
        let bytes = scan.entry_bytes(&entry.name).unwrap();
        let header = headers
            .iter()
            .find(|header| header.record_index == 100)
            .unwrap();
        let operand = crate::design::decode::operands::sketch_profiles::parse_sketch_profile(
            bytes, stream, 1, header, &entities,
        );
        face.source_profiles = vec![Some(operand.expect("sketch-profile operand"))];
        bind_face_source_profiles(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &super::super::ProfileGeometryWork::new(),
            std::slice::from_ref(&face),
            &[],
            &resolution,
        )
        .unwrap()
    });
    (bound, face, sketches)
}

/// The curve identities of the outer boundary and of each hole of the one
/// region of `profile` in `sketch`.
fn rings(profile: &PlanarProfileRef, sketch: &SketchId) -> (Vec<u64>, Vec<Vec<u64>>) {
    let PlanarProfileRef::SketchRegions {
        sketch: held,
        regions,
    } = profile
    else {
        panic!("expected the regions of a Sketch, got {profile:?}")
    };
    assert_eq!(held, sketch);
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("expected one trimmed region, got {regions:?}")
    };
    let primary = |boundary: &[crate::design::profiles::SketchProfileBoundaryUse]| {
        let mut ids = boundary
            .iter()
            .map(|usage| {
                [11, 12]
                    .into_iter()
                    .find(|id| usage.entity == neutral_sketch_curve_id(sketch, *id, *id + 104))
                    .expect("a circle of the Sketch")
            })
            .collect::<Vec<_>>();
        ids.dedup();
        ids
    };
    (
        primary(outer_boundary),
        hole_boundaries.iter().map(|hole| primary(hole)).collect(),
    )
}

#[test]
fn each_loft_section_resolves_to_a_region_with_a_hole() {
    let (bound, groups, sketches) = bind_loft(2, ANNULUS, ONCE);
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
    for (ordinal, group) in groups.iter().enumerate() {
        let record = group.members()[0].value;
        assert_eq!(group.sketch_profile.as_ref().unwrap().record_index, record);
        let profile = &bound.profiles[&(STREAM.to_owned(), record)];
        assert_eq!(
            rings(profile, sketches.id(ordinal)),
            (vec![11], vec![vec![12]])
        );
    }

    let (bound, groups, sketches) = bind_loft(2, FLAGGED_ANNULUS, ONCE);
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
    for (ordinal, group) in groups.iter().enumerate() {
        let record = group.members()[0].value;
        assert_eq!(
            bound.profiles[&(STREAM.to_owned(), record)],
            PlanarProfileRef::sketch_regions(
                sketches.id(ordinal).clone(),
                vec![SketchProfileRegion::loops(0, vec![1]).unwrap()],
            )
            .unwrap()
        );
    }
}

/// Each Loft section that meets the arrangement cap is counted, and no
/// selection after them takes a count.
#[test]
fn each_loft_section_that_meets_the_arrangement_cap_is_counted() {
    let work = super::super::ProfileGeometryWork::with_arrangement_work(0);
    let (bound, _, _) = bind_loft_with(&work, 2, ANNULUS, ONCE);
    assert!(bound.profiles.is_empty());
    let capped = |losses: &[cadmpeg_ir::report::loss::LossNote]| {
        losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureProfileArrangementCapped.kind())
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    let messages = capped(&work.losses());
    let [message] = messages.as_slice() else {
        panic!("one capped loss: {messages:?}");
    };
    assert!(
        message.starts_with("2 extrude profile selection(s)"),
        "{message}"
    );
    work.finish_selection();
    assert_eq!(capped(&work.losses()), messages);
}

#[test]
fn a_face_source_profile_resolves_to_a_region_with_a_hole() {
    let (bound, face, sketches) = bind_face(ANNULUS, ONCE);
    assert!(bound.losses.is_empty(), "{:?}", bound.losses);
    let [Some(operand)] = face.source_profiles.as_slice() else {
        panic!("one source profile")
    };
    let profile = &bound.profiles[&(STREAM.to_owned(), operand.record_index)];
    assert_eq!(rings(profile, sketches.id(0)), (vec![11], vec![vec![12]]));
}

#[test]
fn a_profile_with_an_absent_curve_identity_stays_native_with_its_reason() {
    let absent = &[(99, 0, true)];
    let unresolved = |bound: &BoundSketchSelections| {
        assert!(bound.profiles.is_empty());
        let [loss] = bound.losses.as_slice() else {
            panic!("expected one loss, got {:?}", bound.losses)
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureProfileRegionUnresolved.kind()
        );
        assert!(
            loss.message.contains("curve identities [99]"),
            "{}",
            loss.message
        );
    };
    let (loft, groups, _) = bind_loft(1, absent, [1, 2, 2]);
    unresolved(&loft);
    assert!(groups[0].sketch_profile.is_none());
    let (face, _, _) = bind_face(absent, [1, 2, 2]);
    unresolved(&face);
}

#[test]
fn an_extrude_profile_of_several_unflagged_loops_states_why_it_stays_native() {
    let sketches = Circles::new(1);
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:scope#7"),
        DesignScopePayload::Extrude(None),
        7,
    );
    let reason = |profiles: Vec<u32>| {
        let profile = crate::design::profiles::ProfileRef::Planar(
            PlanarProfileRef::sketch_profiles(sketches.id(0).clone(), profiles).unwrap(),
        );
        super::super::native_profile_reason(
            &profile,
            &scope,
            &sketches.sketches,
            (&sketches.curves, &sketches.entities),
        )
    };
    let several = reason(vec![0, 1]).expect("a reason");
    assert!(
        several.contains("profile loops [0, 1]") && several.contains("no exterior flags"),
        "{several}"
    );
    assert!(reason(vec![1]).is_some());
    let mut one_loop = Circles::new(1);
    one_loop.sketches[0].profiles.truncate(1);
    let profile = crate::design::profiles::ProfileRef::Planar(
        PlanarProfileRef::sketch_profiles(one_loop.id(0).clone(), vec![0]).unwrap(),
    );
    assert_eq!(
        super::super::native_profile_reason(
            &profile,
            &scope,
            &one_loop.sketches,
            (&one_loop.curves, &one_loop.entities),
        ),
        None
    );
}

/// Why a profile group of two members stays native. `selections` are its
/// curve selections, and the Sketch of the placement is planar or not.
fn group_reason(
    role: DesignOperandRole,
    selections: &[DesignProfileCurveSelection],
    planar: bool,
) -> String {
    let placements = [super::placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let mut group = super::group();
    group.operand_role = DesignConstructionOperandRole::Other(role);
    let scope = DesignParameterScope::empty("stream:scope#7", DesignScopePayload::Extrude(None), 7);
    let entities = [SketchEntity::new(
        neutral_sketch_curve_id(&sketch_id, 103, 0),
        sketch_id.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(4.0, 0.0)).unwrap(),
    )];
    let sketches = if planar {
        vec![crate::design::test_support::sketch_of_loops(
            sketch_id,
            Vec::new(),
        )]
    } else {
        Vec::new()
    };
    curve_group_reason(
        &ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone())),
        &scope,
        None,
        &SketchCurveSelectionResolution {
            groups: &[group],
            operands: &[],
            profile_curves: selections,
            placements: &placements,
            curve_identities: &[stream_sketch_curve(1, 103, 0)],
            sketches: &sketches,
            sketch_entities: &entities,
            spatial_sketches: &[],
            spatial_sketch_entities: &[],
        },
    )
    .unwrap()
}

#[test]
fn a_native_group_of_curve_selections_names_the_reason_that_applies() {
    let first = super::loop_selection(10, 0, &[103], true);
    let second = super::loop_selection(11, 1, &[103], true);
    let mut elsewhere = second.clone();
    elsewhere.owner_text = "43".into();
    let mut unnamed = second.clone();
    unnamed.groups[0].region[0].entries[0].primary_id = 999;
    let both = [first.clone(), second];
    let profile = DesignOperandRole::PROFILE;
    for (role, selections, planar, expected) in [
        (profile, &both[..], true, "no unique region"),
        (
            DesignOperandRole::ROLE_0X43,
            &both[..],
            true,
            "a surface profile",
        ),
        (profile, &both[..1], true, "selects no Sketch curves"),
        (
            profile,
            &[first.clone(), elsewhere][..],
            true,
            "different Sketches",
        ),
        (profile, &both[..], false, "no single planar Sketch"),
        (
            profile,
            &[first, unnamed][..],
            true,
            "do not each join a curve",
        ),
    ] {
        let reason = group_reason(role, selections, planar);
        assert!(reason.contains(expected), "{expected}: {reason}");
    }
}
