use cadmpeg_core::decode::DecodePolicy;

#[test]
fn failed_mesh_resource_limit_propagates() {
    let refusal = cadmpeg_core::CodecError::ResourceLimit(
        cadmpeg_core::decode::ResourceLimit::budget_exceeded(
            cadmpeg_core::decode::ResourceDimension::DecompressedBytes,
            0,
            0,
            1,
            "synthetic mesh refusal",
        ),
    );
    let mut bodies = Vec::new();
    let mut report = cadmpeg_ir::codec::DecodeBody::new(
        cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
    );
    let mut failed = Vec::new();
    let error = super::super::collect_mesh_outcome(
        &mut bodies,
        &mut report,
        &mut failed,
        crate::design::decode::mesh::MeshContainerOutcome::Failed {
            entry_name: "mesh.paramesh".into(),
            error: refusal,
        },
    )
    .unwrap_err();
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.operation == "synthetic mesh refusal")
    );
    assert!(report.losses.is_empty());
    assert!(failed.is_empty());
}

#[test]
fn archive_entries_do_not_hide_new_model_entities() {
    let bytes = crate::test_support::assembly_fixture::f3d_without_brep(
        "assembly",
        "root.f3d",
        &[("part.f3d", crate::test_support::assembly_fixture::XREF_ROLE)],
    );
    crate::test_support::with_decode_context(|scan_ctx| {
        let scan =
            crate::container::scan(scan_ctx, cadmpeg_core::decode::View::over_retained(&bytes))
                .unwrap();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = cadmpeg_core::decode::u64_from_index(scan.entries.len());
        crate::test_support::with_decode_policy(&policy, |ctx| {
            let error = super::super::decode_scanned_document(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &scan,
                crate::report::ReportScope::Standalone,
                std::collections::BTreeMap::new(),
                crate::decode::NativeCompact::Off,
            )
            .err()
            .unwrap();
            let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
                panic!("model population must refuse");
            };
            assert_eq!(
                limit.dimension,
                cadmpeg_core::decode::ResourceDimension::Entities
            );
            assert_eq!(limit.operation, "admit F3D entities");
            assert_eq!(Some(limit), ctx.resource_refusal());
        });
    });
}

#[test]
fn every_native_compaction_keeps_the_component_paths_for_the_operation_tables() {
    use crate::decode::NativeCompact;
    let bytes = include_bytes!("../../../../../corpus/f3d/occurrence_moved_uncaptured.f3d");
    crate::test_support::with_decode_context(|ctx| {
        let scan =
            crate::container::scan(ctx, cadmpeg_core::decode::View::over_retained(bytes)).unwrap();
        for compact in [
            NativeCompact::Off,
            NativeCompact::Standalone,
            NativeCompact::ArchiveMember,
        ] {
            let decoded = super::super::decode_scanned_document(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &scan,
                crate::report::ReportScope::Standalone,
                std::collections::BTreeMap::new(),
                compact,
            )
            .unwrap();
            assert!(
                !decoded.records.component_paths.is_empty(),
                "{compact:?} drops the component paths"
            );
        }
    });
}

#[test]
fn unsupported_parameter_owners_report_a_loss_only_when_present() {
    let mut report = cadmpeg_ir::codec::DecodeBody::new(
        cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
    );
    super::super::report_unparsed_parameter_owners(&mut report, &[]);
    assert!(report.losses.is_empty());
    super::super::report_unparsed_parameter_owners(
        &mut report,
        &[
            "f3d:native:parameter#1".into(),
            "f3d:native:parameter#2".into(),
        ],
    );
    assert_eq!(report.losses.len(), 1);
    assert_eq!(
        report.losses[0].code,
        crate::loss::F3dLossCode::ParameterOwnerUnparsed.kind()
    );
    for id in ["f3d:native:parameter#1", "f3d:native:parameter#2"] {
        assert!(report.losses[0].message.contains(id));
    }
}

#[test]
fn an_undecoded_brep_blob_is_named() {
    use crate::loss::named_records::NamedRecords;
    assert!(super::super::undecoded_blobs_loss(&NamedRecords::default()).is_none());
    let blob = "FusionAssetName[Active]/Breps.BlobParts/BREP.second.smb";
    let loss = super::super::undecoded_blobs_loss(&NamedRecords::from_iter([blob]))
        .expect("one undecoded blob");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::BrepBlobUndecoded.kind()
    );
    assert!(loss.message.starts_with("1 "), "{}", loss.message);
    assert!(loss.message.contains(blob), "{}", loss.message);
}
