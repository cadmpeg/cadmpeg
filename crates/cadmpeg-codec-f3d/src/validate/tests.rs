// SPDX-License-Identifier: Apache-2.0
//! Native-validation unit tests for Fusion Design records.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::native_fixture::f3d_native_mut;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh_and_protein;
use crate::F3dCodec;

mod arithmetic;
mod body_ownership;
mod chamfer_sets;
mod class_383_operand_paths;
mod combine_forms;
mod combine_tool_entities;
mod compaction;
mod component_occurrences;
mod configurations;
mod construction_group;
mod datum_vertex;
mod edge_identity;
mod entity_bindings;
mod extrude_limit_faces;
mod extrude_limit_vertices;
mod extrude_profile_faces;
mod extrude_profile_places;
mod extrude_prologue_offsets;
mod face_operand;
mod full_round;
mod guide_surface_sweep;
mod history_transitions;
mod inline_meshes;
mod operand_group_carrier;
mod repro_fragments;
mod subentity_tags;
mod thread_groups;
mod timeline;
mod xref;

#[track_caller]
fn generated_ir() -> cadmpeg_ir::CadIr {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("generated F3D decode");
    decoded.into_parts().0
}

#[track_caller]
pub(super) fn native_findings(ir: &cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
    crate::test_support::with_decode_context(|ctx| crate::validate::validate_native(ctx, ir))
        .expect("validate the native namespace")
}

fn validation_ctx<'a, 'd>(
    ir: &'a cadmpeg_ir::CadIr,
    native: &'a cadmpeg_f3d_native::native::F3dNative,
    decode: &'a cadmpeg_core::decode::DecodeContext<'d>,
) -> super::Ctx<'a, 'd> {
    super::Ctx::new(ir, native, decode, F3dCodec.native_token())
}

fn findings_of(
    native: &cadmpeg_f3d_native::native::F3dNative,
    validate: impl FnOnce(&super::Ctx<'_, '_>, &mut Vec<cadmpeg_ir::report::check::Finding>),
) -> Vec<cadmpeg_ir::report::check::Finding> {
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let ctx = validation_ctx(&ir, native, decode);
        let mut findings = Vec::new();
        validate(&ctx, &mut findings);
        findings
    })
}

#[test]
fn validation_requires_timeline_items_to_resolve_through_the_type_table() {
    let meta_stream = "f3d:FusionAssetName[Active]/Design1/MetaStream.dat";
    let bulk_entry = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let design_type = |id: &str, type_guid: &str, entities: Vec<u64>| {
        cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
            id.into(),
            cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
                byte_offset: id.rsplit_once('#').unwrap().1.parse().unwrap(),
                type_guid: type_guid.to_owned().try_into().expect("type GUID"),
                type_guid_offset: 4,
                base_type_guid: if type_guid
                    == crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID
                {
                    cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                        value: crate::design::decode::meta::FEATURE_TIMELINE_BASE_TYPE_GUID
                            .to_owned()
                            .try_into()
                            .expect("base GUID"),
                        offset: 8,
                    }
                } else {
                    cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent
                },
                version: if type_guid == crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID {
                    crate::design::decode::meta::FEATURE_TIMELINE_TYPE_VERSIONS[1]
                } else {
                    1
                },
                version_offset: 44,
                module: cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_FUSION.into(),
                entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                    entities
                        .into_iter()
                        .map(|value| cadmpeg_f3d_native::records::identity::Located {
                            value,
                            offset: 100,
                        })
                        .collect(),
                ),
            },
        )
        .unwrap()
    };
    let mut native = cadmpeg_f3d_native::native::F3dNative {
        design_types: vec![
            design_type(
                &format!("{meta_stream}:design-type#0"),
                crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID,
                vec![35],
            ),
            design_type(
                &format!("{meta_stream}:design-type#1"),
                "11111111-2222-3333-4444-555555555555",
                vec![17, 101],
            ),
        ],
        design_feature_timelines: vec![
            cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline::try_new(
                cadmpeg_f3d_native::ids::native_design_feature_timeline_id(bulk_entry, 200),
                cadmpeg_f3d_native::records::entity_header::DesignTimelineFrame::new(
                    200,
                    60,
                    220,
                    240,
                    vec![cadmpeg_f3d_native::records::identity::Located {
                        value: 101,
                        offset: 245,
                    }],
                )
                .unwrap(),
                cadmpeg_f3d_native::records::references::DesignClassTag::try_from("256".to_owned())
                    .unwrap(),
                std::num::NonZeroU64::new(35).unwrap(),
                0,
                std::num::NonZeroU64::new(17).unwrap(),
            )
            .unwrap(),
        ],
        ..cadmpeg_f3d_native::native::F3dNative::default()
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    native
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();
    let findings = native_findings(&ir);
    assert!(
        !findings.iter().any(|finding| {
            finding.message.contains("feature timeline")
                || finding.message.contains("feature-timeline")
        }),
        "{findings:#?}"
    );

    let mut duplicate_type_owner = native.clone();
    let mut entities = duplicate_type_owner.design_types[1]
        .entities
        .located_rows()
        .unwrap()
        .to_vec();
    entities.push(cadmpeg_f3d_native::records::identity::Located {
        value: 35,
        offset: 108,
    });
    duplicate_type_owner.design_types[1]
        .set_entities(cadmpeg_f3d_native::records::identity::ReferenceRun::located(entities));
    duplicate_type_owner
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();
    assert!(native_findings(&ir).iter().any(|finding| {
        finding.entity.as_deref()
            == Some(
                duplicate_type_owner.design_feature_timelines[0]
                    .id()
                    .as_str(),
            )
            && finding.message == "Fusion Design feature timeline has an invalid typed frame"
    }));

    native.design_feature_timelines[0] =
        cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline::try_new(
            native.design_feature_timelines[0].id().clone(),
            cadmpeg_f3d_native::records::entity_header::DesignTimelineFrame::new(
                200,
                60,
                220,
                240,
                vec![cadmpeg_f3d_native::records::identity::Located {
                    value: 102,
                    offset: 245,
                }],
            )
            .unwrap(),
            native.design_feature_timelines[0].class_tag.clone(),
            native.design_feature_timelines[0].record_index,
            native.design_feature_timelines[0].source_ordinal,
            native.design_feature_timelines[0].context_record_index,
        )
        .unwrap();
    native
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();
    assert!(native_findings(&ir).iter().any(|finding| {
        finding.entity.as_deref() == Some(native.design_feature_timelines[0].id().as_str())
            && finding.message == "Fusion Design feature timeline has an invalid typed frame"
    }));
}

fn shared_sketch_identities(owners: [Option<u32>; 2]) -> (cadmpeg_ir::CadIr, String, String) {
    let mut ir = generated_ir();
    let (point_id, curve_id) = {
        let mut native = f3d_native_mut(&mut ir);
        assert!(native.sketch_points.len() >= 2);
        assert!(native.sketch_curve_identities.len() >= 2);
        let source_id = native.sketch_points[0]
            .persistent_id()
            .expect("generated point identity");
        let mut form = native.sketch_points[1].record_form().clone().into_raw();
        let cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::Version11 {
            persistent_id,
            ..
        } = &mut form
        else {
            panic!("generated point has a version-11 record form");
        };
        *persistent_id = std::num::NonZeroU64::new(source_id).unwrap();
        native.sketch_points[1].try_set_record_form(form).unwrap();
        native.sketch_curve_identities[1].primary_id = native.sketch_curve_identities[0].primary_id;
        native.sketch_curve_identities[1].secondary_id =
            native.sketch_curve_identities[0].secondary_id;
        for (index, owner) in owners.into_iter().enumerate() {
            native.sketch_points[index].owner_reference = owner;
            native.sketch_curve_identities[index].owner_reference = owner;
        }
        (
            native.sketch_points[1].id.clone(),
            native.sketch_curve_identities[1].id.clone(),
        )
    };
    (ir, point_id, curve_id)
}

#[test]
fn validation_rejects_shared_point_identities_and_accepts_shared_curve_identities() {
    let (ir, point_id, curve_id) = shared_sketch_identities([Some(100), Some(100)]);

    let findings = native_findings(&ir);
    assert!(findings.iter().any(|finding| {
        finding.check == cadmpeg_ir::report::check::Check::NativeLinks
            && finding.entity.as_deref() == Some(point_id.as_str())
            && finding.message.contains("persistent identity")
    }));
    assert!(!findings.iter().any(|finding| {
        finding.check == cadmpeg_ir::report::check::Check::NativeLinks
            && finding.entity.as_deref() == Some(curve_id.as_str())
            && finding.message.contains("persistent identity")
    }));
}

#[test]
fn validation_rejects_aliased_sketch_geometry_records() {
    let mut ir = generated_ir();
    let curve_id = {
        let mut native = f3d_native_mut(&mut ir);
        let point_record_index = native.sketch_points[0].record_index;
        native.sketch_curve_identities[0].record_index = point_record_index;
        native.sketch_curve_identities[0].id.clone()
    };

    assert!(native_findings(&ir).iter().any(|finding| {
        finding.check == cadmpeg_ir::report::check::Check::NativeLinks
            && finding.entity.as_deref() == Some(curve_id.as_str())
            && finding
                .message
                .contains("aliases another typed indexed record")
    }));
}

#[test]
fn validation_accepts_user_design_parameter_frame() {
    let mut ir = generated_ir();
    let parameter = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: "f3d:generated:design-parameter#0".into(),
            byte_offset: 100,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("305".to_owned())
                .unwrap(),
            record_index: 900,
            source_ordinal: 0,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::User {
                source_kind: cadmpeg_core::nonblank_literal!("User Parameter"),
                family_discriminator: Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code0,
                    offset: 122,
                }),
            },
            expression: "60 mm".into(),
            expression_offset: 136,
            source_kind_offset: 166,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 210,
            }),
            name: "Width".into(),
            name_offset: 220,
            evaluated_value: 6.0,
            evaluated_value_offset: 234,
        },
    )
    .unwrap();
    f3d_native_mut(&mut ir).design_parameters.push(parameter);
    assert!(native_findings(&ir).is_empty());
}

mod face_recipe_lengths;
mod past_subentity_tags;
mod two_clause_edge_recipe;
mod work_plane;

#[test]
fn two_headers_of_one_record_name_no_header() {
    let header = |offset| cadmpeg_f3d_native::records::decal::DesignRecordHeader {
        id: cadmpeg_f3d_native::ids::native_design_record_header_id(
            "f3d:Design/BulkStream.dat",
            offset,
        ),
        record_index: 46,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        byte_offset: offset,
    };
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let native = cadmpeg_f3d_native::native::F3dNative {
        design_record_headers: vec![header(0), header(32)],
        ..Default::default()
    };
    crate::test_support::with_decode_context(|decode| {
        let ctx = super::Ctx::new(
            &ir,
            &native,
            decode,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        assert!(ctx.records_by_index.is_empty());
    });
}
