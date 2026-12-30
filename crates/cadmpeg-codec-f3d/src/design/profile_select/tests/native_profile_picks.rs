// SPDX-License-Identifier: Apache-2.0
//! Loft section and sheet-metal Face profile selections that resolve to the
//! regions of their Sketch, and the loss of one that stays a native pick.

use super::super::{
    bind_face_source_profiles, bind_loft_and_revolve_sketch_selections, BoundSketchSelections,
    EntitySelectionPathResolution, SketchProfileResolution,
};
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::scope_members::Operands;
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use crate::loss::F3dLossCode;
use crate::record_ids::neutral_sketch_id;
use crate::test_support::stream_sketch_curve;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::ids::{native_stream, neutral_sketch_curve_id};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceSourceGroup;
use cadmpeg_ir::design::ids::SketchId;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

const ANNULUS: &[(u64, u64, bool)] = &[(11, 0, true), (12, 0, true)];

const FLAGGED_ANNULUS: &[(u64, u64, bool)] = &[(11, 0, true), (12, 0, false)];

const ONCE: [u32; 3] = [0, 1, 1];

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
                frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
                    0,
                    cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
                )
                .unwrap(),
                id: format!("{STREAM}:placement#{owner}"),
                scope_record_index: Some(7),
                entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(format!("0_{owner}"))
                    .unwrap(),
                visibility: None,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("277".to_owned())
                    .unwrap(),
                record_index: owner,
                paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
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
            entities: &[],
            histories: &[],
            scope_histories: super::no_scope_histories(),
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            paths: EntitySelectionPathResolution {
                profile_curves: &[],
                operands: Operands::held(&[]),
                placements: &self.placements,
                curve_identities: &self.curves,
                sketches: &self.sketches,
                sketch_entities: &self.entities,
                spatial_sketches: &[],
                spatial_sketch_entities: &[],
            },
        }
    }
}

fn operands(
    count: u32,
    rings: &[(u64, u64, bool)],
    incidence: [u32; 3],
) -> (
    Vec<u8>,
    Vec<cadmpeg_f3d_native::records::decal::DesignRecordHeader>,
    Vec<cadmpeg_f3d_native::records::entity_header::DesignEntityHeader>,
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
        .try_set_members(vec![cadmpeg_f3d_native::records::identity::Located {
            value: record,
            offset: 0,
        }])
        .unwrap();
    group
}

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
    let scopes = [DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#7"),
        DesignScopePayload::Loft(None),
        7,
    )
    .unwrap()];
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
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
            &resolution,
            (&scopes, &mut []),
        )
        .unwrap()
    });
    (bound, groups, sketches)
}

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
    assert_eq!(work.count(ProfileNotes::ARRANGEMENT_SKIPPED), 2);
    let losses = work.losses();
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureProfileArrangementCapped.kind())
            .count(),
        1
    );
    work.finish_selection();
    assert_eq!(work.count(ProfileNotes::ARRANGEMENT_SKIPPED), 2);
    assert_eq!(work.losses(), losses);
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
