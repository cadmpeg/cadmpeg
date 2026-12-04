use super::super as form_cages;
use super::*;

#[test]
fn review1368_tracking_variable_width_and_unreadable_prefixes() {
    let build = |members: &[u8], count: u32| {
        let mut bytes = indexed_frame(b"429", 226, 36);
        bytes[21] = 1;
        bytes[22..30].copy_from_slice(&220u64.to_le_bytes());
        bytes[32..36].copy_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(members);
        bytes.extend_from_slice(&[0; 52]);
        bytes.extend_from_slice(&indexed_frame(b"264", 226, 15));
        bytes
    };
    let mut many_nulls = vec![0; 6];
    push_marked(&mut many_nulls, 230);
    let mut typed = vec![1];
    typed.extend_from_slice(&230u64.to_le_bytes());
    typed.extend_from_slice(&36u32.to_le_bytes());
    typed.extend_from_slice(b"C46D3EEB-40E1-43FA-83DC-9CB204335417");
    typed.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    assert_eq!(typed.len(), 55);
    for (payload, count, expected) in [(many_nulls, 7, 6), (typed, 5, 0)] {
        let bytes = build(&payload, count);
        let meta = form_meta(&[
            ("E079B079-016A-43C2-ACC7-9627B32A8960", 0, &[226]),
            ("C46D3EEB-40E1-43FA-83DC-9CB204335417", 1, &[230]),
        ]);
        let result = body_construction(&bytes, &meta, &form_scope(220, vec![226]), &[]);
        let list = &result.inputs().lists[0];
        assert_eq!(list.declared_count, count);
        assert_eq!(list.members.len(), 1);
        assert_eq!(list.members[0].ordinal, expected);
        assert!(list.members[0].reference.as_str().ends_with("#230"));
        assert_eq!(
            result
                .inputs()
                .reference_evidence
                .iter()
                .filter(|reference| matches!(reference.target, FormNativeReferenceTarget::Null {}))
                .count(),
            usize::try_from(count - 1).unwrap()
        );
    }
    let mut malformed = vec![2];
    push_marked(&mut malformed, 230);
    let bytes = build(&malformed, 2);
    let meta = form_meta(&[("E079B079-016A-43C2-ACC7-9627B32A8960", 0, &[226])]);
    let result = body_construction(&bytes, &meta, &form_scope(220, vec![226]), &[]);
    for (ordinal, expected) in [
        (0, FormNativeReferenceTarget::Unreadable {}),
        (1, FormNativeReferenceTarget::Unvisited {}),
    ] {
        assert!(result
            .inputs()
            .reference_evidence
            .iter()
            .any(
                |reference| reference.role == FormReferenceRole::TrackingMember
                    && reference.ordinal == ordinal
                    && reference.target == expected
            ));
    }
}

#[test]
fn review1368_plain_body_registration_conflicts_refuse_joins() {
    let bytes = [
        form_serializer_frame(299, 296, FIRST_CAGE_UUID),
        form_body_frame(300, 0, [201, 22, 296, 301], None),
    ]
    .concat();
    let cage = neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID);
    for target in [201, 22, 296, 299, 301] {
        let owner = [201];
        let container = [22];
        let surface = [296];
        let scene = [301];
        let conflict = [target];
        let meta = form_meta(&[
            ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300]),
            ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299]),
            ("11111111-1111-4111-8111-111111111111", 0, &owner),
            ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &container),
            ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &surface),
            ("702B9CD2-537C-429E-8CC4-22BEEEB98C37", 1, &scene),
            ("22222222-2222-4222-8222-222222222222", 0, &conflict),
        ]);
        let result = body_construction(
            &bytes,
            &meta,
            &form_scope(201, vec![]),
            std::slice::from_ref(&cage),
        );
        assert!(!result.membership_is_complete(), "target {target}");
        assert_eq!(result.referenced_cages().count(), 1);
        if target == 201 || target == 296 || target == 299 {
            assert_eq!(result.committed_cages().count(), 0);
        }
        assert!(result.inputs().reference_evidence.iter().any(|reference| reference.source.as_str().ends_with(&format!("#{target}")) || matches!(&reference.target,
            FormNativeReferenceTarget::Local { target: id } if id.as_str().ends_with(&format!("#{target}")))));
    }
}

#[test]
fn review1368_plain_and_inline_surface_registration_cross_product() {
    let surface_guid = "22709494-9149-4A70-A829-7D748A7B5DB1";
    let cage = neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID);
    for inline in [false, true] {
        for registration in 0..3 {
            let mut rows: Vec<(&str, u32, &[u32])> = vec![
                ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300]),
                ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299]),
                ("11111111-1111-4111-8111-111111111111", 0, &[201]),
                ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &[22]),
                ("702B9CD2-537C-429E-8CC4-22BEEEB98C37", 1, &[301]),
            ];
            if registration != 0 {
                rows.push((surface_guid, 0, &[296]));
            }
            if registration == 2 {
                rows.push(("22222222-2222-4222-8222-222222222222", 0, &[296]));
            }
            let meta = form_meta(&rows);
            let mut body = indexed_frame(b"274", 300, 11);
            push_material_envelope(&mut body, "PrismMaterial-001");
            push_marked(&mut body, 201);
            push_marked(&mut body, 22);
            body.push(1);
            body.extend_from_slice(&296u64.to_le_bytes());
            if inline {
                body.extend_from_slice(&36u32.to_le_bytes());
                body.extend_from_slice(surface_guid.as_bytes());
            }
            body.extend_from_slice(&[0, 0]);
            push_marked(&mut body, 301);
            body.extend_from_slice(&indexed_frame(b"258", 300, 15));
            let bytes = [form_serializer_frame(299, 296, FIRST_CAGE_UUID), body].concat();
            let result = body_construction(
                &bytes,
                &meta,
                &form_scope(201, vec![]),
                std::slice::from_ref(&cage),
            );
            assert_eq!(
                result.membership_is_complete(),
                registration == 1,
                "inline {inline}, registration {registration}"
            );
            assert_eq!(
                result.committed_cages().count(),
                usize::from(registration == 1)
            );
            assert_eq!(result.referenced_cages().count(), 1);
            assert!(result.inputs().reference_evidence.iter().any(|reference| {
                reference.role == FormReferenceRole::Body && reference.ordinal == 2
                    && reference.inline_type_guid.as_deref() == inline.then_some(surface_guid)
                    && matches!(&reference.target, FormNativeReferenceTarget::Local { target } if target.as_str().ends_with("#296"))
            }));
        }
    }
}

#[test]
fn review1368_serializer_registration_cross_product() {
    let mut serializer = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
    serializer[4..7].copy_from_slice(b"315");
    let bytes = [
        serializer,
        form_body_frame(300, 0, [201, 22, 296, 301], None),
    ]
    .concat();
    let cage = neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID);
    for registration in 0..5 {
        let mut rows: Vec<(&str, u32, &[u32])> = vec![
            ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300]),
            ("11111111-1111-4111-8111-111111111111", 0, &[201]),
            ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &[22]),
            ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &[296]),
            ("702B9CD2-537C-429E-8CC4-22BEEEB98C37", 1, &[301]),
        ];
        if registration == 1 || registration == 3 {
            rows.push(("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299]));
        }
        if registration == 2 || registration == 3 {
            rows.push(("22222222-2222-4222-8222-222222222222", 0, &[299]));
        }
        if registration == 4 {
            rows.push(("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 1, &[299]));
        }
        let result = body_construction(
            &bytes,
            &form_meta(&rows),
            &form_scope(201, vec![]),
            std::slice::from_ref(&cage),
        );
        assert_eq!(
            result.membership_is_complete(),
            registration < 2,
            "registration {registration}"
        );
        assert_eq!(
            result.committed_cages().count(),
            usize::from(registration < 2)
        );
        assert_eq!(result.referenced_cages().count(), 1);
        assert!(result
            .inputs()
            .reference_evidence
            .iter()
            .any(|reference| reference.role == FormReferenceRole::SerializerSurface));
    }
}

#[test]
fn review1368_qualified_and_conflicting_foreign_references_keep_siblings() {
    const FIRST: &str = "11111111-1111-4111-8111-111111111111";
    const SECOND: &str = "22222222-2222-4222-8222-222222222222";
    let meta = form_meta(&[
        ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300]),
        ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299]),
        ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &[296]),
        ("702B9CD2-537C-429E-8CC4-22BEEEB98C37", 1, &[301]),
    ]);
    for qualified in [false, true] {
        let mut body = indexed_frame(b"274", 300, 11);
        push_material_envelope(&mut body, "PrismMaterial-001");
        push_marked(&mut body, 201);
        body.push(1);
        body.extend_from_slice(&22u64.to_le_bytes());
        if !qualified {
            body.extend_from_slice(&36u32.to_le_bytes());
            body.extend_from_slice(FIRST.as_bytes());
        }
        body.push(1);
        body.extend_from_slice(&7u32.to_le_bytes());
        push_lp_utf16(&mut body, FIRST);
        body.push(u8::from(qualified));
        if !qualified {
            body.extend_from_slice(&36u32.to_le_bytes());
            body.extend_from_slice(SECOND.as_bytes());
            push_lp_utf16(&mut body, "literal link");
            body.push(0);
        }
        push_marked(&mut body, 296);
        push_marked(&mut body, 301);
        body.extend_from_slice(&indexed_frame(b"258", 300, 15));
        let bytes = [form_serializer_frame(299, 296, FIRST_CAGE_UUID), body].concat();
        let result = body_construction(
            &bytes,
            &meta,
            &form_scope(201, vec![]),
            &[neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID)],
        );
        assert!(!result.membership_is_complete());
        assert_eq!(result.committed_cages().count(), 1);
        let foreign = result
            .inputs()
            .reference_evidence
            .iter()
            .find(|reference| reference.role == FormReferenceRole::Body && reference.ordinal == 1)
            .unwrap();
        if qualified {
            assert!(
                matches!(&foreign.target, FormNativeReferenceTarget::Segment { target: 22, segment: 7, asset_guid: Some(asset) } if asset == FIRST)
            );
        } else {
            assert_eq!(foreign.inline_type_guid.as_deref(), Some(FIRST));
            assert!(
                matches!(&foreign.target, FormNativeReferenceTarget::Document { target: 22, segment: 7, asset_guid, target_type_guid: Some(external), link_name, .. } if asset_guid == FIRST && external == SECOND && link_name == "literal link")
            );
        }
        assert!(result.inputs().reference_evidence.iter().any(|reference|
            reference.role == FormReferenceRole::Body && reference.ordinal == 3 &&
            matches!(&reference.target, FormNativeReferenceTarget::Local { target } if target.as_str().ends_with("#301"))));
    }
}

#[test]
fn review1368_serializer_primary_identity_is_global_across_routes() {
    use std::io::{Cursor, Write};
    let mut list = indexed_frame(b"402", 210, 99);
    list[21] = 1;
    list[22..30].copy_from_slice(&201u64.to_le_bytes());
    list[32..36].copy_from_slice(&1u32.to_le_bytes());
    list[36] = 1;
    list[37..45].copy_from_slice(&211u64.to_le_bytes());
    let mut object = indexed_frame(b"301", 211, 200);
    object[189] = 1;
    object[190..198].copy_from_slice(&212u64.to_le_bytes());
    let mut first = indexed_frame(b"373", 212, 33);
    first[21] = 1;
    first[22..30].copy_from_slice(&213u64.to_le_bytes());
    let mut second = indexed_frame(b"362", 213, 29);
    second[21..29].copy_from_slice(&214u64.to_le_bytes());
    let mut carrier = indexed_frame(b"457", 214, 665);
    carrier[317] = 1;
    carrier[318..326].copy_from_slice(&201u64.to_le_bytes());
    carrier[339] = 1;
    carrier[340..348].copy_from_slice(&296u64.to_le_bytes());
    let prefix = [
        list,
        indexed_frame(b"264", 210, 15),
        object,
        first,
        second,
        carrier,
        indexed_frame(b"264", 214, 15),
    ]
    .concat();
    let cages = [
        neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID),
        neutral_form_cage("f3d:model:subd#2", SECOND_CAGE_UUID),
    ];
    for case in 0..4 {
        let mut a = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
        let mut b = form_serializer_frame(299, 496, SECOND_CAGE_UUID);
        a[4..7].copy_from_slice(b"315");
        b[4..7].copy_from_slice(b"315");
        let suffix = match case {
            0 => [a, b].concat(),
            1 => [indexed_frame(b"315", 299, 15), a].concat(),
            2 => [a, indexed_frame(b"315", 299, 15)].concat(),
            _ => [a, indexed_frame(b"264", 299, 15)].concat(),
        };
        let bytes = [prefix.clone(), suffix, indexed_frame(b"258", 400, 15)].concat();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let serializers = crate::design::test_support::with_test_decode_context(|ctx| {
            form_cage_serializers(ctx, &bytes, &records)
        })
        .unwrap();
        assert_eq!(serializers.entries[&296][0].ambiguous, case != 3);
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut archive, stored);
        for uuid in [FIRST_CAGE_UUID, SECOND_CAGE_UUID] {
            archive
                .start_file(
                    format!("FusionAssetName[Active]/TSplines.BlobParts/TSpline.{uuid}.tsm"),
                    stored,
                )
                .unwrap();
            archive.write_all(b"synthetic").unwrap();
        }
        let archive = archive.finish().unwrap().into_inner();
        let scope = form_scope(201, vec![210]);
        let mut result = None;
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            crate::design::test_support::with_test_decode_context(|ctx| {
                let mut facts = form_cages::FormFacts {
                    inputs: form_cages::form_inputs(&scope)?,
                    observations: Vec::new(),
                };
                let source = form_cages::FormSource {
                    bytes: &bytes,
                    records: &records,
                    scope: &scope,
                    cages: &cages,
                    stream: "FusionAssetName[Active]/Design1/BulkStream.dat",
                };
                let membership = form_cages::collect_membership(
                    ctx,
                    scan,
                    source,
                    std::slice::from_ref(&scope),
                    &mut facts,
                    &mut form_cages::ReferenceGroups::default(),
                    &mut Vec::new(),
                )?;
                result = Some(
                    FormConstruction::try_new(facts.inputs, facts.observations, membership)
                        .unwrap(),
                );
                Ok::<_, cadmpeg_core::CodecError>(())
            })
        })
        .unwrap();
        let result = result.unwrap();
        assert_eq!(result.membership_is_complete(), case == 3, "case {case}");
        if case == 0 {
            assert_eq!(result.referenced_cages().count(), 2);
        }
    }
    for malformed_first in [false, true] {
        let valid = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
        let short = indexed_frame(b"377", 299, 15);
        let bytes = if malformed_first {
            [short, valid].concat()
        } else {
            [valid, short].concat()
        };
        let bytes = [bytes, indexed_frame(b"258", 400, 15)].concat();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let mut types = FormRecordTypes::default();
        types.serializers.push(299);
        types.type_guids = vec![String::new(); 122];
        types.type_guids[121] = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571".into();
        let serializers = crate::design::test_support::with_test_decode_context(|ctx| {
            form_typed_serializers(ctx, &bytes, &records, &types)
        })
        .unwrap();
        assert!(serializers.entries[&296][0].ambiguous);
    }
}

#[test]
fn review1368_serializer_null_and_unreadable_slots_remain_distinct() {
    let meta = form_meta(&[("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299])]);
    for (marker, expected) in [
        (0, FormNativeReferenceTarget::Null {}),
        (2, FormNativeReferenceTarget::Unreadable {}),
    ] {
        let mut serializer = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
        serializer.truncate(serializer.len() - 11);
        serializer.push(marker);
        let bytes = [serializer, indexed_frame(b"258", 400, 15)].concat();
        let result = body_construction(&bytes, &meta, &form_scope(201, vec![]), &[]);
        assert!(result
            .inputs()
            .reference_evidence
            .iter()
            .any(
                |reference| reference.role == FormReferenceRole::SerializerSurface
                    && reference.ordinal == 0
                    && reference.group.is_some()
                    && reference.target == expected
            ));
        assert_eq!(result.inputs().resource_evidence.len(), 1);
    }
}

#[test]
fn review1368_body_first_null_and_unreadable_keep_distinct_slots() {
    let meta = form_meta(&[("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300])]);
    for marker in [0, 2] {
        let mut body = indexed_frame(b"274", 300, 11);
        push_material_envelope(&mut body, "PrismMaterial-001");
        body.push(marker);
        for target in [22, 296, 301] {
            push_marked(&mut body, target);
        }
        body.extend_from_slice(&indexed_frame(b"258", 300, 15));
        let result = body_construction(&body, &meta, &form_scope(201, vec![]), &[]);
        let evidence = result
            .inputs()
            .reference_evidence
            .iter()
            .filter(|reference| reference.role == FormReferenceRole::Body)
            .collect::<Vec<_>>();
        assert_eq!(evidence.len(), 4);
        assert_eq!(
            matches!(evidence[0].target, FormNativeReferenceTarget::Null {}),
            marker == 0
        );
        assert_eq!(
            matches!(evidence[0].target, FormNativeReferenceTarget::Unreadable {}),
            marker == 2
        );
        if marker == 2 {
            assert!(evidence[1..].iter().all(|reference| matches!(
                reference.target,
                FormNativeReferenceTarget::Unvisited {}
            )));
        } else {
            assert!(evidence[1..].iter().all(|reference| matches!(
                reference.target,
                FormNativeReferenceTarget::Local { .. }
            )));
        }
    }
}

#[test]
fn review1368_null_only_material_run_does_not_compete_with_owned_body() {
    let meta = form_meta(&[
        ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300]),
        ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299]),
        ("11111111-1111-4111-8111-111111111111", 0, &[201]),
        ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &[22]),
        ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &[296]),
        ("702B9CD2-537C-429E-8CC4-22BEEEB98C37", 1, &[301]),
    ]);
    let cage = neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID);
    for null_only in [true, false] {
        let mut body = indexed_frame(b"274", 300, 11);
        push_material_envelope(&mut body, "PrismMaterial-synthetic-a");
        for target in [201, 22, 296, 301] {
            push_marked(&mut body, target);
        }
        push_material_envelope(&mut body, "PrismMaterial-synthetic-b");
        if null_only {
            body.extend_from_slice(&[0; 4]);
        } else {
            body.push(2);
        }
        body.extend_from_slice(&indexed_frame(b"258", 300, 15));
        let bytes = [form_serializer_frame(299, 296, FIRST_CAGE_UUID), body].concat();
        let result = body_construction(
            &bytes,
            &meta,
            &form_scope(201, vec![]),
            std::slice::from_ref(&cage),
        );
        assert_eq!(result.membership_is_complete(), null_only);
        assert_eq!(result.committed_cages().count(), usize::from(null_only));
        assert_eq!(result.referenced_cages().count(), 1);
        let body_evidence = result
            .inputs()
            .reference_evidence
            .iter()
            .filter(|reference| reference.role == FormReferenceRole::Body)
            .collect::<Vec<_>>();
        assert_eq!(body_evidence.len(), 8);
        assert_eq!(
            body_evidence
                .iter()
                .filter(|reference| matches!(reference.target, FormNativeReferenceTarget::Null {}))
                .count(),
            if null_only { 4 } else { 0 }
        );
        assert_eq!(
            body_evidence
                .iter()
                .filter(|reference| matches!(
                    reference.target,
                    FormNativeReferenceTarget::Unreadable {}
                ))
                .count(),
            usize::from(!null_only)
        );
        assert_eq!(
            body_evidence
                .iter()
                .filter(|reference| matches!(
                    reference.target,
                    FormNativeReferenceTarget::Unvisited {}
                ))
                .count(),
            if null_only { 0 } else { 3 }
        );
        if null_only {
            let other = body_construction(
                &bytes,
                &meta,
                &form_scope(202, vec![]),
                std::slice::from_ref(&cage),
            );
            assert_eq!(other.referenced_cages().count(), 0);
            assert!(other
                .inputs()
                .reference_evidence
                .iter()
                .all(|reference| reference.role != FormReferenceRole::Body));
        }
    }
    let mut body = indexed_frame(b"274", 300, 11);
    push_material_envelope(&mut body, "PrismMaterial-synthetic-empty");
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&indexed_frame(b"258", 300, 15));
    let result = body_construction(&body, &meta, &form_scope(201, vec![]), &[]);
    assert!(!result.membership_is_complete());
    assert_eq!(
        result
            .inputs()
            .reference_evidence
            .iter()
            .filter(|reference| matches!(reference.target, FormNativeReferenceTarget::Null {}))
            .count(),
        4
    );
}
#[test]
fn review1368_typed_serializer_primary_orderings_withhold_body_closure() {
    let mut meta = form_meta(&[
        ("FA1F0081-C9A1-4E14-8F25-D12DD868ED90", 10, &[300]),
        ("830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571", 0, &[299]),
        ("22709494-9149-4A70-A829-7D748A7B5DB1", 0, &[296]),
        ("CD57BC48-50EC-47DC-975A-FB6DEA72F4DA", 4, &[22]),
        ("702B9CD2-537C-429E-8CC4-22BEEEB98C37", 1, &[301]),
    ]);
    let serializer_type = meta.types.remove(1);
    let dummy = form_meta(&[("11111111-1111-4111-8111-111111111111", 0, &[])])
        .types
        .remove(0);
    while meta.types.len() < 121 {
        meta.types.push(dummy.clone());
    }
    meta.types.push(serializer_type);
    for case in 0..3 {
        let valid = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
        let short = indexed_frame(b"377", 299, 15);
        let frames = match case {
            0 => [short, valid].concat(),
            1 => [valid, short].concat(),
            _ => [valid, indexed_frame(b"258", 299, 15)].concat(),
        };
        let bytes = [frames, form_body_frame(300, 0, [201, 22, 296, 301], None)].concat();
        let result = body_construction(
            &bytes,
            &meta,
            &form_scope(201, vec![]),
            &[neutral_form_cage("f3d:model:subd#1", FIRST_CAGE_UUID)],
        );
        assert_eq!(result.membership_is_complete(), case == 2);
        assert_eq!(result.referenced_cages().count(), 1);
        assert_eq!(result.committed_cages().count(), usize::from(case == 2));
    }
}
#[test]
fn review1368_qualified_asset_text_obeys_retained_byte_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let scope = form_scope(201, vec![]);
    let reference = crate::bytes::Reference::CrossSegment {
        target: 22,
        inline_type_guid: None,
        segment: 7,
        asset_guid: Some("qualified-asset".to_owned()),
    };
    let mut facts = form_cages::FormFacts {
        inputs: FormInputs::default(),
        observations: Vec::new(),
    };
    assert!(matches!(
        facts.reference(
            &ctx,
            &scope,
            form_cages::BoundGroup {
                source: 300,
                role: FormReferenceRole::Body,
                label: FormReferenceGroup::from_label(0),
            }
            .slot(1),
            &reference,
            None
        ),
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
    assert!(facts.inputs.reference_evidence.is_empty());
}

#[test]
fn review1368_generic_and_typed_primary_evidence_reconcile_before_binding() {
    let mut generic = form_serializer_frame(299, 296, FIRST_CAGE_UUID);
    generic[4..7].copy_from_slice(b"315");
    let bytes = [
        generic,
        indexed_frame(b"377", 299, 15),
        indexed_frame(b"258", 400, 15),
    ]
    .concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut types = FormRecordTypes::default();
    types.serializers.push(299);
    types.type_guids = vec![String::new(); 122];
    types.type_guids[121] = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571".into();
    let serializers = crate::design::test_support::with_test_decode_context(|ctx| {
        form_cages::form_serializers(ctx, &bytes, &records, Some(&types))
    })
    .unwrap();
    assert_eq!(serializers.entries[&296].len(), 1);
    assert!(serializers.entries[&296][0].ambiguous);
}
