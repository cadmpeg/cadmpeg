use super::super as form_cages;
use super::*;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

#[test]
fn group_json_keys_match_serde_and_return_allocation_refusals() {
    use cadmpeg_core::decode::ResourceFailure;
    let scope = form_scope(201, vec![]);
    crate::design::test_support::with_test_decode_context(|ctx| {
        let reference = crate::bytes::Reference::CrossDocument {
            target: 42,
            inline_type_guid: Some("11111111-1111-4111-8111-111111111111".to_owned()),
            segment: 3,
            asset_guid: "asset\"\\é".to_owned(),
            target_type_guid: None,
            link_name: "link\nname".to_owned(),
            version: Some(("key".to_owned(), "urn".to_owned())),
        };
        let slot = form_cages::ReferenceSlot::ungrouped(300, FormReferenceRole::Body, 0);
        let fact = form_cages::profile_reference(ctx, &scope, slot, Some(&reference), false)?;
        let value = (&fact, "serializer\"name");
        assert_eq!(form_cages::group_json_key(ctx, &value)?, json::to_vec(&value).unwrap());
        let mut writer = form_cages::GroupKeyWriter::default();
        writer.reserve(usize::MAX);
        serde_json::to_writer(&mut writer, &value).unwrap();
        assert!(matches!(writer.finish(ctx), Err(cadmpeg_core::CodecError::ResourceLimit(limit)) if limit.reason == ResourceFailure::AllocationFailed));
        Ok::<(), cadmpeg_core::CodecError>(())
    }).unwrap();
}

#[test]
fn duplicate_material_envelopes_keep_separate_null_and_unreadable_groups() {
    let meta = form_meta(&[("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300])]);
    for marker in [0u8, 2] {
        let mut body = indexed_frame(b"274", 300, 11);
        for _ in 0..2 {
            push_material_envelope(&mut body, "PrismMaterial-identical");
            if marker == 0 {
                body.extend_from_slice(&[0; 4]);
            } else {
                body.push(marker);
            }
        }
        body.extend_from_slice(&indexed_frame(b"258", 300, 15));
        let result = body_construction(&body, &meta, &form_scope(201, vec![]), &[]);
        let facts = &result.inputs().reference_evidence;
        assert_eq!(facts.len(), 8);
        let mut groups = std::collections::HashMap::new();
        for fact in facts {
            groups
                .entry(fact.group.unwrap())
                .or_insert_with(Vec::new)
                .push(fact);
        }
        assert_eq!(groups.len(), 2);
        for slots in groups.values() {
            assert_eq!(slots.len(), 4);
            for fact in slots {
                let expected = if marker == 0 {
                    FormNativeReferenceTarget::Null {}
                } else if fact.ordinal == 0 {
                    FormNativeReferenceTarget::Unreadable {}
                } else {
                    FormNativeReferenceTarget::Unvisited {}
                };
                assert_eq!(fact.target, expected);
            }
        }
        let wire = json::to_string(&result).unwrap();
        let round_trip: FormConstruction = serde_json::from_str(&wire).unwrap();
        assert_eq!(round_trip, result);
    }
}

#[test]
fn body_groups_are_independent_of_padding_and_alternative_order() {
    fn body(prefix: usize, reversed: bool) -> Vec<u8> {
        let mut bytes = indexed_frame(b"274", 300, 11);
        bytes.extend(std::iter::repeat_n(0xa5, prefix));
        let mut alternatives = [[201, 22, 296, 301], [201, 22, 496, 501]];
        if reversed {
            alternatives.reverse();
        }
        for references in alternatives {
            push_material_envelope(&mut bytes, "PrismMaterial-layout");
            for target in references {
                push_marked(&mut bytes, target);
            }
        }
        bytes.extend_from_slice(&indexed_frame(b"258", 300, 15));
        bytes
    }
    let meta = form_meta(&[("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300])]);
    let scope = form_scope(201, vec![]);
    let facts = |bytes: &[u8]| {
        let result = body_construction(bytes, &meta, &scope, &[]);
        let mut inputs = result.inputs().clone();
        crate::design::test_support::with_test_decode_context(|ctx| {
            form_cages::sort_reference_evidence(ctx, &mut inputs)
        })
        .unwrap();
        inputs.reference_evidence
    };
    assert_eq!(facts(&body(0, false)), facts(&body(37, true)));
}

#[test]
fn serializer_inventory_reuses_existing_origins_when_an_earlier_candidate_appears() {
    let earlier = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
    let mut later = form_serializer_frame(299, 496, SECOND_CAGE_UUID);
    later[4..7].copy_from_slice(b"315");
    let bytes = [earlier, later, indexed_frame(b"258", 400, 15)].concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let scope = form_scope(201, vec![]);
    let source = form_cages::FormSource {
        bytes: &bytes,
        records: &records,
        scope: &scope,
        cages: &[],
        stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
    };
    let mut types = FormRecordTypes::default();
    types.serializers.push(299);
    types.type_guids = vec![String::new(); 122];
    types.type_guids[121] = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571".into();
    crate::design::test_support::with_test_decode_context(|ctx| {
        let mut groups = form_cages::ReferenceGroups::default();
        let mut generic = form_cage_serializers(ctx, &bytes, &records)?;
        form_cages::bind_serializers(ctx, source, &mut generic, &mut groups)?;
        let later = generic.entries[&496][0].group.unwrap().label;
        let mut merged = form_cages::form_serializers(ctx, &bytes, &records, Some(&types))?;
        form_cages::bind_serializers(ctx, source, &mut merged, &mut groups)?;
        assert_eq!(merged.entries[&496].len(), 1);
        assert_eq!(merged.entries[&496][0].group.unwrap().label, later);
        assert_ne!(merged.entries[&296][0].group.unwrap().label, later);
        form_cages::bind_serializers(ctx, source, &mut merged, &mut groups)?;
        assert_eq!(groups.origins.values().map(HashMap::len).sum::<usize>(), 2);
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .unwrap();
}

#[test]
fn identical_serializer_frames_keep_distinct_groups() {
    let mut serializer = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
    serializer[4..7].copy_from_slice(b"315");
    let bytes = [
        serializer.clone(),
        serializer,
        indexed_frame(b"258", 400, 15),
    ]
    .concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let scope = form_scope(201, vec![]);
    let source = form_cages::FormSource {
        bytes: &bytes,
        records: &records,
        scope: &scope,
        cages: &[],
        stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
    };
    crate::design::test_support::with_test_decode_context(|ctx| {
        let mut serializers = form_cage_serializers(ctx, &bytes, &records)?;
        let mut groups = form_cages::ReferenceGroups::default();
        form_cages::bind_serializers(ctx, source, &mut serializers, &mut groups)?;
        let entries = &serializers.entries[&296];
        assert_eq!(entries.len(), 2);
        assert_ne!(
            entries[0].group.unwrap().label,
            entries[1].group.unwrap().label
        );
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .unwrap();
}

#[test]
fn serializer_groups_are_independent_of_frame_order_and_padding() {
    fn assignments(reversed: bool) -> Vec<(String, FormReferenceGroup)> {
        let mut first = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
        let mut second = form_serializer_frame(299, 496, SECOND_CAGE_UUID);
        first[4..7].copy_from_slice(b"315");
        second[4..7].copy_from_slice(b"315");
        let mut frames = [first, second];
        if reversed {
            frames.reverse();
        }
        let padding = std::iter::repeat_n(0xa5, if reversed { 29 } else { 0 }).collect::<Vec<_>>();
        let bytes = [padding, frames.concat(), indexed_frame(b"258", 400, 15)].concat();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let scope = form_scope(201, vec![]);
        let source = form_cages::FormSource {
            bytes: &bytes,
            records: &records,
            scope: &scope,
            cages: &[],
            stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
        };
        crate::design::test_support::with_test_decode_context(|ctx| {
            let mut inventory = form_cage_serializers(ctx, &bytes, &records)?;
            form_cages::bind_serializers(
                ctx,
                source,
                &mut inventory,
                &mut form_cages::ReferenceGroups::default(),
            )?;
            let mut result = inventory
                .entries
                .values()
                .flatten()
                .map(|entry| (entry.name.clone(), entry.group.unwrap().label))
                .collect::<Vec<_>>();
            result.sort_by(|a, b| a.0.cmp(&b.0));
            Ok::<_, cadmpeg_core::CodecError>(result)
        })
        .unwrap()
    }
    assert_eq!(assignments(false), assignments(true));
}

#[test]
fn forms_sharing_a_body_use_the_same_group_bindings() {
    use std::io::Cursor;
    let bytes = form_body_frame(300, 0, [201, 22, 296, 301], Some([202, 22, 496, 501]));
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let types = FormRecordTypes::of(&form_meta(&[(
        "FA1F0081-C9A1-4E14-8F25-D12DD868ED90",
        10,
        &[300],
    )]));
    let scopes = [form_scope(201, vec![]), form_scope(202, vec![])];
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    crate::test_support::manifest_fixture::write_synthetic_manifests(
        &mut archive,
        crate::zip_write::file_options(zip::CompressionMethod::Stored),
    );
    let archive = archive.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::test_support::with_test_decode_context(|ctx| {
            let mut groups = form_cages::ReferenceGroups::default();
            let mut observed = Vec::new();
            for scope in &scopes {
                let source = form_cages::FormSource {
                    bytes: &bytes,
                    records: &records,
                    scope,
                    cages: &[],
                    stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
                };
                let mut serializers =
                    form_cages::form_serializers(ctx, &bytes, &records, Some(&types))?;
                form_cages::bind_serializers(ctx, source, &mut serializers, &mut groups)?;
                let mut facts = form_cages::FormFacts {
                    inputs: FormInputs::default(),
                    observations: vec![],
                };
                form_cages::body_membership(
                    ctx,
                    scan,
                    source,
                    (&types, &serializers),
                    (&mut facts, &mut groups),
                    None,
                    &mut Vec::new(),
                )?;
                observed.push(facts.inputs.reference_evidence);
            }
            assert_eq!(observed[0], observed[1]);
            assert_eq!(observed[0].len(), 8);
            assert_ne!(observed[0][0].group, observed[0][4].group);
            Ok::<(), cadmpeg_core::CodecError>(())
        })
    })
    .unwrap();
}
