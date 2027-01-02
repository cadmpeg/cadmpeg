// SPDX-License-Identifier: Apache-2.0
//! XREF and BREP-less document tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{
    f3d_with_redirections_json, f3d_without_brep, redirections_json,
};
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::path_carrier::{carrier_record, element, single_closing_reference};
use crate::test_support::repeated_target_placement::repeated_target_occurrence_record;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{cross_document_reference, local_reference};
use crate::F3dCodec;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;
use std::io::{Cursor, Write};
use zip::CompressionMethod;
const EPS_PLACEMENT_TRANSLATION: f64 = 1.0e-12;

fn with_docstruct_scan(
    f: impl FnOnce(&cadmpeg_core::decode::DecodeArena, &crate::container::ContainerScan<'_>),
) {
    let bytes = f3d_without_brep("assembly-design", "root.f3d", &[]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, root).unwrap();
    f(&arena, &scan);
}

#[test]
fn docstruct_json_refuses_recursion_limit() {
    with_docstruct_scan(|arena, scan| {
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let ctx = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], arena, &policy)
            .unwrap()
            .0;
        let error = super::document_type(&ctx, scan).unwrap_err();
        assert!(
            matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.operation == "parse F3D properties JSON")
        );
    });
}

#[test]
fn malformed_redirections_are_reported_by_complete_and_container_routes() {
    let redirections = br#"{"name":"RedirectionsStream","schema-version":0,"designs":[{"file-version":1,"targetFileName":"root.f3d","displayName":"root","lineageUrn":"urn:l","versionUrn":"urn:v"}],"references":[{"from":"root.f3d","relativePath":"part.f3d","type":"XREF","properties":[]}] }"#;
    for options in [
        DecodeOptions::default(),
        DecodeOptions {
            demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
            ..DecodeOptions::default()
        },
    ] {
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(f3d_with_redirections_json("assembly-design", redirections)),
                &options,
            )
            .expect("malformed Redirections remains a reported decode");
        let loss = decoded
            .report()
            .losses
            .iter()
            .find(|loss| crate::test_support::xref_table_given_up(loss))
            .expect("malformed Redirections loss");
        assert!(loss.message.contains("RedirectionsStream.dat"), "{loss:?}");
        assert!(loss.message.contains("properties"), "{loss:?}");
    }
}

#[test]
fn redirections_property_keys_are_not_collapsed_before_admission() {
    const ROLE: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let envelope = redirections_json("root.f3d", &[("part.f3d", ROLE)]);
    let (prefix, _) = envelope.split_once(",\"references\":").unwrap();
    let role = format!(r#""neutronRole":{{"value":"{ROLE}","dataType":"STRING"}}"#);
    let data = r#""neutronData":{"value":"independent","dataType":"STRING"}"#;
    let empty_data = r#""neutronData":{"value":"","dataType":"STRING"}"#;
    for (label, properties, valid) in [
        ("role then data", format!("[{{{role}}},{{{data}}}]"), true),
        ("data then role", format!("[{{{data}}},{{{role}}}]"), true),
        ("empty independent data", format!("[{{{role}}},{{{empty_data}}}]"), true),
        ("repeated role key", format!("[{{{role},{role}}},{{{data}}}]"), false),
        ("repeated data key", format!("[{{{role}}},{{{data},{data}}}]"), false),
        ("two different keys", format!("[{{{role},{data}}}]"), false),
        ("repeated role item", format!("[{{{role}}},{{{role}}},{{{data}}}]"), false),
        ("empty property object", format!("[{{}},{{{role}}},{{{data}}}]"), false),
        ("missing role", format!("[{{{data}}}]"), false),
        ("unknown property", format!("[{{\"extension\":{{\"value\":\"x\",\"dataType\":\"STRING\"}}}},{{{role}}},{{{data}}}]"), false),
        ("duplicate type", format!("[{{{role}}},{{\"neutronData\":{{\"value\":\"independent\",\"dataType\":\"STRING\",\"dataType\":\"STRING\"}}}}]"), false),
        ("wrong type", format!("[{{{role}}},{{\"neutronData\":{{\"value\":\"independent\",\"dataType\":\"NUMBER\"}}}}]"), false),
    ] {
        let json = format!(r#"{prefix},"references":[{{"from":"root.f3d","relativePath":"part.f3d","type":"XREF","properties":{properties}}}]}}"#);
        assert_eq!(super::parse(&cadmpeg_core::decode::test_support::service_decode_context(), json.as_bytes()).is_ok(), valid, "{label}");
        let document = f3d_with_redirections_json("assembly-design", json.as_bytes());
        for depth in [cadmpeg_core::decode::DecodeDepth::Design, cadmpeg_core::decode::DecodeDepth::Container] {
            let container_only = depth == cadmpeg_core::decode::DecodeDepth::Container;
            let decoded = EditableDecodeResult::from(F3dCodec.decode(
                &mut Cursor::new(&document),
                &DecodeOptions { demand: depth.into(), ..DecodeOptions::default() },
            ).expect("property refusal preserves the source document"));
            let losses = decoded.report().losses.iter()
                .filter(|loss| crate::test_support::xref_table_given_up(loss))
                .collect::<Vec<_>>();
            assert_eq!(losses.len(), usize::from(!valid), "{label}, container_only={container_only}: {losses:?}");
            for loss in losses {
                assert!(loss.message.contains("RedirectionsStream.dat"), "{loss:?}");
            }
            if !container_only {
                let native = f3d_native(decoded.ir());
                assert_eq!(native.xref_references.len(), usize::from(valid), "{label}");
                if valid {
                    assert_eq!(native.xref_references[0].neutron_role.as_str(), ROLE);
                    assert_eq!(native.xref_references[0].neutron_data,
                        if label == "empty independent data" { "" } else { "independent" });
                }
            }
            assert_eq!(decoded.source_fidelity()
                .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
                .and_then(|record| record.data()), Some(document.as_slice()), "{label}");
            let _: cadmpeg_ir::CadIr = json::from_slice(
                &json::to_vec(decoded.ir()).unwrap()
            ).expect("complete CADIR admission");
        }
    }
}

#[test]
fn external_reference_placements_project_as_root_occurrences_in_millimetres() {
    let transform = [
        [0.0, -1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let table = super::XrefTable {
        designs: Vec::new(),
        references: vec![cadmpeg_f3d_native::records::xref::XrefReference {
            current_pose: None,
            operation_pose: None,
            contained_poses: Vec::new(),
            owned_poses: Vec::new(),
            nested_contained_poses: Vec::new(),
            hidden_contained: Vec::new(),
            id: "f3d:xref:reference#0-occurrence-0".into(),
            ordinal: 0,
            occurrence_ordinal: 0,
            placement_source: None,
            from: "root.f3d".to_owned().try_into().unwrap(),
            relative_path: "part.f3d".to_owned().try_into().unwrap(),
            neutron_role: "role".to_owned().try_into().unwrap(),
            neutron_data: "data".into(),
            transform: Some(transform.try_into().unwrap()),
        }],
        placement_failures: Vec::new(),
        placement_overrides: Vec::new(),
        placement_metadata_missing: false,
        ..Default::default()
    };

    let occurrences = crate::xref_compose::root_occurrences(&table).unwrap();

    assert_eq!(occurrences.len(), 1);
    assert_eq!(occurrences[0].id.as_str(), "f3d:model:occurrence#xref-0-0");
    assert_eq!(
        occurrences[0].transform.unwrap().rows(),
        [
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    );
    assert_eq!(
        occurrences[0].prototype,
        super::document_definition_id("part.f3d")
    );
}

#[test]
fn external_reference_admission_and_projection_check_affine_transforms() {
    let mut table = super::parse(&cadmpeg_core::decode::test_support::service_decode_context(),
        br#"{"name":"RedirectionsStream","schema-version":0,"designs":[{"file-version":1,"targetFileName":"root.f3d","displayName":"root","lineageUrn":"urn:l","versionUrn":"urn:v"}],"references":[{"from":"root.f3d","relativePath":"part.f3d","type":"XREF","properties":[{"neutronRole":{"value":"role","dataType":"STRING"}},{"neutronData":{"value":"data","dataType":"STRING"}}]}]}"#,
    ).unwrap();
    let mut rows = cadmpeg_ir::transform::Transform::identity().rows();
    rows[0][3] = 1.0;
    table.references[0].transform = Some(rows.try_into().unwrap());
    let wire = json::to_value(&table.references[0]).unwrap();
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::xref::XrefReference>(wire.clone()).unwrap(),
        table.references[0]
    );
    let mut invalid = wire;
    invalid["transform"][3][0] = cadmpeg_core::json!(1.0);
    assert!(json::from_value::<cadmpeg_f3d_native::records::xref::XrefReference>(invalid).is_err());
    let reflected = cadmpeg_core::json!({
        "id": "f3d:xref:reference#0",
        "ordinal": 0,
        "occurrence_ordinal": 0,
        "from": "root.f3d",
        "relative_path": "part.f3d",
        "neutron_role": "role",
        "neutron_data": "data",
        "transform": [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0]
        ]
    });
    assert!(
        json::from_value::<cadmpeg_f3d_native::records::xref::XrefReference>(reflected).is_err()
    );
    rows[0][3] = 1.0e308;
    assert!(cadmpeg_f3d_native::records::xref::XrefPlacementTransform::try_from(rows).is_err());
}

#[test]
fn a_reflected_or_too_distant_placement_is_reported_by_complete_document_admission() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    for (scale, x) in [(-1.0, 0.0), (1.0, 1.0e308)] {
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(document_with_modern_placement(
                    role,
                    [
                        [scale, 0.0, 0.0, x],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ],
                )),
                &DecodeOptions::default(),
            )
            .expect("the placement is reported");
        let native = f3d_native(decoded.ir());
        assert_eq!(native.xref_references.len(), 1);
        assert!(native.xref_references[0].transform.is_none());
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::XrefPlacementUndecoded.kind()));
    }
}

fn occurrence_record_with_serializer_magic(
    role: &str,
    entity_id: u64,
    discriminators: &[u32],
    transform: Option<[[f64; 4]; 4]>,
    serializer_magic: Option<u32>,
) -> Vec<u8> {
    let elements: Vec<_> = discriminators
        .iter()
        .enumerate()
        .map(|(ordinal, discriminator)| {
            let target = 100 + u64_from_index(ordinal);
            let reference = if ordinal + 1 == discriminators.len() {
                cross_document_reference(target, role)
            } else {
                local_reference(target)
            };
            element(reference, *discriminator)
        })
        .collect();
    let type_row = serializer_magic == Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    carrier_record(
        b"380",
        entity_id,
        &elements,
        transform,
        &single_closing_reference(7, type_row),
    )
}

fn document_with_modern_placement(role: &str, matrix: [[f64; 4]; 4]) -> Vec<u8> {
    let placement = occurrence_record_with_serializer_magic(
        role,
        10,
        &[1],
        Some(matrix),
        Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
    );
    document_with_placement(role, placement)
}

fn document_with_placement(role: &str, mut placement: Vec<u8>) -> Vec<u8> {
    let records = super::indexed_records(&placement);
    let entities: Vec<_> = records
        .iter()
        .map(|record| cadmpeg_core::decode::View::u64_le_at(&placement, record.offset + 7).unwrap())
        .collect();
    let offsets: Vec<_> = records
        .iter()
        .zip(&entities)
        .map(|(record, entity)| (*entity, u64::try_from(record.offset).unwrap()))
        .collect();
    for record in &records {
        placement[record.offset + 4..record.offset + 7].copy_from_slice(b"256");
    }
    let meta = design_metastream_with_records(
        &[(
            super::OCCURRENCE_PLACEMENT_TYPE_GUID,
            "",
            2,
            "Component",
            &entities,
        )],
        &offsets,
    );
    document_with_streams(role, &meta, &placement)
}

fn paired_design_archive(role: &str, mut placement: Vec<u8>) -> Vec<u8> {
    placement[4..7].copy_from_slice(b"256");
    let meta = design_metastream_with_records(
        &[(
            super::OCCURRENCE_PLACEMENT_TYPE_GUID,
            "",
            2,
            "Component",
            &[10],
        )],
        &[(10, 0)],
    );
    document_with_streams(role, &meta, &placement)
}

fn document_with_streams(role: &str, meta: &[u8], bulk: &[u8]) -> Vec<u8> {
    let properties =
        br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("Properties.dat", stored).unwrap();
    zip.write_all(
        &(u32::try_from(properties.len()).expect("fixture value fits u32")).to_le_bytes(),
    )
    .unwrap();
    zip.write_all(properties).unwrap();
    zip.start_file("RedirectionsStream.dat", stored).unwrap();
    zip.write_all(redirections_json("root.f3d", &[("part.f3d", role)]).as_bytes())
        .unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
        .unwrap();
    zip.write_all(meta).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(bulk).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn attributed_legacy_external_placements_keep_the_transform_owner_and_source() {
    use crate::test_support::legacy_attributed_external_placement;

    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let matrix = [
        [0.0, -1.0, 0.0, 2.0],
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (attributes, transform, length) in [
        (false, None, 420),
        (false, Some(matrix), 548),
        (true, None, 552),
        (true, Some(matrix), 680),
    ] {
        let frame = legacy_attributed_external_placement(role, attributes, transform);
        assert_eq!(frame.len(), length);
        let document = document_with_placement(role, frame.clone());
        let decoded = F3dCodec
            .decode(&mut Cursor::new(document), &DecodeOptions::default())
            .unwrap();
        let native = f3d_native(decoded.ir());
        let reference = &native.xref_references[0];
        assert_eq!(
            reference
                .transform
                .map(cadmpeg_f3d_native::records::xref::XrefPlacementTransform::rows),
            transform
        );
        let source = reference.placement_source.as_ref().unwrap();
        assert_eq!(source.carrier_record_index, 10);
        assert_eq!(source.owner.as_ref().unwrap().target, 7);
        assert_eq!(source.owner.as_ref().unwrap().type_guid, None);
        assert_eq!(
            source
                .occurrence_guid
                .as_ref()
                .map(cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::as_str),
            Some("66666666-7777-8888-9999-aaaaaaaaaaaa")
        );
        let mut expected_frame = frame;
        expected_frame[4..7].copy_from_slice(b"256");
        assert_eq!(source.frame_bytes, expected_frame);
        assert!(super::placement_source_matches(reference).unwrap());
        let occurrence = decoded
            .ir()
            .model
            .occurrences
            .iter()
            .find(|occurrence| {
                occurrence.native_ref == cadmpeg_ir::native::native_record_id(&reference.id)
            })
            .unwrap();
        let expected = if transform.is_some() {
            [
                [0.0, -1.0, 0.0, 20.0],
                [1.0, 0.0, 0.0, 30.0],
                [0.0, 0.0, 1.0, 40.0],
            ]
        } else {
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]
        };
        assert_eq!(occurrence.transform.unwrap().affine_rows(), expected);
        let losses = &decoded.report().losses;
        assert!(!losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::XrefPlacementUndecoded.kind()));
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::XrefPlacementMetadataNative.kind())
                .count(),
            1
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::XrefOwnerUnresolved.kind()));
    }
}

fn with_leading_path_elements(frame: &[u8], leading: &[Vec<u8>]) -> Vec<u8> {
    use crate::layout::legacy_attributed_external_placement_prefix as prefix;

    let mut body = frame.to_vec();
    let count = u32::try_from(leading.len() + 1).unwrap();
    body[prefix::PATH_COUNT..prefix::PATH_COUNT + 4].copy_from_slice(&count.to_le_bytes());
    let mut inserted = Vec::new();
    for element in leading {
        inserted.extend_from_slice(element);
        let discriminator = if element == &[0] { u32::MAX } else { 2 };
        inserted.extend_from_slice(&discriminator.to_le_bytes());
    }
    body.splice(prefix::TARGET_REFERENCE..prefix::TARGET_REFERENCE, inserted);
    body
}

#[test]
fn attributed_legacy_placement_reads_a_leading_path_element_that_names_another_target() {
    use crate::layout::legacy_attributed_external_placement_prefix as prefix;
    use crate::layout::legacy_occurrence_target_reference as target;
    use crate::test_support::legacy_attributed_external_placement;

    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let base = legacy_attributed_external_placement(role, true, None);
    let stored = base[prefix::TARGET_REFERENCE..prefix::PATH_DISCRIMINATOR].to_vec();
    let mut other_entity = stored.clone();
    other_entity[target::TARGET_ENTITY..target::TARGET_ENTITY + 8]
        .copy_from_slice(&4_u64.to_le_bytes());
    let mut other_source = stored;
    other_source[target::SOURCE_OCCURRENCE_IDENTITY..target::SOURCE_OCCURRENCE_IDENTITY + 8]
        .copy_from_slice(&5_u64.to_le_bytes());
    for frame in [
        with_leading_path_elements(&base, &[other_entity]),
        with_leading_path_elements(&base, &[other_source]),
    ] {
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(document_with_placement(role, frame)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let native = f3d_native(decoded.ir());
        let reference = &native.xref_references[0];
        let source = reference.placement_source.as_ref().unwrap();
        assert_eq!(source.carrier_record_index, 10);
        assert_eq!(source.owner.as_ref().unwrap().target, 7);
        assert_eq!(reference.transform, None);
        assert!(super::placement_source_matches(reference).unwrap());
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::XrefPlacementUndecoded.kind()));
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code
                    == F3dLossCode::XrefPlacementLeadingTargetDiffersAssumed.kind())
                .count(),
            1
        );
    }
}

#[test]
fn attributed_legacy_placement_without_a_container_role_reports_its_loss() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let other_role = "bbbbbbbb-cccc-dddd-eeee-ffffffffffff";
    let frame = crate::test_support::legacy_attributed_external_placement(other_role, true, None);
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(document_with_placement(role, frame)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(f3d_native(decoded.ir()).xref_references[0]
        .placement_source
        .is_none());
    let losses = &decoded.report().losses;
    let unbound = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::XrefPlacementRoleUnbound.kind())
        .collect::<Vec<_>>();
    assert_eq!(unbound.len(), 1);
    assert!(unbound[0].message.contains(other_role));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefPlacementUndecoded.kind()));
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefPlacementMetadataNative.kind()));
}

#[test]
fn malformed_typed_role_placement_reports_a_loss() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let mut placement = occurrence_record_with_serializer_magic(
        role,
        10,
        &[1],
        None,
        Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
    );
    placement.pop();

    let archive = paired_design_archive(role, placement);

    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .expect("synthetic malformed placement archive");
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::XrefPlacementUndecoded.kind())
        .expect("typed placement loss");
    assert!(loss.message.contains("part.f3d"));
    assert!(loss.message.contains(role));
}

#[test]
fn redirections_leaf_form_parses_empty_object_references() {
    let table = crate::xref::parse(&cadmpeg_core::decode::test_support::service_decode_context(),
        br#"{"name":"RedirectionsStream","schema-version":0,"designs":[{"file-version":1,"targetFileName":"part.f3d","displayName":"part","lineageUrn":"urn:l","versionUrn":"urn:v"}],"references":{}}"#,
    )
    .unwrap();
    assert_eq!(table.designs.len(), 1);
    assert_eq!(table.designs[0].target_file_name.as_str(), "part.f3d");
    assert!(table.references.is_empty());
}

#[test]
fn redirections_duplicate_design_rows_merge_equal_and_report_conflicts() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let equal = crate::xref::parse(
        &ctx,
        br#"{"name":"RedirectionsStream","schema-version":0,"designs":[{"file-version":1,"targetFileName":"part.f3d","displayName":"part","lineageUrn":"urn:l","versionUrn":""},{"file-version":1,"targetFileName":"part.f3d","displayName":"part","lineageUrn":"urn:l","versionUrn":"urn:v2"}],"references":{}}"#,
    )
    .unwrap();
    assert_eq!(equal.designs.len(), 1);
    assert_eq!(equal.designs[0].version_urn, "urn:v2");
    assert!(equal.identity_losses.is_empty());

    let conflicting = crate::xref::parse(
        &ctx,
        br#"{"name":"RedirectionsStream","schema-version":0,"designs":[{"file-version":1,"targetFileName":"part.f3d","displayName":"part","lineageUrn":"urn:l","versionUrn":"urn:v1"},{"file-version":2,"targetFileName":"part.f3d","displayName":"part","lineageUrn":"urn:l","versionUrn":"urn:v2"}],"references":{}}"#,
    )
    .unwrap();
    assert_eq!(conflicting.designs.len(), 1);
    assert_eq!(conflicting.designs[0].file_version, 1);
    assert_eq!(conflicting.designs[0].version_urn, "urn:v1");
    assert_eq!(
        conflicting
            .identity_losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::XrefArchiveIdentityDisagrees.kind())
            .count(),
        2
    );
}

mod schema;

mod document_admission;
mod grouped_identity;
mod message_names;
mod occurrence_keys;

fn component_path_carrier(
    role: &str,
    entity_id: u64,
    placement_record: u64,
    transform: [[f64; 4]; 4],
    local_first: bool,
) -> Vec<u8> {
    let document = element(cross_document_reference(100, role), 1);
    let placement = element(local_reference(placement_record), 0);
    let elements = if local_first {
        [placement, document]
    } else {
        [document, placement]
    };
    carrier_record(
        b"257",
        entity_id,
        &elements,
        Some(transform),
        &single_closing_reference(7, true),
    )
}

#[test]
fn a_component_path_carrier_supplies_the_current_root_pose() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let translation = |x: f64| {
        [
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    };
    let decode = |carrier_names: u64, local_first: bool, second: Option<f64>| {
        let mut placement = occurrence_record_with_serializer_magic(
            role,
            10,
            &[1],
            Some(translation(7.0)),
            Some(crate::metastream::MODERN_SERIALIZER_MAGIC),
        );
        placement[4..7].copy_from_slice(b"256");
        let carrier =
            component_path_carrier(role, 11, carrier_names, translation(12.0), local_first);
        let carrier_at = u64_from_index(placement.len());
        let mut bulk = placement;
        bulk.extend(carrier);
        let second_at = u64_from_index(bulk.len());
        if let Some(x) = second {
            bulk.extend(component_path_carrier(role, 12, 10, translation(x), false));
        }
        let carriers: &[u64] = if second.is_some() { &[11, 12] } else { &[11] };
        let carrier_records: Vec<(u64, u64)> = if second.is_some() {
            vec![(10, 0), (11, carrier_at), (12, second_at)]
        } else {
            vec![(10, 0), (11, carrier_at)]
        };
        let properties =
            br#"{"docstruct":{"version":"1.0.0","type":"assembly-design","subtype":"synthetic","attributes":{}}}"#;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("Properties.dat", stored).unwrap();
        zip.write_all(&u32::try_from(properties.len()).unwrap().to_le_bytes())
            .unwrap();
        zip.write_all(properties).unwrap();
        zip.start_file("RedirectionsStream.dat", stored).unwrap();
        zip.write_all(redirections_json("root.f3d", &[("part.f3d", role)]).as_bytes())
            .unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.write_all(&design_metastream_with_records(
            &[
                (
                    super::OCCURRENCE_PLACEMENT_TYPE_GUID,
                    "",
                    2,
                    "Component",
                    &[10],
                ),
                (
                    super::COMPONENT_PATH_TYPE_GUID,
                    "",
                    0,
                    "CommonData",
                    carriers,
                ),
            ],
            &carrier_records,
        ))
        .unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.write_all(&bulk).unwrap();
        F3dCodec
            .decode(
                &mut Cursor::new(zip.finish().unwrap().into_inner()),
                &DecodeOptions::default(),
            )
            .expect("synthetic XRef archive")
    };

    for local_first in [false, true] {
        let decoded = decode(10, local_first, None);
        let native = f3d_native(decoded.ir());
        assert_eq!(
            native.xref_references[0]
                .current_pose
                .as_ref()
                .and_then(|pose| pose.transform)
                .map(|transform| transform.rows()[0][3]),
            Some(12.0),
            "local element first: {local_first}"
        );
    }
    let decoded = decode(10, false, None);
    let native = f3d_native(decoded.ir());
    let reference = &native.xref_references[0];
    assert_eq!(reference.transform.unwrap().rows()[0][3], 7.0);
    let current = reference.current_pose.as_ref().expect("current pose");
    assert_eq!(current.carrier_record_index, 11);
    assert_eq!(current.transform.unwrap().rows()[0][3], 12.0);
    assert!(super::current_pose_matches(reference));
    let occurrence = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence.native_ref == cadmpeg_ir::native::native_record_id(&reference.id)
        })
        .expect("root occurrence");
    assert!((occurrence.transform.unwrap().rows()[0][3] - 120.0).abs() < EPS_PLACEMENT_TRANSLATION);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefPlacementCurrentPose.kind()));

    let mut changed = reference.clone();
    let mut pose = changed.current_pose.clone().unwrap();
    pose.transform = Some(translation(13.0).try_into().unwrap());
    changed.current_pose = Some(pose);
    assert!(!super::current_pose_matches(&changed));

    let unbound = decode(99, false, None);
    let native = f3d_native(unbound.ir());
    assert!(native.xref_references[0].current_pose.is_none());
    assert!(unbound
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::XrefPlacementCurrentPose.kind()));

    let ambiguous = decode(10, false, Some(13.0));
    let native = f3d_native(ambiguous.ir());
    assert!(native.xref_references[0].current_pose.is_none());
    assert_eq!(
        native.xref_references[0].transform.unwrap().rows()[0][3],
        7.0
    );
    let notes = ambiguous
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::XrefCurrentPoseAmbiguous.kind())
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].message.contains("[11, 12]"));
}

mod legacy_path_pose;
mod reference_rows;

mod compact_generation;
mod insert_rounding;
mod nested_path_pose;
mod partial_tables;
mod prefixed_generation;

#[test]
fn attributed_legacy_placement_reads_a_null_leading_element_with_an_assumed_discriminator() {
    use crate::layout::legacy_attributed_external_placement_prefix as prefix;
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let base = crate::test_support::legacy_attributed_external_placement(role, true, None);
    let mut frame = with_leading_path_elements(&base, &[vec![0]]);
    let at = prefix::TARGET_REFERENCE + 1;
    frame[at..at + 4].copy_from_slice(&2_u32.to_le_bytes());
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(document_with_placement(role, frame)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = f3d_native(decoded.ir());
    assert!(native.xref_references[0].placement_source.is_some());
    assert!(super::placement_source_matches(&native.xref_references[0]).unwrap());
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code
                == F3dLossCode::XrefPlacementLeadingNullDiscriminatorAssumed.kind())
            .count(),
        1
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefPlacementUndecoded.kind()));
}

#[test]
fn legacy_path_readers_reject_declared_counts_larger_than_remaining_bytes() {
    use crate::layout::legacy_attributed_external_placement_prefix as prefix;

    let mut leading = vec![0_u8; prefix::TARGET_REFERENCE + 4];
    let declared = u32::try_from(super::LEADING_PATH_ELEMENTS_MAX + 1).expect("u32 count");
    leading[prefix::PATH_COUNT..prefix::PATH_COUNT + 4].copy_from_slice(&declared.to_le_bytes());
    assert!(super::legacy_leading_path_placement_details(&leading).is_none());

    let mut members = Vec::new();
    members.extend_from_slice(&3_u32.to_le_bytes());
    members.extend_from_slice(b"abc");
    members.extend_from_slice(&[0_u8; 8]);
    members.extend_from_slice(&0_u32.to_le_bytes());
    members.push(1);
    members.extend_from_slice(&4096_u32.to_le_bytes());
    assert!(super::legacy_occurrence_path_members(&members).is_none());
}
